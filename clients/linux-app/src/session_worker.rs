//! Persistent WebSocket session worker matching macOS `ClientSession.swift`.
//!
//! Keeps a single live connection to the Freefall brain open across tasks so
//! push-to-talk, typed prompts, Live mode, Answer Insert, Memory sync, and
//! on-screen Buddy/Guide updates respond with zero reconnect overhead.

#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_RESUME_RETRIES: u8 = 3;
const RESUME_WAIT_SECS: u64 = 3;
const HANDS_OFF_GRACE_MS: u64 = 2500;

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn arm_grace(grace: &AtomicU64, duration_ms: u64) {
    grace.store(now_epoch_ms().saturating_add(duration_ms), Ordering::Relaxed);
}

use freefall_client_core::fakes;
use freefall_client_core::lines::{self, Button, Line};
use freefall_client_core::privacy::CaptureScope;
use freefall_client_core::protocol::{BrainEvent, DrawBy, DrawKind, Mode};
use freefall_client_core::runner::FAKE_TARGET;
use freefall_client_core::safety::{PointerTolerance, UserEventKind};
use freefall_client_core::transport::WsTransport;
use freefall_client_core::{Client, ClientConfig};
use freefall_linux::audio::{AudioPlayback, CHUNK_SAMPLES};

use crate::APP_CLIENT_NAME;
use crate::confirm_ui::ConfirmBridge;
use crate::draw::DrawBridge;

/// Session connection & capability parameters.
#[derive(Debug, Clone)]
pub struct SessionParams {
    pub brain_url: String,
    pub owner_token: Option<String>,
    pub mode: Mode,
    pub drive_consent: bool,
    pub confirm_risky: bool,
    pub assistive_pointer: bool,
    pub private_app: Option<String>,
    pub capture_display: u32,
    pub fake: bool,
    /// True once first-run privacy disclosure has been accepted (or `--fake`/`--yes`),
    /// allowing live frame streaming for both local prompts and external MCP/REST tools.
    pub can_capture: bool,
    pub speak: bool,
    pub drawing_on: bool,
    pub memory_text: Option<String>,
}

/// Commands sent from the UI loop to the persistent session thread.
pub enum SessionCommand {
    Reconnect(SessionParams),
    Ask { text: String, replay: bool },
    VoiceUtterance { samples: Vec<i16> },
    LiveAudioChunk { samples: Vec<i16> },
    StartLive { speak: bool },
    StopLive,
    InsertAnswer { text: String },
    SetMemory { text: String },
    Stop,
    ArmGrace { duration_ms: u64 },
    ClearDrawings,
    Shutdown,
}

/// Structured events streamed back from the persistent session to the UI & overlay.
#[derive(Debug, Clone)]
pub enum SessionEvent {
    Connection {
        /// `"connecting"`, `"connected"`, or `"unreachable"`.
        status: String,
        detail: Option<String>,
        provider: Option<String>,
        stt: Option<String>,
    },
    Label(String),
    ModeSynced {
        mode: Mode,
        target_app: Option<String>,
    },
    TaskStarted {
        id: String,
        title: String,
        mode: Mode,
    },
    StepPlanned {
        id: String,
        text: String,
        x: Option<f64>,
        y: Option<f64>,
        is_click: bool,
    },
    StepFinished {
        id: String,
        ok: bool,
        duration_ms: u64,
        detail: Option<String>,
    },
    Said {
        text: String,
    },
    TaskFinished {
        landed: bool,
        state: String,
        note: Option<String>,
        interrupted: bool,
    },
    ResumeScheduled {
        attempt: u8,
        max_attempts: u8,
        wait_secs: u64,
    },
    Resuming {
        attempt: u8,
        max_attempts: u8,
    },
    LiveState {
        on: bool,
        detail: Option<String>,
        error: Option<String>,
    },
    LiveTranscript {
        role: String,
        text: String,
    },
    DrawUpdated,
    Error {
        message: String,
    },
}

/// Handle to the persistent session background thread.
pub struct SessionHandle {
    tx: Sender<SessionCommand>,
    rx: Receiver<SessionEvent>,
    _thread: JoinHandle<()>,
}

impl SessionHandle {
    pub fn spawn(initial: SessionParams, confirm_bridge: ConfirmBridge, draw_bridge: DrawBridge) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let handle = std::thread::Builder::new()
            .name("freefall-session".into())
            .spawn(move || session_thread(initial, cmd_rx, ev_tx, confirm_bridge, draw_bridge))
            .expect("spawn freefall-session thread");
        Self {
            tx: cmd_tx,
            rx: ev_rx,
            _thread: handle,
        }
    }

    pub fn send(&self, cmd: SessionCommand) {
        let _ = self.tx.send(cmd);
    }

    pub fn poll_events(&self) -> Vec<SessionEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }
}

/// Format a Freefall command line into a clean human-readable step for the Now timeline.
pub fn describe_command_line(line: &str) -> (String, Option<(f64, f64)>, bool) {
    match lines::parse(line) {
        Ok(Line::Click { x, y, button, count }) => {
            let verb = if count >= 2 {
                "Double-click"
            } else if button == Button::Right {
                "Right-click"
            } else if button == Button::Middle {
                "Middle-click"
            } else {
                "Click"
            };
            (format!("{verb} ({x}, {y})"), Some((x as f64, y as f64)), true)
        }
        Ok(Line::Double { x, y }) => (format!("Double-click ({x}, {y})"), Some((x as f64, y as f64)), true),
        Ok(Line::Move { x, y }) => (format!("Move to ({x}, {y})"), Some((x as f64, y as f64)), false),
        Ok(Line::Drag { x1, y1, x2, y2 }) => (
            format!("Drag ({x1}, {y1}) → ({x2}, {y2})"),
            Some((x2 as f64, y2 as f64)),
            true,
        ),
        Ok(Line::Scroll { x, y, dx, dy }) => {
            let dir = if dy > 0 {
                "down"
            } else if dy < 0 {
                "up"
            } else if dx > 0 {
                "right"
            } else {
                "left"
            };
            (format!("Scroll {dir}"), Some((x as f64, y as f64)), false)
        }
        Ok(Line::Type { text }) => {
            let preview: String = text.chars().take(36).collect();
            (format!("Type \"{preview}\""), None, false)
        }
        Ok(Line::Press { keys }) => (format!("Press {}", keys.join("+")), None, false),
        Ok(Line::Open { target }) => (format!("Open {target}"), None, false),
        Ok(Line::Wait { ms }) => (format!("Wait {ms} ms"), None, false),
        Ok(Line::PressElement { n }) => (format!("Press element #{n}"), None, true),
        Ok(Line::TypeElement { n, text }) => {
            let preview: String = text.chars().take(30).collect();
            (format!("Type \"{preview}\" into #{n}"), None, false)
        }
        Ok(Line::FocusElement { n }) => (format!("Focus element #{n}"), None, false),
        Ok(Line::Hold { key }) => (format!("Hold {key}"), None, false),
        Ok(Line::Release { key }) => (format!("Release {key}"), None, false),
        Ok(Line::Draw { verb, .. }) => (format!("Draw ({verb})"), None, false),
        Ok(Line::NoInput { verb }) => (verb, None, false),
        Err(_) => (line.trim().chars().take(60).collect(), None, false),
    }
}

struct LiveConn {
    client: Client<WsTransport>,
    playback: Option<std::rc::Rc<std::cell::RefCell<AudioPlayback>>>,
    params: SessionParams,
    grace_until_ms: Arc<AtomicU64>,
    emitted_said: usize,
    emitted_labels: usize,
    emitted_results: usize,
    emitted_transcripts: usize,
    task_active: bool,
    task_seq: u64,
    active_prompt: Option<String>,
    resume_retries: u8,
    resume_at: Option<Instant>,
    resuming_continuation: bool,
    user_interrupted: bool,
    step_started: HashMap<String, Instant>,
    last_frame: Instant,
}

fn connect_session(
    params: &SessionParams,
    confirm_bridge: &ConfirmBridge,
    draw_bridge: &DrawBridge,
    ev_tx: &Sender<SessionEvent>,
) -> Result<LiveConn, String> {
    let _ = ev_tx.send(SessionEvent::Connection {
        status: "connecting".into(),
        detail: Some(format!("Connecting to {}...", params.brain_url)),
        provider: None,
        stt: None,
    });

    let backend_mode = if params.drive_consent {
        Mode::Drive
    } else {
        params.mode
    };
    let (backends, target, mut monitor) = if params.fake {
        (
            fakes::backends(params.private_app.as_ref().map(|_| FAKE_TARGET)).0,
            None,
            None,
        )
    } else {
        let real = freefall_linux::real_backends(backend_mode, params.private_app.as_deref())?;
        let mon = freefall_linux::require_monitor(backend_mode, real.monitor)
            .map_err(|why| freefall_linux::with_cause(why, real.monitor_error))?;
        (real.backends, real.target, Some(mon))
    };

    let mut cfg = ClientConfig::new(APP_CLIENT_NAME);
    cfg.owner_token = params.owner_token.clone();
    cfg.mode = params.mode;
    cfg.drive_consent = params.drive_consent;
    cfg.confirmations = Some(params.confirm_risky);
    cfg.pointer_tolerance = if params.assistive_pointer {
        PointerTolerance::Assistive
    } else {
        PointerTolerance::Standard
    };
    cfg.live_capable = true;
    cfg.voice_out_capable = params.speak;
    cfg.draw_capable = params.drawing_on;
    cfg.supported_modes = vec![Mode::DryRun, Mode::Background, Mode::Guide];
    if params.drive_consent {
        cfg.supported_modes.push(Mode::Drive);
    }
    let active_display = if backends.capture.display_bounds(params.capture_display).is_some() {
        params.capture_display
    } else {
        1
    };
    cfg.scope = CaptureScope::FullScreen {
        display: active_display,
    };
    if let Some(name) = &params.private_app {
        let binding = match target {
            Some(b) => b,
            None if params.fake => FAKE_TARGET,
            None => {
                return Err(format!(
                    "Could not find a visible window for '{name}' (Private mode). Open it or clear the App field to capture the whole screen."
                ));
            }
        };
        cfg.scope = CaptureScope::Private {
            display: active_display,
            binding,
            name: name.clone(),
        };
    }

    let transport = WsTransport::connect(&params.brain_url, Duration::from_secs(4))?;
    let mut client = Client::new(cfg, transport, backends);

    let non_acting = matches!(params.mode, Mode::DryRun | Mode::Guide);
    let grace_until_ms = Arc::new(AtomicU64::new(0));
    let grace_mon = grace_until_ms.clone();
    client.set_user_monitor(Box::new(move || {
        let mut evs = monitor.as_mut().map(|m| m.drain()).unwrap_or_default();
        if non_acting || now_epoch_ms() < grace_mon.load(Ordering::Relaxed) {
            evs.retain(|e| matches!(e.kind, UserEventKind::KeyDown { escape: true }));
        }
        evs
    }));
    client.set_confirm_handler(confirm_bridge.handler());
    if params.drawing_on {
        let hooks = draw_bridge.hooks();
        let draw_ev_tx = ev_tx.clone();
        let mut inner_draw = hooks.handler;
        client.set_draw_handler(Box::new(move |cmd| {
            let res = inner_draw(cmd);
            if res.is_ok() {
                let _ = draw_ev_tx.send(SessionEvent::DrawUpdated);
            }
            res
        }));
        let clear_ev_tx = ev_tx.clone();
        let mut inner_clear = hooks.clear;
        client.set_draw_clear_handler(Box::new(move || {
            let res = inner_clear();
            if res.is_some() {
                let _ = clear_ev_tx.send(SessionEvent::DrawUpdated);
            }
            res
        }));
    }

    let playback = if params.speak {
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

    let created = client.start(Duration::from_secs(5))?;
    if let Some(mem) = &params.memory_text
        && !mem.trim().is_empty()
    {
        let _ = client.send_memory(mem);
    }
    let mut last_frame = Instant::now() - Duration::from_secs(10);
    if params.can_capture && client.capture_once().unwrap_or(false) {
        last_frame = Instant::now();
    }

    let _ = ev_tx.send(SessionEvent::Connection {
        status: "connected".into(),
        detail: None,
        provider: created.provider,
        stt: created.stt,
    });

    Ok(LiveConn {
        client,
        playback,
        params: params.clone(),
        grace_until_ms,
        emitted_said: 0,
        emitted_labels: 0,
        emitted_results: 0,
        emitted_transcripts: 0,
        task_active: false,
        task_seq: 0,
        active_prompt: None,
        resume_retries: 0,
        resume_at: None,
        resuming_continuation: false,
        user_interrupted: false,
        step_started: HashMap::new(),
        last_frame,
    })
}

fn ensure_frame(conn: &mut LiveConn) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !conn.client.capture_once()? {
        if Instant::now() >= deadline {
            if let Some(app) = &conn.params.private_app {
                return Err(format!(
                    "Could not capture a screen frame for Private app '{app}'. Make sure its window is visible on this workspace, or clear the App field to share the whole screen."
                ));
            }
            return Err("could not capture a screen frame".into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    conn.last_frame = Instant::now();
    Ok(())
}

fn session_thread(
    initial: SessionParams,
    cmd_rx: Receiver<SessionCommand>,
    ev_tx: Sender<SessionEvent>,
    confirm_bridge: ConfirmBridge,
    draw_bridge: DrawBridge,
) {
    let mut params = initial;
    let mut conn: Option<LiveConn> = None;
    let mut next_reconnect = Instant::now();

    loop {
        // 1. Drain any pending UI commands first.
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                SessionCommand::Shutdown => return,
                SessionCommand::Reconnect(new_params) => {
                    params = new_params;
                    conn = None;
                    next_reconnect = Instant::now();
                }
                SessionCommand::SetMemory { text } => {
                    params.memory_text = if text.trim().is_empty() {
                        None
                    } else {
                        Some(text.clone())
                    };
                    if let Some(c) = conn.as_mut() {
                        let _ = c.client.send_memory(&text);
                    }
                }
                SessionCommand::ClearDrawings => {
                    if let Some(ids) = draw_bridge.clear_all() {
                        let _ = ev_tx.send(SessionEvent::DrawUpdated);
                        if let Some(c) = conn.as_mut() {
                            let _ = c.client.send_draw_event(DrawKind::Cleared, Some(ids), DrawBy::User);
                        }
                    }
                }
                SessionCommand::ArmGrace { duration_ms } => {
                    if let Some(c) = conn.as_mut() {
                        arm_grace(&c.grace_until_ms, duration_ms);
                    }
                }
                SessionCommand::Stop => {
                    if let Some(c) = conn.as_mut() {
                        if let Some(pb) = &c.playback {
                            pb.borrow_mut().stop();
                        }
                        if c.client.live_on {
                            let _ = c.client.stop_live();
                        }
                        // Trigger stop on the brain, then cleanly reconnect so the
                        // persistent session stays ready for the next request.
                        c.task_active = false;
                        c.active_prompt = None;
                        c.resume_retries = 0;
                        c.resume_at = None;
                        c.resuming_continuation = false;
                        conn = None;
                        next_reconnect = Instant::now();
                        let _ = ev_tx.send(SessionEvent::TaskFinished {
                            landed: false,
                            state: "stopped".into(),
                            note: Some("Stopped by user.".into()),
                            interrupted: false,
                        });
                    }
                }
                SessionCommand::Ask { text, replay } => {
                    if conn.is_none() {
                        match connect_session(&params, &confirm_bridge, &draw_bridge, &ev_tx) {
                            Ok(c) => conn = Some(c),
                            Err(e) => {
                                let _ = ev_tx.send(SessionEvent::Error { message: e });
                                continue;
                            }
                        }
                    }
                    if let Some(c) = conn.as_mut() {
                        c.client.reset_stop();
                        arm_grace(&c.grace_until_ms, HANDS_OFF_GRACE_MS);
                        c.user_interrupted = false;
                        c.resume_retries = 0;
                        c.resume_at = None;
                        c.resuming_continuation = false;
                        c.active_prompt = Some(text.clone());
                        c.step_started.clear();
                        c.task_seq += 1;
                        let task_id = format!("t_{}", c.task_seq);
                        if let Err(e) = ensure_frame(c).and_then(|()| c.client.send_text_opts(&text, replay)) {
                            let _ = ev_tx.send(SessionEvent::Error { message: e });
                            conn = None;
                            next_reconnect = Instant::now() + Duration::from_secs(1);
                        } else {
                            c.task_active = true;
                            let _ = ev_tx.send(SessionEvent::TaskStarted {
                                id: task_id,
                                title: text,
                                mode: c.params.mode,
                            });
                        }
                    }
                }
                SessionCommand::VoiceUtterance { samples } => {
                    if conn.is_none() {
                        match connect_session(&params, &confirm_bridge, &draw_bridge, &ev_tx) {
                            Ok(c) => conn = Some(c),
                            Err(e) => {
                                let _ = ev_tx.send(SessionEvent::Error { message: e });
                                continue;
                            }
                        }
                    }
                    if let Some(c) = conn.as_mut() {
                        c.client.reset_stop();
                        arm_grace(&c.grace_until_ms, HANDS_OFF_GRACE_MS);
                        c.user_interrupted = false;
                        c.resume_retries = 0;
                        c.resume_at = None;
                        c.resuming_continuation = false;
                        c.active_prompt = None;
                        c.step_started.clear();
                        let send_res = ensure_frame(c).and_then(|()| {
                            for chunk in samples.chunks(CHUNK_SAMPLES) {
                                c.client.send_audio_pcm16(chunk)?;
                            }
                            c.client.end_audio()
                        });
                        if let Err(e) = send_res {
                            let _ = ev_tx.send(SessionEvent::Error { message: e });
                            conn = None;
                            next_reconnect = Instant::now() + Duration::from_secs(1);
                        } else {
                            c.task_active = true;
                        }
                    }
                }
                SessionCommand::LiveAudioChunk { samples } => {
                    if let Some(c) = conn.as_mut()
                        && c.client.live_on
                    {
                        for chunk in samples.chunks(CHUNK_SAMPLES) {
                            if c.client.send_audio_pcm16(chunk).is_err() {
                                conn = None;
                                next_reconnect = Instant::now() + Duration::from_secs(1);
                                break;
                            }
                        }
                    }
                }
                SessionCommand::StartLive { speak } => {
                    if conn.is_none() {
                        match connect_session(&params, &confirm_bridge, &draw_bridge, &ev_tx) {
                            Ok(c) => conn = Some(c),
                            Err(e) => {
                                let _ = ev_tx.send(SessionEvent::LiveState {
                                    on: false,
                                    detail: None,
                                    error: Some(e),
                                });
                                continue;
                            }
                        }
                    }
                    if let Some(c) = conn.as_mut() {
                        c.client.reset_stop();
                        if let Err(e) = ensure_frame(c).and_then(|()| c.client.start_live(None, Some(speak))) {
                            let _ = ev_tx.send(SessionEvent::LiveState {
                                on: false,
                                detail: None,
                                error: Some(e),
                            });
                        }
                    }
                }
                SessionCommand::StopLive => {
                    if let Some(c) = conn.as_mut() {
                        let _ = c.client.stop_live();
                    }
                }
                SessionCommand::InsertAnswer { text } => {
                    if let Some(c) = conn.as_mut() {
                        c.client.reset_stop();
                        if let Err(e) = ensure_frame(c).and_then(|()| c.client.send_answer_insert(&text)) {
                            let _ = ev_tx.send(SessionEvent::Error { message: e });
                        } else {
                            c.task_active = true;
                        }
                    }
                }
            }
        }

        // 2. Establish or restore persistent connection when disconnected.
        if conn.is_none() && Instant::now() >= next_reconnect {
            match connect_session(&params, &confirm_bridge, &draw_bridge, &ev_tx) {
                Ok(c) => conn = Some(c),
                Err(e) => {
                    let _ = ev_tx.send(SessionEvent::Connection {
                        status: "unreachable".into(),
                        detail: Some(e),
                        provider: None,
                        stt: None,
                    });
                    next_reconnect = Instant::now() + Duration::from_secs(3);
                }
            }
        }

        // 3. Pump the live persistent session.
        if let Some(c) = conn.as_mut() {
            if let Err(e) = c.client.poll_user() {
                let _ = ev_tx.send(SessionEvent::Error { message: e });
                conn = None;
                next_reconnect = Instant::now() + Duration::from_secs(1);
                continue;
            }
            if c.client.stopped() {
                if let Some(pb) = &c.playback {
                    pb.borrow_mut().stop();
                }
                c.resume_at = None;
                c.active_prompt = None;
                c.resume_retries = 0;
                c.resuming_continuation = false;
                if c.task_active {
                    c.task_active = false;
                    let _ = ev_tx.send(SessionEvent::TaskFinished {
                        landed: false,
                        state: "stopped".into(),
                        note: Some("Stopped (Esc twice).".into()),
                        interrupted: false,
                    });
                }
                // Reconnect fresh so Esc twice ends the brain job cleanly and leaves
                // the app ready for the next task.
                conn = None;
                next_reconnect = Instant::now() + Duration::from_millis(200);
                continue;
            }

            // Auto-resume a paused task after the hands-off settle delay (up to 3 retries).
            if let Some(at) = c.resume_at
                && Instant::now() >= at
            {
                c.resume_at = None;
                if let Some(orig) = c.active_prompt.clone() {
                    arm_grace(&c.grace_until_ms, HANDS_OFF_GRACE_MS);
                    let _ = c.client.poll_user();
                    c.client.reset_stop();
                    c.user_interrupted = false;
                    c.resuming_continuation = true;
                    let attempt = c.resume_retries;
                    let cont = format!("Continue and finish this task from the current screen state: {orig}");
                    let _ = ev_tx.send(SessionEvent::Resuming {
                        attempt,
                        max_attempts: MAX_RESUME_RETRIES,
                    });
                    if let Err(e) = ensure_frame(c).and_then(|()| c.client.send_text_opts(&cont, false)) {
                        c.active_prompt = None;
                        c.resume_retries = 0;
                        c.resuming_continuation = false;
                        let _ = ev_tx.send(SessionEvent::TaskFinished {
                            landed: false,
                            state: "failed".into(),
                            note: Some(e),
                            interrupted: false,
                        });
                    } else {
                        c.task_active = true;
                    }
                }
            }

            match c.client.pump(Duration::from_millis(35)) {
                Ok(ev) => {
                    // Emit any newly planned commands with human-readable descriptions + screen coords.
                    if let Some(BrainEvent::Commands(batch)) = &ev {
                        for wc in &batch.cmds {
                            let (desc, pt, is_click) = describe_command_line(&wc.line);
                            let fseq = wc.frame_seq.or(batch.frame_seq);
                            let screen_pt = pt.and_then(|(x, y)| c.client.frame_point_to_screen(fseq, x, y));
                            c.step_started.insert(wc.cmd_id.clone(), Instant::now());
                            let _ = ev_tx.send(SessionEvent::StepPlanned {
                                id: wc.cmd_id.clone(),
                                text: desc,
                                x: screen_pt.map(|p| p.0),
                                y: screen_pt.map(|p| p.1),
                                is_click,
                            });
                        }
                    }

                    // Drain finished command results.
                    while c.emitted_results < c.client.results.len() {
                        let r = &c.client.results[c.emitted_results];
                        c.emitted_results += 1;
                        let dur_ms = c
                            .step_started
                            .remove(&r.cmd_id)
                            .map(|t| t.elapsed().as_millis() as u64)
                            .unwrap_or(0);
                        if r.error
                            .as_deref()
                            .is_some_and(|e| e.contains("interrupted by the user"))
                        {
                            c.user_interrupted = true;
                        }
                        let _ = ev_tx.send(SessionEvent::StepFinished {
                            id: r.cmd_id.clone(),
                            ok: r.ok,
                            duration_ms: dur_ms,
                            detail: r.error.clone(),
                        });
                    }

                    // Drain spoken / text answers.
                    while c.emitted_said < c.client.said.len() {
                        let text = c.client.said[c.emitted_said].clone();
                        c.emitted_said += 1;
                        let _ = ev_tx.send(SessionEvent::Said { text });
                    }

                    // Drain status labels.
                    while c.emitted_labels < c.client.labels.len() {
                        let lbl = c.client.labels[c.emitted_labels].clone();
                        c.emitted_labels += 1;
                        let _ = ev_tx.send(SessionEvent::Label(lbl));
                    }

                    // Drain Live transcripts.
                    while c.emitted_transcripts < c.client.live_transcripts.len() {
                        let lt = &c.client.live_transcripts[c.emitted_transcripts];
                        c.emitted_transcripts += 1;
                        let _ = ev_tx.send(SessionEvent::LiveTranscript {
                            role: lt.role.clone(),
                            text: lt.text.clone(),
                        });
                    }

                    // Handle task / mode / live / error lifecycle events.
                    match ev {
                        Some(BrainEvent::Label(lbl)) => {
                            if let Some(m) = lbl.mode {
                                let _ = ev_tx.send(SessionEvent::ModeSynced {
                                    mode: m,
                                    target_app: lbl.target_app,
                                });
                            }
                        }
                        Some(BrainEvent::TaskUpdated(t)) => {
                            if t.state == "active" && !t.title.trim().is_empty() {
                                c.task_active = true;
                                arm_grace(&c.grace_until_ms, HANDS_OFF_GRACE_MS);
                                if c.params.can_capture && c.client.capture_once().unwrap_or(false) {
                                    c.last_frame = Instant::now();
                                }
                                if c.resuming_continuation {
                                    // Keep the existing task card and original prompt across resume retries.
                                    c.resuming_continuation = false;
                                } else {
                                    c.task_seq += 1;
                                    c.resume_retries = 0;
                                    c.resume_at = None;
                                    if c.active_prompt.is_none() {
                                        c.active_prompt = Some(t.title.clone());
                                    }
                                    let _ = ev_tx.send(SessionEvent::TaskStarted {
                                        id: format!("t_{}", c.task_seq),
                                        title: t.title.clone(),
                                        mode: c.params.mode,
                                    });
                                }
                            } else if t.state == "done" {
                                c.task_active = false;
                                c.active_prompt = None;
                                c.resume_retries = 0;
                                c.resume_at = None;
                                c.resuming_continuation = false;
                                let _ = ev_tx.send(SessionEvent::TaskFinished {
                                    landed: true,
                                    state: "done".into(),
                                    note: None,
                                    interrupted: false,
                                });
                            } else if t.state == "stopped" {
                                c.task_active = false;
                                if c.user_interrupted
                                    && !c.client.stopped()
                                    && c.active_prompt.is_some()
                                    && c.resume_retries < MAX_RESUME_RETRIES
                                {
                                    c.resume_retries += 1;
                                    c.user_interrupted = false;
                                    c.resume_at = Some(Instant::now() + Duration::from_secs(RESUME_WAIT_SECS));
                                    // Ignore trailing hand-off movement during the settle countdown (Esc twice still stops).
                                    arm_grace(&c.grace_until_ms, RESUME_WAIT_SECS * 1000);
                                    let _ = ev_tx.send(SessionEvent::ResumeScheduled {
                                        attempt: c.resume_retries,
                                        max_attempts: MAX_RESUME_RETRIES,
                                        wait_secs: RESUME_WAIT_SECS,
                                    });
                                } else {
                                    let note = if c.user_interrupted {
                                        Some(format!(
                                            "Stopped after {} resume attempts (user input detected).",
                                            c.resume_retries
                                        ))
                                    } else {
                                        Some("Task stopped.".into())
                                    };
                                    let interrupted = c.user_interrupted;
                                    c.user_interrupted = false;
                                    c.active_prompt = None;
                                    c.resume_retries = 0;
                                    c.resume_at = None;
                                    c.resuming_continuation = false;
                                    let _ = ev_tx.send(SessionEvent::TaskFinished {
                                        landed: false,
                                        state: "stopped".into(),
                                        note,
                                        interrupted,
                                    });
                                }
                            }
                        }
                        Some(BrainEvent::LiveState(ls)) => {
                            let _ = ev_tx.send(SessionEvent::LiveState {
                                on: ls.on,
                                detail: ls.provider,
                                error: ls.error,
                            });
                        }
                        Some(BrainEvent::Error(e)) => {
                            c.task_active = false;
                            let _ = ev_tx.send(SessionEvent::Error { message: e.message });
                        }
                        _ => {}
                    }

                    // Keep fresh frames flowing: 650 ms while acting/Live, and a lightweight
                    // 1.5 s heartbeat while idle (once disclosure is accepted) so external
                    // MCP/REST tools (Cursor, Antigravity, Hermes, Grok) always see a fresh frame.
                    let frame_interval = if c.task_active || c.client.live_on {
                        Some(Duration::from_millis(650))
                    } else if c.params.can_capture {
                        Some(Duration::from_millis(1500))
                    } else {
                        None
                    };
                    if let Some(interval) = frame_interval
                        && c.last_frame.elapsed() >= interval
                    {
                        let _ = c.client.capture_once();
                        c.last_frame = Instant::now();
                    }
                }
                Err(e) => {
                    if c.task_active {
                        let _ = ev_tx.send(SessionEvent::TaskFinished {
                            landed: false,
                            state: "failed".into(),
                            note: Some(e.clone()),
                            interrupted: false,
                        });
                    }
                    let _ = ev_tx.send(SessionEvent::Connection {
                        status: "unreachable".into(),
                        detail: Some(e),
                        provider: None,
                        stt: None,
                    });
                    conn = None;
                    next_reconnect = Instant::now() + Duration::from_secs(2);
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describe_command_line_formats_actions_cleanly() {
        let (t, pt, click) = describe_command_line("click 640 360");
        assert_eq!(t, "Click (640, 360)");
        assert_eq!(pt, Some((640.0, 360.0)));
        assert!(click);

        let (t2, pt2, click2) = describe_command_line("type \"hello world\"");
        assert_eq!(t2, "Type \"hello world\"");
        assert_eq!(pt2, None);
        assert!(!click2);

        let (t3, _, _) = describe_command_line("open \"Firefox\"");
        assert_eq!(t3, "Open Firefox");
    }
}
