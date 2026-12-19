//! Main desktop event loop driving the authentic Freefall GTK3 UI,
//! persistent WebSocket session (`session_worker`), global `Ctrl+Space`
//! push-to-talk, Live audio streaming, Answer Card actions, Task History,
//! Local Memory, and Overlay synchronization.

#![cfg(target_os = "linux")]

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use freefall_client_core::protocol::Mode;
use freefall_linux::audio::AudioCapture;
use freefall_linux::monitor::PttEvent;

use crate::confirm_ui::{ConfirmBridge, ConfirmOutcome, ConfirmPillState};
use crate::draw::DrawBridge;
use crate::gtk_host::{GtkEvent, GtkHost, UiSnapshot};
use crate::history::{LocalMemory, TaskHistory, TaskRecord};
use crate::session_worker::{SessionCommand, SessionEvent, SessionHandle, SessionParams};
use crate::settings::{self, OnboardingStep};
use crate::state::{AppStatus, provider_display_name};
use crate::tools::{self, SpeechJobResult};
use crate::tray::{TrayAction, TrayState};
use crate::{InteractiveContext, LocalSpeaker, is_local_vision_provider, start_global_ptt_monitor};

fn build_spoken_report(task: Option<&TaskRecord>, landed: bool, interrupted: bool, note: Option<&str>) -> String {
    if interrupted {
        return "Paused because you moved the mouse or pressed a key.".into();
    }
    if let Some(n) = note.map(str::trim).filter(|s| !s.is_empty()) {
        return if landed {
            format!("Done. {n}")
        } else {
            n.to_string()
        };
    }
    if let Some(t) = task {
        if let Some(last_note) = t.notes.last().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            return last_note.to_string();
        }
        let done_steps: Vec<&str> = t
            .steps
            .iter()
            .filter(|s| s.status == "done" && !s.text.starts_with("Heard "))
            .map(|s| s.text.as_str())
            .collect();
        if landed {
            return match done_steps.len() {
                0 => format!("Done with {}.", t.title),
                1 => format!("Done. {}.", done_steps[0]),
                n => format!("Done. Completed {} steps, finishing with {}.", n, done_steps[n - 1]),
            };
        }
        return format!("Stopped {}.", t.title);
    }
    if landed { "Done.".into() } else { "Stopped.".into() }
}

fn build_sending_text(provider: &str, private_app: Option<&str>, capture_display: u32, multi_display: bool) -> String {
    let target = provider_display_name(Some(provider));
    match private_app {
        Some(app) => format!("Private ({app}) → {target}"),
        None if multi_display && capture_display == 0 => format!("All displays → {target}"),
        None if multi_display => format!("Display {capture_display} → {target}"),
        None => format!("Screen → {target}"),
    }
}

fn is_local_stt(spec: &str) -> bool {
    let lower = spec.trim().to_ascii_lowercase();
    lower == "whisper-local"
        || lower.starts_with("whisper:")
        || lower.starts_with("parakeet:")
        || lower.starts_with("canary:")
}

/// Normalized RMS energy in `[0.0, 1.0]` for 16-bit mono PCM samples.
fn chunk_rms(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() / 32768.0
}

#[derive(Debug, PartialEq)]
struct VadStep {
    rms: f64,
    speaking: bool,
    utterance: Option<Vec<i16>>,
}

/// Lightweight voice-activity detector for hands-free local Live mode.
///
/// Operates on 24 kHz mono PCM16 chunks (~100 ms / 2400 samples each):
/// keeps a short pre-roll so opening syllables are not clipped, waits for
/// ~1.1 s of silence after at least ~400 ms of voiced speech, discards
/// brief clicks/knocks, and caps utterances at 20 s.
#[derive(Debug, Default)]
struct LocalVad {
    pre_roll: VecDeque<Vec<i16>>,
    buf: Vec<i16>,
    speaking: bool,
    voiced_chunks: usize,
    quiet_chunks: usize,
    trailing_quiet_samples: usize,
}

impl LocalVad {
    const PRE_ROLL_CHUNKS: usize = 4; // ~400 ms
    const SPEECH_START_RMS: f64 = 0.020;
    const SPEECH_CONT_RMS: f64 = 0.014;
    const SILENCE_END_CHUNKS: usize = 11; // ~1.1 s
    const KEEP_TRAILING_SAMPLES: usize = 24_000 * 3 / 10; // ~300 ms
    const MIN_VOICED_CHUNKS: usize = 4; // ~400 ms
    const MAX_UTTERANCE_SAMPLES: usize = 24_000 * 20; // 20 s

    fn is_speaking(&self) -> bool {
        self.speaking
    }

    fn reset(&mut self) {
        self.pre_roll.clear();
        self.buf.clear();
        self.speaking = false;
        self.voiced_chunks = 0;
        self.quiet_chunks = 0;
        self.trailing_quiet_samples = 0;
    }

    fn push(&mut self, chunk: &[i16]) -> VadStep {
        let rms = chunk_rms(chunk);
        if chunk.is_empty() {
            return VadStep {
                rms,
                speaking: self.speaking,
                utterance: None,
            };
        }

        if !self.speaking {
            if rms >= Self::SPEECH_START_RMS {
                self.speaking = true;
                self.buf.clear();
                for pre in self.pre_roll.drain(..) {
                    self.buf.extend_from_slice(&pre);
                }
                self.buf.extend_from_slice(chunk);
                self.voiced_chunks = 1;
                self.quiet_chunks = 0;
                self.trailing_quiet_samples = 0;
            } else {
                self.pre_roll.push_back(chunk.to_vec());
                while self.pre_roll.len() > Self::PRE_ROLL_CHUNKS {
                    self.pre_roll.pop_front();
                }
            }
            return VadStep {
                rms,
                speaking: self.speaking,
                utterance: None,
            };
        }

        self.buf.extend_from_slice(chunk);
        if rms >= Self::SPEECH_CONT_RMS {
            self.voiced_chunks += 1;
            self.quiet_chunks = 0;
            self.trailing_quiet_samples = 0;
        } else {
            self.quiet_chunks += 1;
            self.trailing_quiet_samples += chunk.len();
        }

        if self.buf.len() >= Self::MAX_UTTERANCE_SAMPLES || self.quiet_chunks >= Self::SILENCE_END_CHUNKS {
            let voiced = self.voiced_chunks;
            let excess_quiet = self.trailing_quiet_samples.saturating_sub(Self::KEEP_TRAILING_SAMPLES);
            let mut samples = std::mem::take(&mut self.buf);
            if excess_quiet > 0 && samples.len() > excess_quiet {
                let keep_len = samples.len() - excess_quiet;
                samples.truncate(keep_len);
            }
            self.speaking = false;
            self.voiced_chunks = 0;
            self.quiet_chunks = 0;
            self.trailing_quiet_samples = 0;
            self.pre_roll.clear();
            let utterance = (voiced >= Self::MIN_VOICED_CHUNKS && samples.len() >= 2400).then_some(samples);
            return VadStep {
                rms,
                speaking: false,
                utterance,
            };
        }

        VadStep {
            rms,
            speaking: true,
            utterance: None,
        }
    }
}

fn local_live_idle_detail(stt: &str) -> String {
    format!("Hands-free ({stt}) — just talk")
}

fn make_session_params(
    brain_url: &str,
    owner_token: &Option<String>,
    ctrl: &crate::state::AppController,
    fake: bool,
    cli_yes: bool,
    settings: &settings::AppSettings,
    memory: &LocalMemory,
) -> SessionParams {
    let memory_text = if settings.memory_enabled {
        let formatted = memory.format_for_brain();
        (!formatted.is_empty()).then_some(formatted)
    } else {
        None
    };
    SessionParams {
        brain_url: brain_url.to_string(),
        owner_token: owner_token.clone(),
        mode: ctrl.mode,
        drive_consent: ctrl.drive_consent,
        confirm_risky: settings.confirm_risky,
        assistive_pointer: settings.pointer_tolerance.eq_ignore_ascii_case("assistive"),
        private_app: ctrl.private_app.clone(),
        capture_display: settings.capture_display,
        fake,
        can_capture: fake || settings.can_capture_real_screen(cli_yes),
        speak: settings.speak_replies,
        drawing_on: settings.drawing_on,
        memory_text,
    }
}

pub(crate) fn run_gtk_loop(ctx: InteractiveContext, mut gtk: GtkHost) -> Result<(), String> {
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

    let history_path = TaskHistory::default_path();
    let mut history = history_path.as_deref().map(TaskHistory::load).unwrap_or_default();
    let memory_path = LocalMemory::default_path();
    let mut memory = memory_path.as_deref().map(LocalMemory::load).unwrap_or_default();

    let (confirm_bridge, confirm_rx) = ConfirmBridge::new();
    let draw_bridge = DrawBridge::new();
    let mut confirm_pill = ConfirmPillState::default();
    let mut ptt_monitor = start_global_ptt_monitor(&settings.ptt_shortcut);
    let mut mic: Option<AudioCapture> = None;
    let mut recorded_pcm: Vec<i16> = Vec::new();
    let mut live_mic: Option<AudioCapture> = None;
    let mut speaker = LocalSpeaker::new();

    let mut conn_status = "connecting".to_string();
    let mut conn_detail: Option<String> = Some("Connecting to brain...".into());
    let mut live_on = false;
    let mut local_live = false;
    let mut live_fallback_pending = false;
    let mut live_voice_active = false;
    let mut live_detail: Option<String> = None;
    let mut vad = LocalVad::default();
    let mut vad_cooldown_until = Instant::now();
    let mut was_speaking = false;
    let mut answer: Option<String> = None;
    let mut answer_is_problem = false;
    let mut answer_note: Option<String> = None;
    let mut current_task: Option<TaskRecord> = None;
    let mut mcp_act_seq: u64 = 0;
    let mut task_was_voice = false;
    let mut task_spoke_reply = false;
    let mut pending_local_source: Option<&'static str> = None;
    let mut feedback: Option<String> = None;
    let mut feedback_is_error = false;
    let mut speech_status: Vec<(String, String)> = tools::fetch_speech_model_status();
    let mut speech_job: Option<std::sync::mpsc::Receiver<SpeechJobResult>> = None;
    let mut running_apps: Vec<String> = tools::list_running_apps();
    let display_choices: Vec<(u32, String)> = freefall_linux::list_displays();
    let mut app_notes_json: Option<String> = tools::run_app_notes("list", "", "");
    let mut audit_json: Option<String> = tools::read_audit_json();

    // Start persistent WebSocket session immediately!
    let initial_params = make_session_params(&brain_url, &owner_token, &ctrl, args.fake, args.yes, &settings, &memory);
    let session = SessionHandle::spawn(initial_params, confirm_bridge.clone(), draw_bridge.clone());

    let send_ui = |gtk: &mut GtkHost,
                   view: &str,
                   conn_status: &str,
                   conn_detail: Option<&str>,
                   ctrl: &crate::state::AppController,
                   settings: &settings::AppSettings,
                   listening: bool,
                   live_on: bool,
                   live_detail: Option<&str>,
                   tray_registered: bool,
                   answer: Option<&str>,
                   answer_is_problem: bool,
                   answer_note: Option<&str>,
                   current_task: Option<&TaskRecord>,
                   recent_tasks: &[TaskRecord],
                   memory: &LocalMemory,
                   feedback: Option<&str>,
                   feedback_is_error: bool,
                   speech_status: &[(String, String)],
                   running_apps: &[String],
                   display_choices: &[(u32, String)],
                   app_notes_json: Option<&str>,
                   audit_json: Option<&str>| {
        let multi_display = display_choices.iter().any(|(id, _)| *id == 0);
        let sending_text = build_sending_text(
            &settings.provider,
            ctrl.private_app.as_deref(),
            settings.capture_display,
            multi_display,
        );
        gtk.send_state(&UiSnapshot {
            view,
            conn_status,
            conn_detail,
            sending_text: &sending_text,
            ctrl,
            settings,
            listening,
            live_on,
            live_detail,
            tray_registered,
            answer,
            answer_is_problem,
            answer_note,
            current_task,
            recent_tasks,
            memory,
            feedback,
            feedback_is_error,
            speech_status,
            running_apps,
            display_choices,
            app_notes_json,
            audit_json,
        });
    };

    send_ui(
        &mut gtk,
        view,
        &conn_status,
        conn_detail.as_deref(),
        &ctrl,
        &settings,
        false,
        live_on,
        live_detail.as_deref(),
        tray.is_registered(),
        answer.as_deref(),
        answer_is_problem,
        answer_note.as_deref(),
        current_task.as_ref(),
        &history.tasks,
        &memory,
        feedback.as_deref(),
        feedback_is_error,
        &speech_status,
        &running_apps,
        &display_choices,
        app_notes_json.as_deref(),
        audit_json.as_deref(),
    );

    loop {
        let now = Instant::now();
        let mut dirty = false;

        // 1. Global Ctrl+Space push-to-talk from any app.
        let _ = ptt_monitor.drain();
        for pev in ptt_monitor.drain_ptt() {
            dirty = true;
            match pev {
                PttEvent::Pressed => {
                    speaker.stop();
                    if mic.is_none() && current_task.is_none() {
                        if settings.stt == "off" {
                            answer = Some("Voice is off — pick a speech model (Whisper Small) in Settings.".into());
                            answer_is_problem = true;
                            answer_note = None;
                        } else {
                            match AudioCapture::start() {
                                Ok(cap) => {
                                    recorded_pcm.clear();
                                    mic = Some(cap);
                                    ctrl.status = AppStatus::Listening;
                                    feedback = Some(format!(
                                        "Listening… release {} to send, or Esc to cancel.",
                                        settings.ptt_shortcut
                                    ));
                                    feedback_is_error = false;
                                }
                                Err(e) => {
                                    answer = Some(format!("Microphone error: {e}"));
                                    answer_is_problem = true;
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
                        feedback = None;
                        if samples.len() < 2400 {
                            ctrl.status = AppStatus::Idle;
                            feedback = Some("Hold Ctrl+Space a bit longer while speaking.".into());
                            feedback_is_error = false;
                        } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                            ctrl.status = AppStatus::Idle;
                            view = "onboarding";
                        } else {
                            ctrl.status = AppStatus::Thinking;
                            task_was_voice = true;
                            task_spoke_reply = false;
                            pending_local_source = Some("Voice");
                            current_task = Some(TaskRecord::with_source(
                                "voice",
                                "Transcribing voice…",
                                ctrl.mode.as_str(),
                                "Voice",
                            ));
                            session.send(SessionCommand::VoiceUtterance { samples });
                        }
                    }
                }
            }
        }

        // Drain PTT mic buffer and emit real-time RMS level for Buddy pulse rings.
        if let Some(cap) = &mic {
            let mut last_rms: Option<f64> = None;
            for chunk in cap.drain() {
                if !chunk.is_empty() {
                    let sum_sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
                    let rms = (sum_sq / (chunk.len() as f64)).sqrt() / 32768.0;
                    last_rms = Some((rms * 5.0).clamp(0.0, 1.0));
                }
                recorded_pcm.extend_from_slice(&chunk);
            }
            if let Some(level) = last_rms {
                gtk.send_overlay_event(&serde_json::json!({
                    "type": "overlay_mic",
                    "level": level,
                }));
            }
        }

        // Track local TTS playback so Hands-Free Live never transcribes Freefall's own voice.
        let speaking_now = speaker.is_speaking();
        if speaking_now {
            was_speaking = true;
            vad_cooldown_until = now + Duration::from_millis(600);
        } else if was_speaking {
            was_speaking = false;
            vad_cooldown_until = now + Duration::from_millis(600);
        }

        // Stream continuous Live mic audio when Live mode is on.
        if let Some(cap) = &live_mic {
            if local_live {
                let busy = speaking_now
                    || now < vad_cooldown_until
                    || current_task.is_some()
                    || confirm_pill.is_active()
                    || mic.is_some();
                if busy {
                    let _ = cap.drain();
                    if live_voice_active || vad.is_speaking() {
                        vad.reset();
                        live_voice_active = false;
                        live_detail = Some(local_live_idle_detail(&settings.stt));
                        if matches!(ctrl.status, AppStatus::Listening) && mic.is_none() {
                            ctrl.status = AppStatus::Idle;
                        }
                        dirty = true;
                    }
                } else {
                    let mut last_rms: Option<f64> = None;
                    let mut completed: Option<Vec<i16>> = None;
                    for chunk in cap.drain() {
                        if chunk.is_empty() {
                            continue;
                        }
                        let step = vad.push(&chunk);
                        if step.speaking {
                            last_rms = Some((step.rms * 5.0).clamp(0.0, 1.0));
                        }
                        if let Some(utt) = step.utterance {
                            completed = Some(utt);
                            break;
                        }
                    }
                    let now_speaking = vad.is_speaking();
                    if now_speaking != live_voice_active {
                        live_voice_active = now_speaking;
                        live_detail = Some(if now_speaking {
                            "Hearing you…".to_string()
                        } else {
                            local_live_idle_detail(&settings.stt)
                        });
                        dirty = true;
                    }
                    if let Some(level) = last_rms {
                        gtk.send_overlay_event(&serde_json::json!({
                            "type": "overlay_mic",
                            "level": level,
                        }));
                    }
                    if let Some(samples) = completed {
                        live_voice_active = false;
                        live_detail = Some(local_live_idle_detail(&settings.stt));
                        if !args.fake && !settings.can_capture_real_screen(args.yes) {
                            ctrl.status = AppStatus::Idle;
                            view = "onboarding";
                        } else {
                            ctrl.status = AppStatus::Thinking;
                            task_was_voice = true;
                            task_spoke_reply = false;
                            pending_local_source = Some("Voice");
                            feedback = None;
                            feedback_is_error = false;
                            current_task = Some(TaskRecord::with_source(
                                "voice",
                                "Transcribing voice…",
                                ctrl.mode.as_str(),
                                "Voice",
                            ));
                            session.send(SessionCommand::VoiceUtterance { samples });
                        }
                        dirty = true;
                    } else if live_voice_active && current_task.is_none() && mic.is_none() {
                        if !matches!(ctrl.status, AppStatus::Listening) {
                            ctrl.status = AppStatus::Listening;
                            dirty = true;
                        }
                    } else if !live_voice_active && matches!(ctrl.status, AppStatus::Listening) && mic.is_none() {
                        ctrl.status = AppStatus::Idle;
                        dirty = true;
                    }
                }
            } else {
                for chunk in cap.drain() {
                    if !chunk.is_empty() {
                        session.send(SessionCommand::LiveAudioChunk { samples: chunk });
                    }
                }
            }
        }

        // 2. Confirmations from brain (rendered natively on top of all windows).
        while let Ok(mut pending) = confirm_rx.try_recv() {
            let cap = settings.countdown_s.max(15);
            ConfirmPillState::apply_countdown_cap(&mut pending, cap);
            ctrl.status = AppStatus::Paused(pending.summary.clone());
            if settings.speak_replies || (settings.speak_on_voice && task_was_voice) {
                speaker.speak_with_voice(
                    &format!("Confirmation needed: {}", pending.summary),
                    &settings.voice_name,
                    settings.voice_rate,
                );
            }
            gtk.send_confirm(&pending);
            confirm_pill.show(pending);
            dirty = true;
        }
        if let Some(ConfirmOutcome::TimedOut) = confirm_pill.tick(now) {
            if let Some(t) = current_task.as_mut() {
                t.push_step("confirm_timeout", "Confirmation timed out (denied)");
            }
            dirty = true;
        }

        // 3. System tray events.
        while let Ok(action) = tray_rx.try_recv() {
            match action {
                TrayAction::TogglePopover => gtk.send_toggle_visible(),
                TrayAction::OpenMenu => gtk.send_open_window("menu"),
                TrayAction::StopTask => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        cap.stop();
                        recorded_pcm.clear();
                    }
                    if let Some(mut cap) = live_mic.take() {
                        cap.stop();
                    }
                    live_on = false;
                    local_live = false;
                    live_fallback_pending = false;
                    live_voice_active = false;
                    live_detail = None;
                    vad.reset();
                    confirm_pill.deny();
                    session.send(SessionCommand::Stop);
                    ctrl.mark_stopped();
                    current_task = None;
                    feedback = None;
                    dirty = true;
                }
            }
        }

        // 3b. Poll background speech-model install/remove job.
        if let Some(rx) = &speech_job
            && let Ok(res) = rx.try_recv()
        {
            if !res.statuses.is_empty() {
                speech_status = res.statuses;
            }
            feedback = Some(res.message);
            feedback_is_error = !res.ok;
            speech_job = None;
            dirty = true;
        }

        // 4. Persistent Session events (live timeline, answers, errors, Live state).
        for sev in session.poll_events() {
            dirty = true;
            match sev {
                SessionEvent::Connection { status, detail, .. } => {
                    let changed = conn_status != status;
                    conn_status = status;
                    conn_detail = detail;
                    if changed {
                        let _ = tools::write_readiness(
                            &settings,
                            tray.is_registered(),
                            conn_status == "connected",
                        );
                    }
                }
                SessionEvent::Label(lbl) => {
                    let trimmed = lbl.trim();
                    match trimmed {
                        "Thinking" => ctrl.status = AppStatus::Thinking,
                        "Working" => ctrl.status = AppStatus::Working("Working".into()),
                        "Paused" => {
                            if let Some(mut task) = current_task.take_if(|t| t.id.starts_with("mcp_act_")) {
                                task.finish(false, "stopped", Some("Interrupted by user input.".into()));
                                history.record(task);
                                if let Some(p) = &history_path {
                                    let _ = history.save(p);
                                }
                            }
                            ctrl.status = AppStatus::Paused("Paused — user input detected".into());
                            feedback = Some("Paused — you moved your mouse or pressed a key. Ready for next request.".into());
                            feedback_is_error = false;
                        }
                        "Listening" => {
                            if let Some(mut task) = current_task.take_if(|t| t.id.starts_with("mcp_act_")) {
                                let all_ok = task.steps.iter().all(|s| s.status != "failed");
                                task.finish(all_ok, if all_ok { "done" } else { "failed" }, None);
                                history.record(task);
                                if let Some(p) = &history_path {
                                    let _ = history.save(p);
                                }
                            }
                            if current_task.is_none() && mic.is_none() {
                                ctrl.status = AppStatus::Idle;
                            }
                        }
                        _ => {}
                    }
                }
                SessionEvent::ModeSynced { mode, target_app } => {
                    ctrl.mode = mode;
                    if target_app != ctrl.private_app {
                        ctrl.private_app = target_app;
                        let params = make_session_params(
                            &brain_url,
                            &owner_token,
                            &ctrl,
                            args.fake,
                            args.yes,
                            &settings,
                            &memory,
                        );
                        session.send(SessionCommand::Reconnect(params));
                    }
                    audit_json = tools::read_audit_json();
                }
                SessionEvent::TaskStarted { id, title, mode } => {
                    ctrl.status = AppStatus::Thinking;
                    task_spoke_reply = false;
                    if let Some(cur) = current_task.as_mut()
                        && cur.id == "voice"
                    {
                        cur.id = id;
                        cur.title = title.clone();
                        cur.source = "Voice".into();
                        task_was_voice = true;
                        pending_local_source = None;
                        tools::append_audit_event("Voice", "voice_task", mode.as_str(), &title, true);
                    } else {
                        let source = if let Some(local) = pending_local_source.take() {
                            task_was_voice = local == "Voice";
                            local.to_string()
                        } else {
                            task_was_voice = false;
                            tools::recent_external_client(15.0).unwrap_or_else(|| "External".into())
                        };
                        current_task = Some(TaskRecord::with_source(id, title.clone(), mode.as_str(), source));
                    }
                    audit_json = tools::read_audit_json();
                    answer = None;
                    answer_is_problem = false;
                    answer_note = None;
                    if settings.memory_enabled {
                        memory.add_task(&title);
                        if let Some(p) = &memory_path {
                            let _ = memory.save(p);
                        }
                    }
                }
                SessionEvent::StepPlanned {
                    id,
                    text,
                    x,
                    y,
                    is_click,
                } => {
                    ctrl.mark_working(&text);
                    if current_task.is_none() {
                        mcp_act_seq += 1;
                        let source = tools::recent_external_client(15.0).unwrap_or_else(|| "External".into());
                        current_task = Some(TaskRecord::with_source(
                            format!("mcp_act_{mcp_act_seq}"),
                            format!("{source}: {text}"),
                            ctrl.mode.as_str(),
                            source,
                        ));
                        task_was_voice = false;
                        task_spoke_reply = false;
                        feedback = None;
                        feedback_is_error = false;
                    }
                    if let Some(t) = current_task.as_mut() {
                        t.push_step(id, text);
                    }
                    if let (Some(sx), Some(sy)) = (x, y) {
                        gtk.send_overlay_event(&serde_json::json!({
                            "type": "overlay_target",
                            "x": sx,
                            "y": sy,
                            "click": is_click,
                        }));
                    }
                }
                SessionEvent::StepFinished {
                    id,
                    ok,
                    duration_ms,
                    detail,
                } => {
                    if let Some(t) = current_task.as_mut() {
                        t.finish_step(&id, ok, duration_ms, detail.as_deref());
                    }
                    if let Some(t) = &current_task
                        && t.id.starts_with("mcp_act_")
                        && t.steps.iter().all(|s| s.status != "active")
                    {
                        let mut done_task = current_task.take().unwrap();
                        let interrupted = detail
                            .as_deref()
                            .is_some_and(|d| d.contains("interrupted"));
                        let note = if interrupted {
                            Some("Paused — you moved your mouse or pressed a key.".into())
                        } else {
                            detail
                        };
                        done_task.finish(ok, if ok { "done" } else if interrupted { "stopped" } else { "failed" }, note.clone());
                        history.record(done_task);
                        if let Some(p) = &history_path {
                            let _ = history.save(p);
                        }
                        audit_json = tools::read_audit_json();
                        if ok {
                            ctrl.status = AppStatus::Idle;
                        } else if interrupted {
                            ctrl.status = AppStatus::Paused("Paused — user input detected".into());
                            feedback = note;
                            feedback_is_error = false;
                        }
                    }
                }
                SessionEvent::Said { text } => {
                    let external_say = current_task.is_none();
                    if settings.speak_replies
                        || (settings.speak_on_voice && task_was_voice)
                        || external_say
                    {
                        speaker.speak_with_voice(&text, &settings.voice_name, settings.voice_rate);
                        task_spoke_reply = true;
                    }
                    answer = Some(text.clone());
                    answer_is_problem = false;
                    answer_note = None;
                    if let Some(t) = current_task.as_mut() {
                        t.notes.push(text);
                    }
                    audit_json = tools::read_audit_json();
                }
                SessionEvent::TaskFinished {
                    landed,
                    state,
                    note,
                    interrupted,
                } => {
                    let finished_task = current_task.take();
                    let should_speak = (settings.speak_replies || (settings.speak_on_voice && task_was_voice))
                        && !task_spoke_reply;
                    if should_speak {
                        let spoken = build_spoken_report(finished_task.as_ref(), landed, interrupted, note.as_deref());
                        speaker.speak_with_voice(&spoken, &settings.voice_name, settings.voice_rate);
                    }
                    task_was_voice = false;
                    task_spoke_reply = false;
                    if let Some(mut task) = finished_task {
                        task.finish(landed, &state, note.clone());
                        history.record(task);
                        if let Some(p) = &history_path {
                            let _ = history.save(p);
                        }
                    }
                    audit_json = tools::read_audit_json();
                    if landed {
                        ctrl.mark_done(note.unwrap_or_else(|| "Done".into()));
                        feedback = None;
                    } else if interrupted {
                        ctrl.status = AppStatus::Idle;
                        feedback = note.or_else(|| Some("Paused — you moved your mouse or pressed a key.".into()));
                        feedback_is_error = false;
                    } else {
                        ctrl.mark_stopped();
                        if let Some(n) = note
                            && n != "Stopped by user."
                        {
                            feedback = Some(n);
                            feedback_is_error = false;
                        } else {
                            feedback = None;
                        }
                    }
                }
                SessionEvent::ResumeScheduled {
                    attempt,
                    max_attempts,
                    wait_secs,
                } => {
                    let msg = format!(
                        "Paused — let go of mouse/keyboard, resuming in {wait_secs}s ({attempt}/{max_attempts})…"
                    );
                    ctrl.status = AppStatus::Paused(msg.clone());
                    feedback = Some(msg);
                    feedback_is_error = false;
                    if let Some(t) = current_task.as_mut() {
                        t.push_step(
                            format!("resume_wait_{attempt}"),
                            format!("Paused — resuming in {wait_secs}s ({attempt}/{max_attempts})"),
                        );
                    }
                    if settings.speak_replies || (settings.speak_on_voice && task_was_voice) {
                        speaker.speak_with_voice(
                            &format!("Paused. Hands off, resuming in {wait_secs} seconds."),
                            &settings.voice_name,
                            settings.voice_rate,
                        );
                    }
                }
                SessionEvent::Resuming { attempt, max_attempts } => {
                    let msg = format!("Resuming ({attempt}/{max_attempts})…");
                    ctrl.status = AppStatus::Thinking;
                    feedback = Some(msg);
                    feedback_is_error = false;
                    if let Some(t) = current_task.as_mut() {
                        t.finish_step(&format!("resume_wait_{attempt}"), true, 3000, None);
                    }
                }
                SessionEvent::LiveState { on, detail, error } => {
                    if local_live && !on {
                        // Ignore late cloud-Live stop updates while local Hands-Free Live is running.
                    } else if !on && live_fallback_pending {
                        live_fallback_pending = false;
                        // Cloud Live unavailable (e.g. missing Gemini/OpenAI Live key or local-voice guard):
                        // fall back seamlessly to Hands-Free Local Live with the configured STT model.
                        match AudioCapture::start() {
                            Ok(cap) => {
                                live_mic = Some(cap);
                                local_live = true;
                                live_on = true;
                                live_voice_active = false;
                                vad.reset();
                                live_detail = Some(local_live_idle_detail(&settings.stt));
                                answer = None;
                                answer_is_problem = false;
                                feedback = Some("Live mode is on (hands-free voice) — just talk anytime.".into());
                                feedback_is_error = false;
                                if settings.speak_replies || settings.speak_on_voice {
                                    speaker.speak_with_voice(
                                        "Live mode is on. Just talk whenever you are ready.",
                                        &settings.voice_name,
                                        settings.voice_rate,
                                    );
                                    was_speaking = true;
                                    vad_cooldown_until = Instant::now() + Duration::from_millis(600);
                                }
                            }
                            Err(e) => {
                                live_on = false;
                                local_live = false;
                                live_detail = None;
                                answer = Some(format!("Microphone error for Live mode: {e}"));
                                answer_is_problem = true;
                            }
                        }
                    } else {
                        live_fallback_pending = false;
                        local_live = false;
                        live_on = on;
                        live_detail = detail;
                        if on && live_mic.is_none() {
                            match AudioCapture::start() {
                                Ok(cap) => live_mic = Some(cap),
                                Err(e) => {
                                    live_on = false;
                                    session.send(SessionCommand::StopLive);
                                    answer = Some(format!("Microphone error for Live mode: {e}"));
                                    answer_is_problem = true;
                                }
                            }
                        } else if !on && let Some(mut cap) = live_mic.take() {
                            cap.stop();
                        }
                        if let Some(err) = error {
                            answer = Some(err);
                            answer_is_problem = true;
                        }
                    }
                }
                SessionEvent::LiveTranscript { role, text } => {
                    if role == "assistant" {
                        answer = Some(text);
                        answer_is_problem = false;
                    }
                }
                SessionEvent::DrawUpdated => {
                    gtk.send_overlay_event(&draw_bridge.snapshot_json(now));
                }
                SessionEvent::Error { message } => {
                    if let Some(mut task) = current_task.take() {
                        task.finish(false, "failed", Some(message.clone()));
                        history.record(task);
                        if let Some(p) = &history_path {
                            let _ = history.save(p);
                        }
                    }
                    ctrl.status = AppStatus::Idle;
                    answer = Some(message);
                    answer_is_problem = true;
                    answer_note = None;
                }
            }
        }

        // 5. GTK UI events.
        for ev in gtk.poll_events() {
            dirty = true;
            match ev {
                GtkEvent::Ready | GtkEvent::Hidden => {}
                GtkEvent::Quit => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        cap.stop();
                    }
                    if let Some(mut cap) = live_mic.take() {
                        cap.stop();
                    }
                    confirm_pill.deny();
                    session.send(SessionCommand::Shutdown);
                    if let Some(sup) = supervisor.as_mut() {
                        sup.stop();
                    }
                    gtk.stop();
                    return Ok(());
                }
                GtkEvent::RetryConnect => {
                    let params = make_session_params(&brain_url, &owner_token, &ctrl, args.fake, args.yes, &settings, &memory);
                    session.send(SessionCommand::Reconnect(params));
                }
                GtkEvent::DismissAnswer => {
                    answer = None;
                    answer_is_problem = false;
                    answer_note = None;
                }
                GtkEvent::InsertAnswer => {
                    if let Some(text) = &answer
                        && !answer_is_problem
                    {
                        session.send(SessionCommand::InsertAnswer { text: text.clone() });
                        answer_note = Some("Inserting…".into());
                    }
                }
                GtkEvent::ToggleLive { on } => {
                    if on {
                        if live_on {
                            // Already active.
                        } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                            live_on = false;
                            local_live = false;
                            view = "onboarding";
                        } else if settings.stt.trim().eq_ignore_ascii_case("off") {
                            live_on = false;
                            local_live = false;
                            live_detail = None;
                            answer = Some(
                                "Voice is off — pick a speech model (e.g. Whisper Small) in Settings > Voice to use Live mode."
                                    .into(),
                            );
                            answer_is_problem = true;
                        } else if is_local_stt(&settings.stt) {
                            if let Some(mut cap) = mic.take() {
                                cap.stop();
                                recorded_pcm.clear();
                            }
                            match AudioCapture::start() {
                                Ok(cap) => {
                                    live_mic = Some(cap);
                                    local_live = true;
                                    live_fallback_pending = false;
                                    live_on = true;
                                    live_voice_active = false;
                                    vad.reset();
                                    live_detail = Some(local_live_idle_detail(&settings.stt));
                                    answer = None;
                                    answer_is_problem = false;
                                    feedback = Some("Live mode is on — just talk anytime, Freefall listens hands-free.".into());
                                    feedback_is_error = false;
                                    if settings.speak_replies || settings.speak_on_voice {
                                        speaker.speak_with_voice(
                                            "Live mode is on. Just talk whenever you are ready.",
                                            &settings.voice_name,
                                            settings.voice_rate,
                                        );
                                        was_speaking = true;
                                        vad_cooldown_until = Instant::now() + Duration::from_millis(600);
                                    }
                                }
                                Err(e) => {
                                    live_on = false;
                                    local_live = false;
                                    live_detail = None;
                                    answer = Some(format!("Microphone error for Live mode: {e}"));
                                    answer_is_problem = true;
                                }
                            }
                        } else {
                            // Cloud STT: try cloud Live first, and fall back to hands-free local Live if unavailable.
                            live_on = true;
                            local_live = false;
                            live_fallback_pending = true;
                            live_detail = Some("Connecting Live…".into());
                            session.send(SessionCommand::StartLive {
                                speak: settings.speak_replies || settings.speak_on_voice,
                            });
                        }
                    } else {
                        let was_local = local_live;
                        live_fallback_pending = false;
                        local_live = false;
                        live_voice_active = false;
                        vad.reset();
                        if let Some(mut cap) = live_mic.take() {
                            cap.stop();
                        }
                        live_on = false;
                        live_detail = None;
                        if matches!(ctrl.status, AppStatus::Listening) && mic.is_none() {
                            ctrl.status = AppStatus::Idle;
                        }
                        if was_local {
                            feedback = Some("Live mode off.".into());
                            feedback_is_error = false;
                        } else {
                            session.send(SessionCommand::StopLive);
                        }
                    }
                }
                GtkEvent::ToggleMic => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        for chunk in cap.drain() {
                            recorded_pcm.extend_from_slice(&chunk);
                        }
                        cap.stop();
                        let samples = std::mem::take(&mut recorded_pcm);
                        feedback = None;
                        if samples.len() < 2400 {
                            ctrl.status = AppStatus::Idle;
                            feedback = Some("Recording too short — click the mic, speak, then click again.".into());
                            feedback_is_error = false;
                        } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                            ctrl.status = AppStatus::Idle;
                            view = "onboarding";
                        } else {
                            ctrl.status = AppStatus::Thinking;
                            task_was_voice = true;
                            task_spoke_reply = false;
                            pending_local_source = Some("Voice");
                            current_task = Some(TaskRecord::with_source(
                                "voice",
                                "Transcribing voice…",
                                ctrl.mode.as_str(),
                                "Voice",
                            ));
                            session.send(SessionCommand::VoiceUtterance { samples });
                        }
                    } else if current_task.is_some() {
                        feedback = Some("Stop the current task before talking.".into());
                        feedback_is_error = false;
                    } else if settings.stt == "off" {
                        answer = Some("Voice is off — pick a speech model (Whisper Small) in Settings.".into());
                        answer_is_problem = true;
                    } else {
                        match AudioCapture::start() {
                            Ok(cap) => {
                                recorded_pcm.clear();
                                mic = Some(cap);
                                ctrl.status = AppStatus::Listening;
                                feedback = Some("Listening… click the orange mic button again to send.".into());
                                feedback_is_error = false;
                            }
                            Err(e) => {
                                answer = Some(format!("Microphone error: {e}"));
                                answer_is_problem = true;
                            }
                        }
                    }
                }
                GtkEvent::TestSpeak { voice, rate } => {
                    let chosen_voice = voice
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&settings.voice_name);
                    let chosen_rate = rate.unwrap_or(settings.voice_rate).min(100);
                    speaker.speak_with_voice(
                        "Hello! Freefall neural voice output is ready on Linux.",
                        chosen_voice,
                        chosen_rate,
                    );
                    feedback = Some(format!("Playing test reply with {chosen_voice} (Esc stops)."));
                    feedback_is_error = false;
                }
                GtkEvent::SetVoice { voice, rate } => {
                    let trimmed = voice.trim();
                    if !trimmed.is_empty() {
                        settings.voice_name = trimmed.to_string();
                    }
                    if let Some(r) = rate {
                        settings.voice_rate = r.min(100);
                    }
                    if let Some(path) = &settings_path {
                        let _ = settings.save(path);
                    }
                    feedback = Some(format!("Reply voice changed to {}.", settings.voice_name));
                    feedback_is_error = false;
                }
                GtkEvent::SetDisplay { display } => {
                    settings.capture_display = display;
                    if let Some(path) = &settings_path {
                        let _ = settings.save(path);
                    }
                    let label = display_choices
                        .iter()
                        .find(|(id, _)| *id == display)
                        .map(|(_, l)| l.as_str())
                        .unwrap_or("selected display");
                    feedback = Some(format!("Capture screen set to {label}."));
                    feedback_is_error = false;
                    let params = make_session_params(
                        &brain_url,
                        &owner_token,
                        &ctrl,
                        args.fake,
                        args.yes,
                        &settings,
                        &memory,
                    );
                    session.send(SessionCommand::Reconnect(params));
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
                    if let Some(mut cap) = live_mic.take() {
                        cap.stop();
                    }
                    live_on = false;
                    local_live = false;
                    live_fallback_pending = false;
                    live_voice_active = false;
                    live_detail = None;
                    vad.reset();
                    confirm_pill.deny();
                    if current_task.is_some() {
                        session.send(SessionCommand::Stop);
                        current_task = None;
                    }
                    ctrl.status = AppStatus::Idle;
                    feedback = if was_listening {
                        Some("Cancelled voice recording.".into())
                    } else {
                        None
                    };
                    feedback_is_error = false;
                }
                GtkEvent::Escape { double } => {
                    speaker.stop();
                    if let Some(mut cap) = mic.take() {
                        cap.stop();
                        recorded_pcm.clear();
                        ctrl.status = AppStatus::Idle;
                        feedback = None;
                    }
                    if confirm_pill.deny().is_some() {
                        ctrl.push_step("Confirmation cancelled (Esc)");
                    }
                    session.send(SessionCommand::ClearDrawings);
                    if double {
                        if let Some(mut cap) = live_mic.take() {
                            cap.stop();
                        }
                        live_on = false;
                        local_live = false;
                        live_fallback_pending = false;
                        live_voice_active = false;
                        live_detail = None;
                        vad.reset();
                        if current_task.is_some() {
                            session.send(SessionCommand::Stop);
                            current_task = None;
                        }
                        ctrl.status = AppStatus::Idle;
                        feedback = Some("Stopped (Esc twice).".into());
                        feedback_is_error = false;
                    }
                }
                GtkEvent::SetMode { mode } => {
                    if let Some(parsed) = Mode::parse(&mode) {
                        match ctrl.set_mode(parsed) {
                            Ok(()) => {
                                feedback = None;
                                let params =
                                    make_session_params(&brain_url, &owner_token, &ctrl, args.fake, args.yes, &settings, &memory);
                                session.send(SessionCommand::Reconnect(params));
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
                    if settings.private_app != next {
                        settings.private_app = next.clone();
                        ctrl.private_app = next;
                        let params =
                            make_session_params(&brain_url, &owner_token, &ctrl, args.fake, args.yes, &settings, &memory);
                        session.send(SessionCommand::Reconnect(params));
                    }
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
                        if let Ok(()) = sup.restart(spec) {
                            brain_url = sup.brain_url().to_string();
                            owner_token = sup.owner_token().map(str::to_string);
                        }
                    }
                    let params = make_session_params(&brain_url, &owner_token, &ctrl, args.fake, args.yes, &settings, &memory);
                    session.send(SessionCommand::Reconnect(params));
                    view = "ask";
                }
                GtkEvent::SaveSettings {
                    provider,
                    stt,
                    private_app,
                    allow_drive,
                    speak_replies,
                    speak_on_voice,
                    show_buddy,
                    follow_cursor,
                    drawing_on,
                    memory_enabled,
                    confirm_risky,
                    countdown_s,
                    voice_language,
                    voice_name,
                    voice_rate,
                    pointer_tolerance,
                    ptt_shortcut,
                    openai_compatible_base_url,
                    api_key_vendor,
                    api_key,
                } => {
                    let prev_shortcut = settings.ptt_shortcut.clone();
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
                        if local_live {
                            if settings.stt.eq_ignore_ascii_case("off") {
                                if let Some(mut cap) = live_mic.take() {
                                    cap.stop();
                                }
                                live_on = false;
                                local_live = false;
                                live_voice_active = false;
                                live_detail = None;
                                vad.reset();
                            } else {
                                live_detail = Some(local_live_idle_detail(&settings.stt));
                            }
                        }
                    }
                    let priv_trim = private_app.trim().to_string();
                    settings.private_app = (!priv_trim.is_empty()).then_some(priv_trim);
                    settings.allow_drive = allow_drive;
                    settings.speak_replies = speak_replies;
                    if let Some(v) = speak_on_voice {
                        settings.speak_on_voice = v;
                    }
                    if let Some(v) = show_buddy {
                        settings.show_buddy = v;
                    }
                    if let Some(v) = follow_cursor {
                        settings.follow_cursor = v;
                    }
                    if let Some(v) = drawing_on {
                        settings.drawing_on = v;
                    }
                    if let Some(v) = memory_enabled {
                        settings.memory_enabled = v;
                    }
                    if let Some(v) = confirm_risky {
                        settings.confirm_risky = v;
                    }
                    if let Some(v) = countdown_s {
                        settings.countdown_s = v.clamp(5, 60);
                    }
                    if let Some(v) = voice_language
                        && !v.trim().is_empty()
                    {
                        settings.voice_language = v.trim().to_string();
                    }
                    if let Some(v) = voice_name
                        && !v.trim().is_empty()
                    {
                        settings.voice_name = v.trim().to_string();
                    }
                    if let Some(v) = voice_rate {
                        settings.voice_rate = v.min(100);
                    }
                    if let Some(tol) = pointer_tolerance {
                        let t = tol.trim().to_ascii_lowercase();
                        if t == "standard" || t == "assistive" {
                            settings.pointer_tolerance = t;
                        }
                    }
                    if let Some(sc) = ptt_shortcut
                        && !sc.trim().is_empty()
                    {
                        settings.ptt_shortcut = sc.trim().to_string();
                    }
                    if settings.ptt_shortcut != prev_shortcut {
                        ptt_monitor = start_global_ptt_monitor(&settings.ptt_shortcut);
                    }
                    if let Some(url) = openai_compatible_base_url {
                        let u = url.trim().to_string();
                        settings.openai_compatible_base_url = (!u.is_empty()).then_some(u);
                    }
                    ctrl.drive_consent = allow_drive;
                    ctrl.private_app = settings.private_app.clone();
                    ctrl.provider_label = provider_display_name(Some(&settings.provider));

                    let key_vendor = api_key_vendor
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(settings.provider.as_str());
                    let key_pair = if api_key.trim().is_empty() {
                        None
                    } else {
                        Some((key_vendor, api_key.as_str()))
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
                                feedback = Some("Saved settings.".into());
                                feedback_is_error = false;
                            }
                            let params =
                                make_session_params(&brain_url, &owner_token, &ctrl, args.fake, args.yes, &settings, &memory);
                            session.send(SessionCommand::Reconnect(params));
                        }
                        Err(e) => {
                            feedback = Some(e);
                            feedback_is_error = true;
                        }
                    }
                }
                GtkEvent::ClearMemory => {
                    memory.clear();
                    if let Some(p) = &memory_path {
                        let _ = memory.save(p);
                    }
                    session.send(SessionCommand::SetMemory { text: String::new() });
                    feedback = Some("Memory cleared.".into());
                    feedback_is_error = false;
                }
                GtkEvent::AddPreference { text } => {
                    memory.add_preference(&text);
                    if let Some(p) = &memory_path {
                        let _ = memory.save(p);
                    }
                    if settings.memory_enabled {
                        session.send(SessionCommand::SetMemory {
                            text: memory.format_for_brain(),
                        });
                    }
                }
                GtkEvent::SpeechModelAction { action, model } => {
                    if action == "refresh" {
                        speech_status = tools::fetch_speech_model_status();
                        running_apps = tools::list_running_apps();
                    } else if speech_job.is_none() {
                        feedback = Some(format!("Running speech-model {action} {model}…"));
                        feedback_is_error = false;
                        speech_job = Some(tools::spawn_speech_model_job(action, model));
                    }
                }
                GtkEvent::AppNoteAction { action, app, note } => {
                    app_notes_json = tools::run_app_notes(&action, &app, &note);
                    running_apps = tools::list_running_apps();
                }
                GtkEvent::ConfirmReply { approved, .. } => {
                    if let Some(outcome) = confirm_pill.resolve_explicit(approved, now) {
                        match outcome {
                            ConfirmOutcome::Approved => {
                                // Give the user 2.5s to lift their hand off the mouse after clicking Allow.
                                session.send(SessionCommand::ArmGrace { duration_ms: 2500 });
                                ctrl.mark_working("Confirmed action");
                            }
                            ConfirmOutcome::Denied => ctrl.push_step("Confirmation cancelled"),
                            ConfirmOutcome::TimedOut => ctrl.push_step("Confirmation timed out"),
                        }
                    }
                }
                GtkEvent::Submit { prompt, replay } => {
                    if current_task.is_some() {
                        feedback = Some("A task is already running. Click Stop first.".into());
                        feedback_is_error = false;
                    } else if !args.fake && !settings.can_capture_real_screen(args.yes) {
                        view = "onboarding";
                    } else if ctrl.mode == Mode::Background && ctrl.private_app.is_none() {
                        feedback = Some("Enter a Target app name for Background mode.".into());
                        feedback_is_error = false;
                    } else {
                        feedback = None;
                        feedback_is_error = false;
                        ctrl.status = AppStatus::Thinking;
                        task_was_voice = false;
                        task_spoke_reply = false;
                        pending_local_source = Some("Desktop");
                        tools::append_audit_event("Desktop", "ask", ctrl.mode.as_str(), &prompt, true);
                        audit_json = tools::read_audit_json();
                        session.send(SessionCommand::Ask { text: prompt, replay });
                    }
                }
            }
        }

        if dirty || confirm_pill.is_active() {
            tray.update(TrayState::from_app(&ctrl.status, &ctrl.indicator()));
            let buddy_state = if mic.is_some() || live_voice_active {
                "listening"
            } else {
                match &ctrl.status {
                    AppStatus::Idle => "idle",
                    AppStatus::Listening => "listening",
                    AppStatus::Thinking => "thinking",
                    AppStatus::Working(_) => "working",
                    AppStatus::Paused(_) => "paused",
                    AppStatus::Done(_) => "done",
                    AppStatus::Error(_) => "error",
                }
            };
            let pill_text = if mic.is_some() {
                Some("Listening…".to_string())
            } else if live_voice_active {
                Some("Listening (Live)…".to_string())
            } else if let Some(t) = &current_task {
                Some(t.title.clone())
            } else if let Some(a) = &answer
                && !answer_is_problem
            {
                Some(a.chars().take(72).collect())
            } else {
                None
            };
            gtk.send_overlay_event(&serde_json::json!({
                "type": "overlay_state",
                "show_buddy": settings.show_buddy,
                "follow_cursor": settings.follow_cursor,
                "state": buddy_state,
                "pill": pill_text,
            }));
            send_ui(
                &mut gtk,
                view,
                &conn_status,
                conn_detail.as_deref(),
                &ctrl,
                &settings,
                mic.is_some(),
                live_on,
                live_detail.as_deref(),
                tray.is_registered(),
                answer.as_deref(),
                answer_is_problem,
                answer_note.as_deref(),
                current_task.as_ref(),
                &history.tasks,
                &memory,
                feedback.as_deref(),
                feedback_is_error,
                &speech_status,
                &running_apps,
                &display_choices,
                app_notes_json.as_deref(),
                audit_json.as_deref(),
            );
        }

        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone_chunk(amplitude: i16, len: usize) -> Vec<i16> {
        // Alternating square-ish wave with exact RMS == |amplitude| / 32768.
        (0..len).map(|i| if i % 2 == 0 { amplitude } else { -amplitude }).collect()
    }

    #[test]
    fn is_local_stt_matches_on_device_models() {
        assert!(is_local_stt("whisper:small"));
        assert!(is_local_stt("whisper:turbo"));
        assert!(is_local_stt("parakeet:v3"));
        assert!(is_local_stt("canary:180m-flash"));
        assert!(is_local_stt("whisper-local"));
        assert!(!is_local_stt("openai:gpt-4o-mini-transcribe"));
        assert!(!is_local_stt("off"));
    }

    #[test]
    fn vad_captures_pre_roll_and_emits_after_silence() {
        let mut vad = LocalVad::default();
        let quiet = vec![0i16; 2400];
        let loud = tone_chunk(3000, 2400); // RMS ~0.091

        // Push 5 quiet chunks -> pre-roll retains last 4 chunks (9600 samples).
        for _ in 0..5 {
            let step = vad.push(&quiet);
            assert!(!step.speaking);
            assert!(step.utterance.is_none());
        }

        // Push 5 voiced chunks (~500 ms).
        for _ in 0..5 {
            let step = vad.push(&loud);
            assert!(step.speaking);
            assert!(step.utterance.is_none());
        }

        // Push 10 quiet chunks -> still waiting for silence threshold (11).
        for _ in 0..10 {
            let step = vad.push(&quiet);
            assert!(step.speaking);
            assert!(step.utterance.is_none());
        }

        // 11th quiet chunk emits utterance (4 pre-roll + 5 voiced + 3 kept trailing = 12 chunks).
        let final_step = vad.push(&quiet);
        assert!(!final_step.speaking);
        let utt = final_step.utterance.expect("utterance should be emitted");
        assert_eq!(utt.len(), 12 * 2400);
    }

    #[test]
    fn vad_discards_short_clicks() {
        let mut vad = LocalVad::default();
        let quiet = vec![0i16; 2400];
        let click = tone_chunk(4000, 2400);

        // Only 2 voiced chunks (< MIN_VOICED_CHUNKS = 4).
        assert!(vad.push(&click).speaking);
        assert!(vad.push(&click).speaking);
        for _ in 0..10 {
            assert!(vad.push(&quiet).utterance.is_none());
        }
        let end = vad.push(&quiet);
        assert!(!end.speaking);
        assert!(end.utterance.is_none(), "short click should be discarded");
    }

    #[test]
    fn vad_caps_continuous_speech_at_max_length() {
        let mut vad = LocalVad::default();
        let loud = tone_chunk(3000, 2400);
        let mut emitted = None;
        for _ in 0..205 {
            if let Some(utt) = vad.push(&loud).utterance {
                emitted = Some(utt);
                break;
            }
        }
        let utt = emitted.expect("continuous speech should cap at 20s");
        assert_eq!(utt.len(), LocalVad::MAX_UTTERANCE_SAMPLES);
    }
}
