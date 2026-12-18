//! Freefall native Linux desktop app: system tray indicator, quick-ask popover,
//! and managed local Python brain supervisor.

pub mod brain;
pub mod confirm_ui;
pub mod draw;
pub mod gtk_host;
pub mod overlay;
pub mod secrets;
pub mod settings;
pub mod state;
pub mod tray;
pub mod ui;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use freefall_client_core::consent::Gate;
use freefall_client_core::fakes;
use freefall_client_core::protocol::Mode;
use freefall_client_core::runner::{self, Args, DrawHooks, FAKE_TARGET, RunHooks};
use freefall_client_core::safety::UserEvent;
use freefall_client_core::session::ConfirmHandler;

use crate::brain::BrainSupervisor;
use crate::confirm_ui::ConfirmBridge;
use crate::draw::DrawBridge;
use crate::secrets::{MemorySecrets, SecretStore};
use crate::settings::{AppSettings, OnboardingFlow, OnboardingStep};
use crate::state::{AppController, provider_display_name};
use crate::tray::{TrayAction, TrayHandle, TrayState};
use crate::ui::{PopoverModel, PopoverView};

pub const APP_CLIENT_NAME: &str = concat!(
    "freefall-linux/",
    env!("CARGO_PKG_VERSION_MAJOR"),
    ".",
    env!("CARGO_PKG_VERSION_MINOR")
);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppArgs {
    pub provider: Option<String>,
    pub decider: Option<String>,
    pub stt: Option<String>,
    pub brain: Option<String>,
    pub port: Option<u16>,
    pub private: Option<String>,
    pub allow_drive: bool,
    pub fake: bool,
    pub yes: bool,
    pub ask: Option<String>,
    pub smoke_test: bool,
    pub help: bool,
}

pub const USAGE: &str = "\
Freefall Linux Desktop App (tray indicator + Quick-Ask popover + managed brain)

Usage: freefall-linux-app [options]
  --provider SPEC   model spec for the managed brain (e.g. fake:demo, ollama:qwen2.5vl)
  --decider SPEC    safety decider for the managed brain (e.g. local)
  --stt SPEC        speech-to-text spec (e.g. parakeet:v3, whisper-local)
  --brain URL       connect to an existing loopback brain instead of starting one
  --port PORT       preferred loopback port for the managed brain (default 8765)
  --private NAME    confine capture/actions to one app (Private mode)
  --allow-drive     enable Drive mode opt-in in the popover
  --fake            use fake screen/input backends (for offline tests)
  --yes             auto-accept first-run recipient disclosure
  --ask TEXT        submit one prompt on launch and exit when it finishes
  --smoke-test      verify brain supervisor + tray + UI startup, then exit cleanly
  -h, --help        show this help text";

pub fn parse_args<I: IntoIterator<Item = String>>(iter: I) -> Result<AppArgs, String> {
    let mut out = AppArgs::default();
    let mut it = iter.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => out.help = true,
            "--provider" => out.provider = Some(it.next().ok_or("--provider needs a value")?),
            "--decider" => out.decider = Some(it.next().ok_or("--decider needs a value")?),
            "--stt" => out.stt = Some(it.next().ok_or("--stt needs a value")?),
            "--brain" => out.brain = Some(it.next().ok_or("--brain needs a value")?),
            "--port" => {
                let raw = it.next().ok_or("--port needs a number")?;
                let p: u16 = raw.parse().map_err(|_| format!("invalid --port: {raw}"))?;
                out.port = Some(p);
            }
            "--private" => out.private = Some(it.next().ok_or("--private needs an app name")?),
            "--allow-drive" => out.allow_drive = true,
            "--fake" => out.fake = true,
            "--yes" => out.yes = true,
            "--ask" => out.ask = Some(it.next().ok_or("--ask needs a prompt")?),
            "--smoke-test" => out.smoke_test = true,
            other => return Err(format!("unknown flag: {other}\n\n{USAGE}")),
        }
    }
    Ok(out)
}

#[derive(Debug)]
enum WorkerEvent {
    Line(String),
    Done(String),
    Failed(String),
    Stopped,
}

struct ActiveRun {
    cancel: Arc<AtomicBool>,
    rx: Receiver<WorkerEvent>,
}

struct TaskRequest {
    brain_url: String,
    owner_token: Option<String>,
    prompt: String,
    mode: Mode,
    drive_consent: bool,
    private: Option<String>,
    fake: bool,
    yes: bool,
    confirm_bridge: Option<ConfirmBridge>,
    draw_bridge: Option<DrawBridge>,
}

fn spawn_task_worker(req: TaskRequest) -> ActiveRun {
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = cancel.clone();
    let (tx, rx): (Sender<WorkerEvent>, Receiver<WorkerEvent>) = mpsc::channel();

    std::thread::spawn(move || {
        let confirm_handler = req.confirm_bridge.as_ref().map(ConfirmBridge::handler);
        let draw_hooks = req.draw_bridge.as_ref().map(DrawBridge::hooks);
        let a = Args {
            brain: req.brain_url,
            text: Some(req.prompt),
            mode: req.mode,
            private: req.private,
            fake: req.fake,
            seconds: 120,
            yes: req.yes,
            drive_consent: req.drive_consent,
        };
        let tx_out = tx.clone();
        let mut emit = move |line: String| {
            let _ = tx_out.send(WorkerEvent::Line(line));
        };
        let result = if req.fake {
            let backends = fakes::backends(a.private.as_ref().map(|_| FAKE_TARGET)).0;
            let cancel_poll = cancel_worker.clone();
            let started = Instant::now();
            let fired = Arc::new(AtomicBool::new(false));
            let fired_poll = fired.clone();
            let hooks = RunHooks {
                target: FAKE_TARGET,
                user_events: Box::new(move || {
                    if cancel_poll.load(Ordering::SeqCst) && !fired_poll.swap(true, Ordering::SeqCst) {
                        freefall_linux::monitor::stop_events(started.elapsed().as_secs_f64()).to_vec()
                    } else {
                        Vec::<UserEvent>::new()
                    }
                }),
                consent: None,
                owner_token: req.owner_token,
                confirm_handler,
                draw: draw_hooks,
            };
            runner::run_with_output(APP_CLIENT_NAME, &a, backends, hooks, &mut emit)
        } else {
            run_real_with_cancel(
                &a,
                req.owner_token,
                confirm_handler,
                draw_hooks,
                cancel_worker.clone(),
                &mut emit,
            )
        };

        if cancel_worker.load(Ordering::SeqCst) {
            let _ = tx.send(WorkerEvent::Stopped);
        } else {
            match result {
                Ok(()) => {
                    let _ = tx.send(WorkerEvent::Done("task finished".into()));
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::Failed(e));
                }
            }
        }
    });

    ActiveRun { cancel, rx }
}

fn run_real_with_cancel(
    a: &Args,
    owner_token: Option<String>,
    confirm_handler: Option<ConfirmHandler>,
    draw: Option<DrawHooks>,
    cancel: Arc<AtomicBool>,
    output: &mut impl FnMut(String),
) -> Result<(), String> {
    let real = freefall_linux::real_backends(a.mode, a.private.as_deref())?;
    let mut monitor = freefall_linux::require_monitor(a.mode, real.monitor)
        .map_err(|why| freefall_linux::with_cause(why, real.monitor_error))?;
    let started = Instant::now();
    let fired = Arc::new(AtomicBool::new(false));
    let non_acting = matches!(a.mode, Mode::DryRun | Mode::Guide);
    let hooks = RunHooks {
        target: real.target.unwrap_or(FAKE_TARGET),
        user_events: Box::new(move || {
            let mut events = monitor.drain();
            if non_acting {
                // Dry-run and Guide never touch the user's mouse or keyboard, so
                // casual mouse movement must not abort them; Esc twice always stops.
                events.retain(|e| {
                    matches!(
                        e.kind,
                        freefall_client_core::safety::UserEventKind::KeyDown { escape: true }
                    )
                });
            }
            if cancel.load(Ordering::SeqCst) && !fired.swap(true, Ordering::SeqCst) {
                events.extend(freefall_linux::monitor::stop_events(started.elapsed().as_secs_f64()));
            }
            events
        }),
        consent: Some(Gate::terminal(a.yes).sharing(freefall_linux::disclosure(a))),
        owner_token,
        confirm_handler: confirm_handler.or_else(runner::terminal_confirm_handler),
        draw,
    };
    runner::run_with_output(APP_CLIENT_NAME, a, real.backends, hooks, output)
}

/// Entry point for `freefall-linux-app`.
pub fn run_app(args: AppArgs) -> Result<(), String> {
    if args.help {
        println!("{USAGE}");
        return Ok(());
    }

    let settings_path = AppSettings::default_path();
    let mut settings = settings_path
        .as_deref()
        .and_then(|p| AppSettings::load(p).ok())
        .unwrap_or_default();
    if let Some(p) = &args.provider {
        settings.provider = p.clone();
    }
    if let Some(d) = &args.decider {
        settings.decider = d.clone();
    }
    if let Some(s) = &args.stt {
        settings.stt = s.clone();
    }
    if let Some(app) = &args.private {
        settings.private_app = Some(app.clone());
    }
    if args.allow_drive {
        settings.allow_drive = true;
    }
    // Local vision models (Ollama/LM Studio/vLLM) answer 2-3x faster at <=1280px wide.
    if is_local_vision_provider(&settings.provider) {
        freefall_linux::pixels::set_frame_width(1280);
    }

    let secret_store: Box<dyn SecretStore> = match secrets::open_system_secrets() {
        Ok(store) => store,
        Err(note) => {
            eprintln!("note: {note}; API keys will stay in memory for this session only");
            Box::new(MemorySecrets::default())
        }
    };

    let mut supervisor: Option<BrainSupervisor> = None;
    let (brain_url, owner_token) = if let Some(url) = &args.brain {
        (url.clone(), None)
    } else {
        let spec = settings.to_brain_spec(args.port, Some(secret_store.as_ref()));
        let sup = BrainSupervisor::start(spec)?;
        if let Some(note) = sup.moved_note() {
            eprintln!("{note}");
        }
        let url = sup.brain_url().to_string();
        let tok = sup.owner_token().map(str::to_string);
        supervisor = Some(sup);
        (url, tok)
    };

    let mut ctrl = AppController::new(provider_display_name(Some(&settings.provider)));
    ctrl.drive_consent = settings.allow_drive;
    ctrl.private_app = settings.private_app.clone();
    let onboarding = OnboardingFlow::for_settings(&settings);

    let (tray_tx, tray_rx) = mpsc::channel();
    let (tray, tray_note) = TrayHandle::start(TrayState::from_app(&ctrl.status, &ctrl.indicator()), tray_tx);
    if let Some(note) = tray_note {
        eprintln!("{note}");
    }

    // Smoke-test mode: verify brain supervisor + tray + UI model, then exit cleanly
    // (proving managed brain cleanup on drop).
    if args.smoke_test {
        let mut surface = ui::Surface::new(ui::POPOVER_W as usize, ui::POPOVER_H as usize);
        let model = PopoverModel::default();
        ui::render_popover(&mut surface, &ctrl, &model, &settings, &onboarding);
        println!(
            "smoke-test ok: brain={} owns_process={} tray_registered={} disclosure_accepted={}",
            brain_url,
            supervisor.as_ref().is_some_and(BrainSupervisor::owns_process),
            tray.is_registered(),
            settings.disclosure_accepted
        );
        drop(supervisor);
        return Ok(());
    }

    // One-shot prompt mode (`--ask TEXT`): submit immediately and exit on completion.
    if let Some(prompt) = args.ask {
        if !args.fake && !settings.can_capture_real_screen(args.yes) {
            drop(supervisor);
            return Err(
                "privacy disclosure has not been accepted yet; run interactive onboarding or pass --yes".into(),
            );
        }
        let submitted = ctrl.submit_task(&prompt)?;
        tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
        let run = spawn_task_worker(TaskRequest {
            brain_url,
            owner_token,
            prompt: submitted,
            mode: ctrl.mode,
            drive_consent: ctrl.drive_consent,
            private: ctrl.private_app.clone(),
            fake: args.fake,
            yes: args.yes || settings.disclosure_accepted,
            confirm_bridge: None,
            draw_bridge: (ctrl.mode == Mode::Guide).then(DrawBridge::new),
        });
        loop {
            match run.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(WorkerEvent::Line(l)) => {
                    println!("{l}");
                    ctrl.mark_working(l);
                    tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
                }
                Ok(WorkerEvent::Done(summary)) => {
                    ctrl.mark_done(summary);
                    tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
                    drop(supervisor);
                    return Ok(());
                }
                Ok(WorkerEvent::Stopped) => {
                    ctrl.mark_stopped();
                    tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
                    drop(supervisor);
                    return Ok(());
                }
                Ok(WorkerEvent::Failed(err)) => {
                    ctrl.mark_error(&err);
                    tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
                    drop(supervisor);
                    return Err(err);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    drop(supervisor);
                    return Err("task worker exited unexpectedly".into());
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        run_interactive_loop(InteractiveContext {
            args,
            brain_url,
            owner_token,
            ctrl,
            settings,
            settings_path,
            onboarding,
            secret_store,
            tray,
            tray_rx,
            supervisor,
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (tray_rx, supervisor, settings_path, secret_store);
        Err("interactive Linux desktop popover runs on Linux only; use --smoke-test or --ask --fake".into())
    }
}

#[cfg(target_os = "linux")]
struct InteractiveContext {
    args: AppArgs,
    brain_url: String,
    owner_token: Option<String>,
    ctrl: AppController,
    settings: AppSettings,
    settings_path: Option<std::path::PathBuf>,
    onboarding: OnboardingFlow,
    secret_store: Box<dyn SecretStore>,
    tray: TrayHandle,
    tray_rx: Receiver<TrayAction>,
    supervisor: Option<BrainSupervisor>,
}

#[cfg(target_os = "linux")]
fn run_interactive_loop(ctx: InteractiveContext) -> Result<(), String> {
    match gtk_host::GtkHost::try_spawn() {
        Ok(gtk) => run_gtk_loop(ctx, gtk),
        Err(reason) => {
            eprintln!("note: native GTK3 UI unavailable ({reason}); falling back to X11 popover");
            run_x11_fallback_loop(ctx)
        }
    }
}

#[cfg(target_os = "linux")]
struct LocalSpeaker {
    child: Option<std::process::Child>,
}

#[cfg(target_os = "linux")]
impl LocalSpeaker {
    fn new() -> Self {
        Self { child: None }
    }

    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn speak(&mut self, text: &str) {
        self.stop();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Ok(child) = std::process::Command::new("spd-say")
            .args(["-w", trimmed])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            self.child = Some(child);
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for LocalSpeaker {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "linux")]
struct VoiceRequest {
    brain_url: String,
    owner_token: Option<String>,
    samples: Vec<i16>,
    mode: Mode,
    drive_consent: bool,
    private: Option<String>,
    fake: bool,
    speak: bool,
    confirm_bridge: Option<ConfirmBridge>,
    draw_bridge: Option<DrawBridge>,
}

#[cfg(target_os = "linux")]
fn spawn_voice_worker(req: VoiceRequest) -> ActiveRun {
    use freefall_client_core::privacy::CaptureScope;
    use freefall_client_core::protocol::BrainEvent;
    use freefall_client_core::transport::WsTransport;
    use freefall_client_core::{Client, ClientConfig};
    use freefall_linux::audio::{AudioPlayback, CHUNK_SAMPLES};

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_worker = cancel.clone();
    let (tx, rx): (Sender<WorkerEvent>, Receiver<WorkerEvent>) = mpsc::channel();

    std::thread::spawn(move || {
        let run = || -> Result<(), String> {
            let backends_and_monitor = if req.fake {
                (fakes::backends(req.private.as_ref().map(|_| FAKE_TARGET)).0, None, None)
            } else {
                let real = freefall_linux::real_backends(req.mode, req.private.as_deref())?;
                let mon = freefall_linux::require_monitor(req.mode, real.monitor)
                    .map_err(|why| freefall_linux::with_cause(why, real.monitor_error))?;
                (real.backends, real.target, Some(mon))
            };
            let (backends, target, mut monitor) = backends_and_monitor;
            let mut cfg = ClientConfig::new(APP_CLIENT_NAME);
            cfg.owner_token = req.owner_token;
            cfg.mode = req.mode;
            cfg.drive_consent = req.drive_consent;
            cfg.voice_out_capable = req.speak;
            cfg.draw_capable = req.draw_bridge.is_some();
            if let Some(name) = req.private {
                cfg.scope = CaptureScope::Private {
                    display: 1,
                    binding: target.unwrap_or(FAKE_TARGET),
                    name,
                };
            }
            let transport = WsTransport::connect(&req.brain_url, Duration::from_secs(5))?;
            let mut client = Client::new(cfg, transport, backends);
            let started = Instant::now();
            let fired = Arc::new(AtomicBool::new(false));
            let cancel_poll = cancel_worker.clone();
            let non_acting = matches!(req.mode, Mode::DryRun | Mode::Guide);
            client.set_user_monitor(Box::new(move || {
                let mut evs = monitor.as_mut().map(|m| m.drain()).unwrap_or_default();
                if non_acting {
                    evs.retain(|e| {
                        matches!(
                            e.kind,
                            freefall_client_core::safety::UserEventKind::KeyDown { escape: true }
                        )
                    });
                }
                if cancel_poll.load(Ordering::SeqCst) && !fired.swap(true, Ordering::SeqCst) {
                    evs.extend(freefall_linux::monitor::stop_events(started.elapsed().as_secs_f64()));
                }
                evs
            }));
            if let Some(cb) = req.confirm_bridge.as_ref() {
                client.set_confirm_handler(cb.handler());
            }
            if let Some(db) = req.draw_bridge.as_ref() {
                let hooks = db.hooks();
                client.set_draw_handler(hooks.handler);
                client.set_draw_clear_handler(hooks.clear);
            }
            let playback = if req.speak {
                AudioPlayback::new()
                    .ok()
                    .map(|p| std::rc::Rc::new(std::cell::RefCell::new(p)))
            } else {
                None
            };
            if let Some(pb) = &playback {
                let pb_cb = pb.clone();
                client.set_voice_out(Box::new(move |samples| {
                    let _ = pb_cb.borrow_mut().write_pcm16(samples);
                }));
            }

            client.start(Duration::from_secs(5))?;
            let frame_deadline = Instant::now() + Duration::from_secs(5);
            while !client.capture_once()? {
                if Instant::now() >= frame_deadline {
                    return Err("could not capture a screen frame for voice request".into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = tx.send(WorkerEvent::Line(format!(
                "Sent {:.1}s of voice audio — transcribing...",
                req.samples.len() as f64 / freefall_linux::audio::SAMPLE_RATE as f64
            )));
            for chunk in req.samples.chunks(CHUNK_SAMPLES) {
                client.send_audio_pcm16(chunk)?;
            }
            client.end_audio()?;

            let deadline = Instant::now() + Duration::from_secs(120);
            let mut last_frame = Instant::now();
            let mut emitted_results = 0usize;
            let mut emitted_said = 0usize;
            let mut emitted_labels = 0usize;
            let mut heard_printed = false;
            let mut user_interrupted = false;
            while Instant::now() < deadline {
                client.poll_user()?;
                if client.stopped() {
                    if let Some(pb) = &playback {
                        pb.borrow_mut().stop();
                    }
                    return Ok(());
                }
                let ev = client.pump(Duration::from_millis(75))?;
                while emitted_results < client.results.len() {
                    let r = &client.results[emitted_results];
                    emitted_results += 1;
                    let detail = r.error.as_deref().unwrap_or_default();
                    if detail.contains("interrupted by the user") {
                        user_interrupted = true;
                        let _ = tx.send(WorkerEvent::Line(
                            "Paused: you moved the mouse or pressed a key.".into(),
                        ));
                    } else if detail.is_empty() {
                        let _ = tx.send(WorkerEvent::Line(format!(
                            "Step {} ({})",
                            emitted_results,
                            if r.ok { "ok" } else { "failed" }
                        )));
                    } else {
                        let _ = tx.send(WorkerEvent::Line(format!("Step {}: {detail}", emitted_results)));
                    }
                }
                while emitted_said < client.said.len() {
                    let _ = tx.send(WorkerEvent::Line(format!("say: {}", client.said[emitted_said])));
                    emitted_said += 1;
                }
                while emitted_labels < client.labels.len() {
                    let lbl = client.labels[emitted_labels].trim().to_string();
                    emitted_labels += 1;
                    if !lbl.is_empty() {
                        let _ = tx.send(WorkerEvent::Line(format!("status: {lbl}")));
                    }
                }
                match ev {
                    Some(BrainEvent::TaskUpdated(t)) => {
                        if !heard_printed && !t.title.trim().is_empty() {
                            heard_printed = true;
                            let _ = tx.send(WorkerEvent::Line(format!("Heard: \"{}\"", t.title.trim())));
                        }
                        if t.state == "done" {
                            return Ok(());
                        }
                        if t.state == "stopped" {
                            if user_interrupted {
                                return Err("Paused — you moved your mouse or pressed a key (takeover).".into());
                            }
                            return Err("Task stopped.".into());
                        }
                    }
                    Some(BrainEvent::Error(e)) => return Err(e.message),
                    _ => {}
                }
                if last_frame.elapsed() >= Duration::from_secs(1) {
                    let _ = client.capture_once();
                    last_frame = Instant::now();
                }
            }
            Err("timed out before the voice task ended".into())
        };

        let result = run();
        if cancel_worker.load(Ordering::SeqCst) {
            let _ = tx.send(WorkerEvent::Stopped);
        } else {
            match result {
                Ok(()) => {
                    let _ = tx.send(WorkerEvent::Done("voice task finished".into()));
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::Failed(e));
                }
            }
        }
    });

    ActiveRun { cancel, rx }
}

#[cfg(target_os = "linux")]
fn start_global_ptt_monitor() -> freefall_linux::monitor::ChannelMonitor {
    use freefall_linux::display::{self, DisplayServer};
    use freefall_linux::monitor::ChannelMonitor;

    let (mon, tx) = ChannelMonitor::new();
    let started = match display::detect(&|k| std::env::var(k).ok()) {
        DisplayServer::X11 => freefall_linux::x11::start_monitor(tx).is_ok(),
        DisplayServer::Wayland => freefall_linux::portal_dbus::start_shortcut_monitor(tx).is_ok(),
        DisplayServer::None => false,
    };
    if started { mon } else { ChannelMonitor::idle() }
}

#[cfg(target_os = "linux")]
fn run_gtk_loop(ctx: InteractiveContext, mut gtk: gtk_host::GtkHost) -> Result<(), String> {
    use crate::confirm_ui::{ConfirmBridge, ConfirmOutcome, ConfirmPillState};
    use crate::gtk_host::GtkEvent;
    use crate::overlay::OverlayHost;
    use crate::state::AppStatus;
    use freefall_linux::audio::AudioCapture;
    use freefall_linux::monitor::PttEvent;

    let InteractiveContext {
        args,
        mut brain_url,
        mut owner_token,
        mut ctrl,
        mut settings,
        settings_path,
        mut onboarding,
        mut secret_store,
        tray,
        tray_rx,
        mut supervisor,
    } = ctx;

    let mut view = if onboarding.step == OnboardingStep::Done {
        "ask"
    } else {
        "onboarding"
    };
    let mut feedback: Option<String> = None;
    let mut feedback_is_error = false;

    let (confirm_bridge, confirm_rx) = ConfirmBridge::new();
    let draw_bridge = DrawBridge::new();
    let mut confirm_pill = ConfirmPillState::default();
    let mut overlay = OverlayHost::try_create();
    let mut active_run: Option<ActiveRun> = None;
    let mut ptt_monitor = start_global_ptt_monitor();
    let mut mic: Option<AudioCapture> = None;
    let mut recorded_pcm: Vec<i16> = Vec::new();
    let mut speaker = LocalSpeaker::new();

    gtk.send_state(
        view,
        &ctrl,
        &settings,
        false,
        tray.is_registered(),
        feedback.as_deref(),
        feedback_is_error,
    );

    loop {
        let now = Instant::now();
        let mut dirty = false;

        // Global Ctrl+Space push-to-talk (and global Esc-twice cancel) from any app.
        let _ = ptt_monitor.drain();
        let ptt_events = ptt_monitor.drain_ptt();
        for pev in ptt_events {
            dirty = true;
            match pev {
                PttEvent::Pressed => {
                    speaker.stop();
                    if mic.is_none() && active_run.is_none() {
                        if settings.stt == "off" {
                            feedback = Some("Voice is off — pick a speech model (Parakeet v3) in Settings.".into());
                            feedback_is_error = false;
                        } else {
                            match AudioCapture::start() {
                                Ok(cap) => {
                                    recorded_pcm.clear();
                                    mic = Some(cap);
                                    ctrl.status = AppStatus::Listening;
                                    ctrl.push_step("Listening... (release Ctrl+Space or click Stop Mic)");
                                    feedback = None;
                                    feedback_is_error = false;
                                }
                                Err(e) => {
                                    feedback = Some(format!("Microphone error: {e}"));
                                    feedback_is_error = true;
                                }
                            }
                        }
                    }
                }
                PttEvent::Released => {
                    if let Some(mut cap) = mic.take() {
                        for chunk in cap.drain() {
                            recorded_pcm.extend_from_slice(&chunk);
                        }
                        cap.stop();
                        let samples = std::mem::take(&mut recorded_pcm);
                        if samples.len() < 2400 {
                            ctrl.status = AppStatus::Idle;
                            feedback = Some("Hold Talk / Ctrl+Space slightly longer while speaking.".into());
                            feedback_is_error = false;
                        } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                            ctrl.status = AppStatus::Idle;
                            view = "onboarding";
                            feedback = Some("Accept the privacy disclosure first.".into());
                            feedback_is_error = false;
                        } else {
                            ctrl.status = AppStatus::Thinking;
                            active_run = Some(spawn_voice_worker(VoiceRequest {
                                brain_url: brain_url.clone(),
                                owner_token: owner_token.clone(),
                                samples,
                                mode: ctrl.mode,
                                drive_consent: ctrl.drive_consent,
                                private: ctrl.private_app.clone(),
                                fake: args.fake,
                                speak: settings.speak_replies,
                                confirm_bridge: Some(confirm_bridge.clone()),
                                draw_bridge: (ctrl.mode == Mode::Guide).then(|| draw_bridge.clone()),
                            }));
                        }
                    }
                }
            }
        }
        if let Some(cap) = &mic {
            for chunk in cap.drain() {
                recorded_pcm.extend_from_slice(&chunk);
            }
        }

        while let Ok(pending) = confirm_rx.try_recv() {
            ctrl.status = AppStatus::Paused(pending.summary.clone());
            gtk.send_confirm(&pending);
            confirm_pill.show(pending);
            dirty = true;
        }
        if let Some(ConfirmOutcome::TimedOut) = confirm_pill.tick(now) {
            ctrl.push_step("Confirmation timed out (denied)");
            dirty = true;
        }
        for (cx, cy) in overlay.poll_clicks() {
            if let Some(outcome) = confirm_pill.click(cx, cy, now) {
                match outcome {
                    ConfirmOutcome::Approved => ctrl.mark_working("Confirmed action"),
                    ConfirmOutcome::Denied => ctrl.push_step("Confirmation cancelled"),
                    ConfirmOutcome::TimedOut => ctrl.push_step("Confirmation timed out"),
                }
                dirty = true;
            }
        }

        while let Ok(action) = tray_rx.try_recv() {
            match action {
                TrayAction::TogglePopover => {
                    gtk.send_toggle_visible();
                }
                TrayAction::StopTask => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        cap.stop();
                        recorded_pcm.clear();
                    }
                    confirm_pill.deny();
                    if let Some(run) = &active_run {
                        run.cancel.store(true, Ordering::SeqCst);
                    } else if ctrl.status.is_active() {
                        ctrl.mark_stopped();
                    }
                    dirty = true;
                }
            }
        }

        for ev in gtk.poll_events() {
            dirty = true;
            match ev {
                GtkEvent::Ready | GtkEvent::Hidden => {}
                GtkEvent::Quit => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        cap.stop();
                    }
                    confirm_pill.deny();
                    if let Some(run) = &active_run {
                        run.cancel.store(true, Ordering::SeqCst);
                    }
                    if let Some(sup) = supervisor.as_mut() {
                        sup.stop();
                    }
                    gtk.stop();
                    return Ok(());
                }
                GtkEvent::ToggleMic => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        for chunk in cap.drain() {
                            recorded_pcm.extend_from_slice(&chunk);
                        }
                        cap.stop();
                        let samples = std::mem::take(&mut recorded_pcm);
                        if samples.len() < 2400 {
                            ctrl.status = AppStatus::Idle;
                            feedback = Some("Recording too short — click Talk, speak, then click Send Voice.".into());
                            feedback_is_error = false;
                        } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                            ctrl.status = AppStatus::Idle;
                            view = "onboarding";
                            feedback = Some("Accept the privacy disclosure first.".into());
                            feedback_is_error = false;
                        } else {
                            ctrl.status = AppStatus::Thinking;
                            active_run = Some(spawn_voice_worker(VoiceRequest {
                                brain_url: brain_url.clone(),
                                owner_token: owner_token.clone(),
                                samples,
                                mode: ctrl.mode,
                                drive_consent: ctrl.drive_consent,
                                private: ctrl.private_app.clone(),
                                fake: args.fake,
                                speak: settings.speak_replies,
                                confirm_bridge: Some(confirm_bridge.clone()),
                                draw_bridge: (ctrl.mode == Mode::Guide).then(|| draw_bridge.clone()),
                            }));
                        }
                    } else if active_run.is_some() {
                        feedback = Some("Stop the current task before starting a voice recording.".into());
                        feedback_is_error = false;
                    } else if settings.stt == "off" {
                        feedback = Some("Voice is off — pick a speech model (Parakeet v3) in Settings.".into());
                        feedback_is_error = false;
                    } else {
                        match AudioCapture::start() {
                            Ok(cap) => {
                                recorded_pcm.clear();
                                mic = Some(cap);
                                ctrl.status = AppStatus::Listening;
                                ctrl.push_step("Listening... speak now, then click Send Voice (or Cancel)");
                                feedback = None;
                                feedback_is_error = false;
                            }
                            Err(e) => {
                                feedback = Some(format!("Microphone error: {e}"));
                                feedback_is_error = true;
                            }
                        }
                    }
                }
                GtkEvent::TestSpeak => {
                    speaker.speak("Freefall voice output is ready on Linux.");
                    feedback = Some("Playing local test reply (Esc cancels).".into());
                    feedback_is_error = false;
                }
                GtkEvent::Stop => {
                    speaker.stop();
                    let was_listening = if let Some(mut cap) = mic.take() {
                        cap.stop();
                        recorded_pcm.clear();
                        true
                    } else {
                        false
                    };
                    confirm_pill.deny();
                    if let Some(run) = &active_run {
                        run.cancel.store(true, Ordering::SeqCst);
                        feedback = Some("Stopping task...".into());
                    } else {
                        if ctrl.status.is_active() {
                            ctrl.mark_stopped();
                        }
                        feedback = Some(if was_listening {
                            "Cancelled voice recording.".into()
                        } else {
                            "Stopped.".into()
                        });
                    }
                    feedback_is_error = false;
                }
                GtkEvent::Escape { double } => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        cap.stop();
                        recorded_pcm.clear();
                        ctrl.status = AppStatus::Idle;
                        feedback = Some("Cancelled voice recording (Esc).".into());
                        feedback_is_error = false;
                    }
                    if confirm_pill.deny().is_some() {
                        ctrl.push_step("Confirmation cancelled (Esc)");
                    }
                    if draw_bridge.clear_all().is_some() {
                        ctrl.push_step("Cleared Guide drawings (Esc)");
                    }
                    if double {
                        if let Some(run) = &active_run {
                            run.cancel.store(true, Ordering::SeqCst);
                        } else if ctrl.status.is_active() {
                            ctrl.mark_stopped();
                        }
                        feedback = Some("Stopped (Esc twice)".into());
                        feedback_is_error = false;
                    }
                }
                GtkEvent::SetMode { mode } => {
                    if let Some(parsed) = Mode::parse(&mode) {
                        match ctrl.set_mode(parsed) {
                            Ok(()) => {
                                feedback = None;
                                feedback_is_error = false;
                            }
                            Err(e) => {
                                feedback = Some(e);
                                feedback_is_error = false;
                            }
                        }
                    }
                }
                GtkEvent::SetPrivate { app } => {
                    let trimmed = app.trim().to_string();
                    let next = (!trimmed.is_empty()).then_some(trimmed);
                    settings.private_app = next.clone();
                    ctrl.private_app = next;
                }
                GtkEvent::AcceptOnboarding { provider } => {
                    let chosen = provider.trim();
                    if !chosen.is_empty() {
                        settings.provider = chosen.to_string();
                    }
                    onboarding.accept_disclosure(&mut settings);
                    if let Some(path) = &settings_path {
                        let _ = settings.save(path);
                    }
                    ctrl.provider_label = provider_display_name(Some(&settings.provider));
                    if let Some(sup) = supervisor.as_mut() {
                        let spec = settings.to_brain_spec(args.port, Some(secret_store.as_ref()));
                        match sup.restart(spec) {
                            Ok(()) => {
                                brain_url = sup.brain_url().to_string();
                                owner_token = sup.owner_token().map(str::to_string);
                                feedback = None;
                                feedback_is_error = false;
                            }
                            Err(e) => {
                                feedback = Some(format!("Brain restart failed: {e}"));
                                feedback_is_error = true;
                            }
                        }
                    }
                    view = "ask";
                }
                GtkEvent::SaveSettings {
                    provider,
                    stt,
                    private_app,
                    allow_drive,
                    speak_replies,
                    api_key,
                } => {
                    let p = provider.trim();
                    if !p.is_empty() {
                        settings.provider = p.to_string();
                        if is_local_vision_provider(&settings.provider) {
                            freefall_linux::pixels::set_frame_width(1280);
                        }
                    }
                    let stt_trim = stt.trim();
                    if !stt_trim.is_empty() {
                        settings.stt = stt_trim.to_string();
                    }
                    let priv_trim = private_app.trim().to_string();
                    settings.private_app = (!priv_trim.is_empty()).then_some(priv_trim);
                    settings.allow_drive = allow_drive;
                    settings.speak_replies = speak_replies;
                    ctrl.drive_consent = allow_drive;
                    ctrl.private_app = settings.private_app.clone();
                    ctrl.provider_label = provider_display_name(Some(&settings.provider));

                    let key_pair = if api_key.trim().is_empty() {
                        None
                    } else {
                        Some((settings.provider.as_str(), api_key.as_str()))
                    };
                    let saved = if let Some(path) = &settings_path {
                        settings::apply_settings_and_key(&settings, path, key_pair, args.port, secret_store.as_mut())
                    } else {
                        if let Some((vendor, sec)) = key_pair {
                            secret_store.set_key(vendor, sec)?;
                        }
                        Ok(settings.to_brain_spec(args.port, Some(secret_store.as_ref())))
                    };
                    match saved {
                        Ok(new_spec) => {
                            if let Some(sup) = supervisor.as_mut() {
                                match sup.restart(new_spec) {
                                    Ok(()) => {
                                        brain_url = sup.brain_url().to_string();
                                        owner_token = sup.owner_token().map(str::to_string);
                                        feedback = Some("Saved settings and restarted brain.".into());
                                        feedback_is_error = false;
                                    }
                                    Err(e) => {
                                        feedback = Some(format!("Brain restart failed: {e}"));
                                        feedback_is_error = true;
                                    }
                                }
                            } else {
                                feedback = Some("Saved settings (using external brain).".into());
                                feedback_is_error = false;
                            }
                        }
                        Err(e) => {
                            feedback = Some(e);
                            feedback_is_error = true;
                        }
                    }
                }
                GtkEvent::ConfirmReply { approved, .. } => {
                    if let Some(outcome) = confirm_pill.resolve_explicit(approved, now) {
                        match outcome {
                            ConfirmOutcome::Approved => ctrl.mark_working("Confirmed action"),
                            ConfirmOutcome::Denied => ctrl.push_step("Confirmation cancelled"),
                            ConfirmOutcome::TimedOut => ctrl.push_step("Confirmation timed out"),
                        }
                    }
                }
                GtkEvent::Submit { prompt } => {
                    if ctrl.status.is_active() {
                        feedback = Some("A task is already running. Click Stop first.".into());
                        feedback_is_error = false;
                    } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                        view = "onboarding";
                        feedback = Some("Accept the privacy disclosure first.".into());
                        feedback_is_error = false;
                    } else if ctrl.mode == Mode::Background && ctrl.private_app.is_none() {
                        feedback = Some("Enter a Target app name above (e.g. Firefox) for Background mode.".into());
                        feedback_is_error = false;
                    } else {
                        match ctrl.submit_task(&prompt) {
                            Ok(submitted) => {
                                feedback = None;
                                feedback_is_error = false;
                                active_run = Some(spawn_task_worker(TaskRequest {
                                    brain_url: brain_url.clone(),
                                    owner_token: owner_token.clone(),
                                    prompt: submitted,
                                    mode: ctrl.mode,
                                    drive_consent: ctrl.drive_consent,
                                    private: ctrl.private_app.clone(),
                                    fake: args.fake,
                                    yes: args.yes || settings.disclosure_accepted,
                                    confirm_bridge: Some(confirm_bridge.clone()),
                                    draw_bridge: (ctrl.mode == Mode::Guide).then(|| draw_bridge.clone()),
                                }));
                                ctrl.push_step(format!("Capturing screen & thinking with {}...", settings.provider));
                            }
                            Err(e) => {
                                feedback = Some(e);
                                feedback_is_error = true;
                            }
                        }
                    }
                }
            }
        }

        let mut finished = false;
        if let Some(run) = &active_run {
            while let Ok(wev) = run.rx.try_recv() {
                dirty = true;
                match wev {
                    WorkerEvent::Line(l) => {
                        if settings.speak_replies
                            && let Some(spoken) = l.trim().strip_prefix("say:")
                        {
                            speaker.speak(spoken);
                        }
                        if let Some(clean) = format_activity_line(&l) {
                            ctrl.mark_working(clean);
                        }
                    }
                    WorkerEvent::Done(s) => {
                        ctrl.mark_done(s);
                        feedback = None;
                        feedback_is_error = false;
                        finished = true;
                    }
                    WorkerEvent::Failed(e) => {
                        ctrl.mark_error(&e);
                        feedback = Some(e);
                        feedback_is_error = true;
                        finished = true;
                    }
                    WorkerEvent::Stopped => {
                        ctrl.mark_stopped();
                        feedback = Some("Task stopped.".into());
                        feedback_is_error = false;
                        finished = true;
                    }
                }
            }
        }
        if finished {
            active_run = None;
        }

        if dirty || confirm_pill.is_active() {
            tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
            gtk.send_state(
                view,
                &ctrl,
                &settings,
                mic.is_some(),
                tray.is_registered(),
                feedback.as_deref(),
                feedback_is_error,
            );
            overlay.sync(&ctrl.status, &ctrl.indicator(), &confirm_pill, now);
        }

        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(target_os = "linux")]
fn run_x11_fallback_loop(ctx: InteractiveContext) -> Result<(), String> {
    use crate::confirm_ui::{ConfirmBridge, ConfirmOutcome, ConfirmPillState};
    use crate::overlay::OverlayHost;
    use crate::state::AppStatus;
    use crate::ui::HitTarget;
    use crate::ui::x11_window::{WindowEvent, X11Popover};

    let InteractiveContext {
        args,
        mut brain_url,
        mut owner_token,
        mut ctrl,
        mut settings,
        settings_path,
        mut onboarding,
        mut secret_store,
        tray,
        tray_rx,
        mut supervisor,
    } = ctx;

    let mut popover = X11Popover::create()?;
    let initial_view = if onboarding.step == OnboardingStep::Done {
        PopoverView::Ask
    } else {
        PopoverView::Onboarding
    };
    let mut model = PopoverModel {
        view: initial_view,
        visible: true,
        ..Default::default()
    };
    popover.set_visible(true);
    popover.redraw(&ctrl, &model, &settings, &onboarding);

    let (confirm_bridge, confirm_rx) = ConfirmBridge::new();
    let draw_bridge = DrawBridge::new();
    let mut confirm_pill = ConfirmPillState::default();
    let mut overlay = OverlayHost::try_create();

    let mut active_run: Option<ActiveRun> = None;
    let mut speaker = LocalSpeaker::new();
    let mut last_esc: Option<Instant> = None;

    loop {
        let now = Instant::now();
        let mut dirty = false;

        while let Ok(pending) = confirm_rx.try_recv() {
            ctrl.status = AppStatus::Paused(pending.summary.clone());
            confirm_pill.show(pending);
            dirty = true;
        }
        if let Some(ConfirmOutcome::TimedOut) = confirm_pill.tick(now) {
            ctrl.push_step("Confirmation timed out (denied)");
            dirty = true;
        }
        for (cx, cy) in overlay.poll_clicks() {
            if let Some(outcome) = confirm_pill.click(cx, cy, now) {
                match outcome {
                    ConfirmOutcome::Approved => ctrl.mark_working("Confirmed action"),
                    ConfirmOutcome::Denied => ctrl.push_step("Confirmation cancelled"),
                    ConfirmOutcome::TimedOut => ctrl.push_step("Confirmation timed out"),
                }
                dirty = true;
            }
        }

        while let Ok(action) = tray_rx.try_recv() {
            match action {
                TrayAction::TogglePopover => {
                    model.visible = !popover.is_visible();
                    popover.set_visible(model.visible);
                    dirty = true;
                }
                TrayAction::StopTask => {
                    speaker.stop();
                    confirm_pill.deny();
                    if let Some(run) = &active_run {
                        run.cancel.store(true, Ordering::SeqCst);
                    } else if ctrl.status.is_active() {
                        ctrl.mark_stopped();
                    }
                    dirty = true;
                }
            }
        }

        for ev in popover.poll_events(model.view) {
            dirty = true;
            match ev {
                WindowEvent::Expose => {}
                WindowEvent::CloseRequested | WindowEvent::Click(HitTarget::Close) => {
                    if tray.is_registered() {
                        model.visible = false;
                        popover.set_visible(false);
                    } else {
                        if let Some(run) = &active_run {
                            run.cancel.store(true, Ordering::SeqCst);
                        }
                        if let Some(sup) = supervisor.as_mut() {
                            sup.stop();
                        }
                        return Ok(());
                    }
                }
                WindowEvent::Char(c) => model.push_char(c),
                WindowEvent::Backspace => model.backspace(),
                WindowEvent::Escape => {
                    if confirm_pill.deny().is_some() {
                        ctrl.push_step("Confirmation cancelled (Esc)");
                    }
                    if draw_bridge.clear_all().is_some() {
                        ctrl.push_step("Cleared Guide drawings (Esc)");
                    }
                    let now = Instant::now();
                    let double = last_esc.is_some_and(|prev| now.duration_since(prev) <= Duration::from_secs(1));
                    last_esc = Some(now);
                    if double {
                        if let Some(run) = &active_run {
                            run.cancel.store(true, Ordering::SeqCst);
                        }
                        model.feedback = Some("Stopped (Esc twice)".into());
                    }
                }
                WindowEvent::Click(HitTarget::ToggleSettings) => {
                    model.view = if model.view == PopoverView::Settings {
                        PopoverView::Ask
                    } else {
                        PopoverView::Settings
                    };
                    model.feedback = None;
                }
                WindowEvent::Click(HitTarget::SelectPreset(idx)) => {
                    if model.view == PopoverView::Settings || onboarding.step == OnboardingStep::ModelPicker {
                        onboarding.select_preset(idx, &mut settings);
                        ctrl.provider_label = provider_display_name(Some(&settings.provider));
                    }
                }
                WindowEvent::Click(HitTarget::ToggleDriveConsent) => {
                    settings.allow_drive = !settings.allow_drive;
                    ctrl.drive_consent = settings.allow_drive;
                }
                WindowEvent::Click(HitTarget::SaveSettings) => {
                    let draft_key = model.take_api_key_draft();
                    let key_pair = if draft_key.trim().is_empty() {
                        None
                    } else {
                        Some((settings.provider.as_str(), draft_key.as_str()))
                    };
                    let saved = if let Some(path) = &settings_path {
                        settings::apply_settings_and_key(&settings, path, key_pair, args.port, secret_store.as_mut())
                    } else {
                        if let Some((vendor, sec)) = key_pair {
                            secret_store.set_key(vendor, sec)?;
                        }
                        Ok(settings.to_brain_spec(args.port, Some(secret_store.as_ref())))
                    };
                    match saved {
                        Ok(new_spec) => {
                            ctrl.provider_label = provider_display_name(Some(&settings.provider));
                            if let Some(sup) = supervisor.as_mut() {
                                match sup.restart(new_spec) {
                                    Ok(()) => {
                                        brain_url = sup.brain_url().to_string();
                                        owner_token = sup.owner_token().map(str::to_string);
                                        model.feedback = Some("Saved (keyring) & restarted brain".into());
                                    }
                                    Err(e) => model.feedback = Some(format!("Brain restart failed: {e}")),
                                }
                            } else {
                                model.feedback = Some("Saved settings (external brain)".into());
                            }
                        }
                        Err(e) => model.feedback = Some(e),
                    }
                }
                WindowEvent::Click(HitTarget::OnboardingNext) => match onboarding.step {
                    OnboardingStep::ModelPicker => onboarding.advance_to_disclosure(),
                    OnboardingStep::Disclosure => {
                        onboarding.accept_disclosure(&mut settings);
                        if let Some(path) = &settings_path {
                            let _ = settings.save(path);
                        }
                        ctrl.provider_label = provider_display_name(Some(&settings.provider));
                        if let Some(sup) = supervisor.as_mut() {
                            let spec = settings.to_brain_spec(args.port, Some(secret_store.as_ref()));
                            if sup.restart(spec).is_ok() {
                                brain_url = sup.brain_url().to_string();
                                owner_token = sup.owner_token().map(str::to_string);
                            }
                        }
                        model.view = PopoverView::Ask;
                        model.feedback = Some("Ready — try a safe Dry-run prompt".into());
                    }
                    OnboardingStep::Done => model.view = PopoverView::Ask,
                },
                WindowEvent::Click(HitTarget::OnboardingBack) => {
                    onboarding.decline_disclosure(&mut settings);
                }
                WindowEvent::Enter => {
                    if model.view == PopoverView::Ask && !ctrl.status.is_active() {
                        if !args.fake && !settings.can_capture_real_screen(args.yes) {
                            model.view = PopoverView::Onboarding;
                            model.feedback = Some("Accept privacy disclosure first".into());
                        } else {
                            let prompt = model.take_prompt();
                            match ctrl.submit_task(&prompt) {
                                Ok(submitted) => {
                                    model.feedback = None;
                                    active_run = Some(spawn_task_worker(TaskRequest {
                                        brain_url: brain_url.clone(),
                                        owner_token: owner_token.clone(),
                                        prompt: submitted,
                                        mode: ctrl.mode,
                                        drive_consent: ctrl.drive_consent,
                                        private: ctrl.private_app.clone(),
                                        fake: args.fake,
                                        yes: args.yes || settings.disclosure_accepted,
                                        confirm_bridge: Some(confirm_bridge.clone()),
                                        draw_bridge: (ctrl.mode == Mode::Guide).then(|| draw_bridge.clone()),
                                    }));
                                }
                                Err(e) => model.feedback = Some(e),
                            }
                        }
                    }
                }
                WindowEvent::Click(HitTarget::Mode(mode)) => match ctrl.set_mode(mode) {
                    Ok(()) => model.feedback = None,
                    Err(e) => model.feedback = Some(e),
                },
                WindowEvent::Click(HitTarget::InputBox) => {}
                WindowEvent::Click(HitTarget::SubmitOrStop) => {
                    if ctrl.status.is_active() {
                        if let Some(run) = &active_run {
                            run.cancel.store(true, Ordering::SeqCst);
                        }
                    } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                        model.view = PopoverView::Onboarding;
                        model.feedback = Some("Accept privacy disclosure first".into());
                    } else {
                        let prompt = model.take_prompt();
                        match ctrl.submit_task(&prompt) {
                            Ok(submitted) => {
                                model.feedback = None;
                                active_run = Some(spawn_task_worker(TaskRequest {
                                    brain_url: brain_url.clone(),
                                    owner_token: owner_token.clone(),
                                    prompt: submitted,
                                    mode: ctrl.mode,
                                    drive_consent: ctrl.drive_consent,
                                    private: ctrl.private_app.clone(),
                                    fake: args.fake,
                                    yes: args.yes || settings.disclosure_accepted,
                                    confirm_bridge: Some(confirm_bridge.clone()),
                                    draw_bridge: (ctrl.mode == Mode::Guide).then(|| draw_bridge.clone()),
                                }));
                                ctrl.push_step(format!("Capturing screen & thinking with {}...", settings.provider));
                            }
                            Err(e) => model.feedback = Some(e),
                        }
                    }
                }
            }
        }

        let mut finished = false;
        if let Some(run) = &active_run {
            while let Ok(wev) = run.rx.try_recv() {
                dirty = true;
                match wev {
                    WorkerEvent::Line(l) => {
                        if settings.speak_replies
                            && let Some(spoken) = l.trim().strip_prefix("say:")
                        {
                            speaker.speak(spoken);
                        }
                        if let Some(clean) = format_activity_line(&l) {
                            ctrl.mark_working(clean);
                        }
                    }
                    WorkerEvent::Done(s) => {
                        ctrl.mark_done(s);
                        finished = true;
                    }
                    WorkerEvent::Failed(e) => {
                        ctrl.mark_error(e);
                        finished = true;
                    }
                    WorkerEvent::Stopped => {
                        ctrl.mark_stopped();
                        finished = true;
                    }
                }
            }
        }
        if finished {
            active_run = None;
        }

        if dirty || confirm_pill.is_active() {
            tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
            popover.redraw(&ctrl, &model, &settings, &onboarding);
            overlay.sync(&ctrl.status, &ctrl.indicator(), &confirm_pill, now);
        }

        std::thread::sleep(Duration::from_millis(25));
    }
}

/// True for local OpenAI-compatible servers where 1280px frames cut vision latency dramatically.
fn is_local_vision_provider(spec: &str) -> bool {
    let lower = spec.trim().to_ascii_lowercase();
    lower.starts_with("ollama:") || lower.starts_with("lmstudio:") || lower.starts_with("vllm:")
}

/// Format raw runner lines into crisp, scannable desktop Activity entries.
fn format_activity_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("session ")
        || trimmed.starts_with("brain verified")
        || trimmed.starts_with("hosted services:")
        || trimmed.starts_with("consent:")
        || trimmed.starts_with("Freefall is sharing ")
    {
        return None;
    }
    if let Some(answer) = trimmed.strip_prefix("say:") {
        return Some(format!("Freefall: {}", answer.trim()));
    }
    if let Some(status) = trimmed.strip_prefix("status:") {
        return Some(format!("Status: {}", status.trim()));
    }
    Some(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_args_handles_desktop_flags() {
        let a = parse_args(
            [
                "--provider",
                "fake:demo",
                "--decider",
                "local",
                "--port",
                "18770",
                "--allow-drive",
                "--fake",
                "--yes",
                "--smoke-test",
            ]
            .into_iter()
            .map(String::from),
        )
        .unwrap();
        assert_eq!(a.provider.as_deref(), Some("fake:demo"));
        assert_eq!(a.decider.as_deref(), Some("local"));
        assert_eq!(a.port, Some(18770));
        assert!(a.allow_drive);
        assert!(a.fake);
        assert!(a.yes);
        assert!(a.smoke_test);
    }

    #[test]
    fn parse_args_rejects_unknown_flag_and_bad_port() {
        assert!(parse_args(["--bogus".into()]).is_err());
        assert!(parse_args(["--port".into(), "not-a-port".into()]).is_err());
    }
}
