//! Native GTK3 UI subprocess host for `freefall-linux-app`.
//!
//! Spawns `/usr/bin/python3` running the embedded `gtk_ui.py` frontend and
//! exchanges newline-delimited JSON messages over stdin/stdout pipes. Keeps
//! all security boundaries, D-Bus tray, Secret Service, brain supervision, and
//! Freefall capture/action execution inside the Rust binary while rendering
//! the authentic Freefall desktop UI (Canopy orange `#FF6233`, Drop mark,
//! 360px popover, transparent Cairo Drop Buddy & Guide overlay, 7-pane
//! Settings, and split-pane History).

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::confirm_ui::PendingConfirm;
use crate::history::{LocalMemory, TaskRecord};
use crate::settings::{AppSettings, MODEL_PRESETS, STT_PRESETS, VOICE_PRESETS};
use crate::state::AppController;

const GTK_SCRIPT: &str = include_str!("gtk_ui.py");

/// User interaction events emitted by the native GTK3 windows.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GtkEvent {
    Ready,
    Submit {
        prompt: String,
        #[serde(default)]
        replay: bool,
    },
    ToggleMic,
    ToggleLive {
        on: bool,
    },
    TestSpeak {
        #[serde(default)]
        voice: Option<String>,
        #[serde(default)]
        rate: Option<u8>,
    },
    SetVoice {
        voice: String,
        #[serde(default)]
        rate: Option<u8>,
    },
    SetDisplay {
        display: u32,
    },
    Stop,
    RetryConnect,
    SetMode {
        mode: String,
    },
    SetPrivate {
        app: String,
    },
    DismissAnswer,
    InsertAnswer,
    SaveSettings {
        provider: String,
        #[serde(default)]
        stt: String,
        private_app: String,
        allow_drive: bool,
        #[serde(default)]
        speak_replies: bool,
        #[serde(default)]
        speak_on_voice: Option<bool>,
        #[serde(default)]
        show_buddy: Option<bool>,
        #[serde(default)]
        follow_cursor: Option<bool>,
        #[serde(default)]
        drawing_on: Option<bool>,
        #[serde(default)]
        memory_enabled: Option<bool>,
        #[serde(default)]
        confirm_risky: Option<bool>,
        #[serde(default)]
        countdown_s: Option<u8>,
        #[serde(default)]
        voice_language: Option<String>,
        #[serde(default)]
        voice_name: Option<String>,
        #[serde(default)]
        voice_rate: Option<u8>,
        #[serde(default)]
        pointer_tolerance: Option<String>,
        #[serde(default)]
        ptt_shortcut: Option<String>,
        #[serde(default)]
        openai_compatible_base_url: Option<String>,
        #[serde(default)]
        api_key_vendor: Option<String>,
        api_key: String,
    },
    ClearMemory,
    AddPreference {
        text: String,
    },
    SpeechModelAction {
        action: String,
        model: String,
    },
    AppNoteAction {
        action: String,
        app: String,
        #[serde(default)]
        note: String,
    },
    AcceptOnboarding {
        provider: String,
    },
    ConfirmReply {
        confirm_id: String,
        approved: bool,
    },
    Escape {
        double: bool,
    },
    Hidden,
    Quit,
}

/// Snapshot passed to `GtkHost::send_state`.
pub struct UiSnapshot<'a> {
    pub view: &'a str,
    pub conn_status: &'a str,
    pub conn_detail: Option<&'a str>,
    pub sending_text: &'a str,
    pub ctrl: &'a AppController,
    pub settings: &'a AppSettings,
    pub listening: bool,
    pub live_on: bool,
    pub live_detail: Option<&'a str>,
    pub tray_registered: bool,
    pub answer: Option<&'a str>,
    pub answer_is_problem: bool,
    pub answer_note: Option<&'a str>,
    pub current_task: Option<&'a TaskRecord>,
    pub recent_tasks: &'a [TaskRecord],
    pub memory: &'a LocalMemory,
    pub feedback: Option<&'a str>,
    pub feedback_is_error: bool,
    pub speech_status: &'a [(String, String)],
    pub running_apps: &'a [String],
    pub display_choices: &'a [(u32, String)],
    pub app_notes_json: Option<&'a str>,
    pub audit_json: Option<&'a str>,
}

#[derive(Serialize)]
struct StatePayload<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    view: &'a str,
    conn_status: &'a str,
    conn_detail: Option<&'a str>,
    sending_text: &'a str,
    status_label: &'a str,
    badge: String,
    active: bool,
    listening: bool,
    live_on: bool,
    live_detail: Option<&'a str>,
    mode: &'a str,
    provider: &'a str,
    stt: &'a str,
    speak_replies: bool,
    speak_on_voice: bool,
    ptt_shortcut: &'a str,
    private_app: Option<&'a str>,
    drive_consent: bool,
    show_buddy: bool,
    follow_cursor: bool,
    drawing_on: bool,
    memory_enabled: bool,
    confirm_risky: bool,
    countdown_s: u8,
    voice_language: &'a str,
    voice_name: &'a str,
    voice_rate: u8,
    pointer_tolerance: &'a str,
    capture_display: u32,
    display_choices: &'a [(u32, String)],
    openai_compatible_base_url: Option<&'a str>,
    tray_registered: bool,
    answer: Option<&'a str>,
    answer_is_problem: bool,
    answer_note: Option<&'a str>,
    current_task: Option<&'a TaskRecord>,
    recent_tasks: &'a [TaskRecord],
    memory_preferences: &'a [String],
    memory_tasks: &'a [String],
    feedback: Option<&'a str>,
    feedback_is_error: bool,
    presets: Vec<(String, String)>,
    stt_presets: Vec<(String, String)>,
    voice_presets: Vec<(String, String)>,
    speech_status: &'a [(String, String)],
    running_apps: &'a [String],
    app_notes_json: Option<&'a str>,
    audit_json: Option<&'a str>,
}

/// Build the model preset list, ensuring the user's currently selected model
/// (e.g. `--provider openai-compatible:gh/claude-haiku-5.5`) is always listed first.
pub fn build_presets(current_provider: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let trimmed = current_provider.trim();
    if !trimmed.is_empty() && !MODEL_PRESETS.iter().any(|(_, spec)| *spec == trimmed) {
        out.push(("Current model".to_string(), trimmed.to_string()));
    }
    for (label, spec) in MODEL_PRESETS {
        out.push((label.to_string(), spec.to_string()));
    }
    out
}

/// Running GTK3 desktop window host.
pub struct GtkHost {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<GtkEvent>,
    script_path: Option<std::path::PathBuf>,
}

impl GtkHost {
    /// Launch the native GTK3 UI if `/usr/bin/python3` has PyGObject (`Gtk 3.0`).
    pub fn try_spawn() -> Result<Self, String> {
        let python = if std::path::Path::new("/usr/bin/python3").is_file() {
            "/usr/bin/python3"
        } else {
            "python3"
        };
        let check = Command::new(python)
            .args([
                "-c",
                "import gi; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("failed to probe {python} for GTK3: {e}"))?;
        if !check.success() {
            return Err("PyGObject GTK3 (python3-gi + gir1.2-gtk-3.0) is not available".into());
        }

        // Write embedded UI script to a private 0600 runtime file so Linux's
        // 128 KiB per-argument MAX_ARG_STRLEN limit is never exceeded.
        let base_dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let script_path = base_dir.join(format!("freefall-gtk-ui-{}.py", std::process::id()));
        std::fs::write(&script_path, GTK_SCRIPT.as_bytes())
            .map_err(|e| format!("failed to stage GTK3 UI script {}: {e}", script_path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o600));
        }

        let mut child = Command::new(python)
            .arg("-u")
            .arg(&script_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| {
                let _ = std::fs::remove_file(&script_path);
                format!("failed to spawn GTK3 UI: {e}")
            })?;

        let stdin = child.stdin.take().ok_or("missing GTK3 child stdin")?;
        let stdout = child.stdout.take().ok_or("missing GTK3 child stdout")?;
        let (tx, rx) = mpsc::channel();

        std::thread::Builder::new()
            .name("freefall-gtk-ipc".into())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    let Ok(text) = line else { break };
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(ev) = serde_json::from_str::<GtkEvent>(trimmed)
                        && tx.send(ev).is_err()
                    {
                        break;
                    }
                }
                let _ = tx.send(GtkEvent::Quit);
            })
            .map_err(|e| format!("failed to spawn GTK3 IPC reader: {e}"))?;

        Ok(Self {
            child,
            stdin,
            rx,
            script_path: Some(script_path),
        })
    }

    pub fn poll_events(&self) -> Vec<GtkEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }

    pub fn send_state(&mut self, snap: &UiSnapshot<'_>) {
        let payload = StatePayload {
            kind: "state",
            view: snap.view,
            conn_status: snap.conn_status,
            conn_detail: snap.conn_detail,
            sending_text: snap.sending_text,
            status_label: snap.ctrl.status.label(),
            badge: snap.ctrl.indicator().badge_text(),
            active: snap.ctrl.status.is_active(),
            listening: snap.listening,
            live_on: snap.live_on,
            live_detail: snap.live_detail,
            mode: snap.ctrl.mode.as_str(),
            provider: &snap.settings.provider,
            stt: &snap.settings.stt,
            speak_replies: snap.settings.speak_replies,
            speak_on_voice: snap.settings.speak_on_voice,
            ptt_shortcut: &snap.settings.ptt_shortcut,
            private_app: snap.ctrl.private_app.as_deref(),
            drive_consent: snap.ctrl.drive_consent,
            show_buddy: snap.settings.show_buddy,
            follow_cursor: snap.settings.follow_cursor,
            drawing_on: snap.settings.drawing_on,
            memory_enabled: snap.settings.memory_enabled,
            confirm_risky: snap.settings.confirm_risky,
            countdown_s: snap.settings.countdown_s,
            voice_language: &snap.settings.voice_language,
            voice_name: &snap.settings.voice_name,
            voice_rate: snap.settings.voice_rate,
            pointer_tolerance: &snap.settings.pointer_tolerance,
            capture_display: snap.settings.capture_display,
            display_choices: snap.display_choices,
            openai_compatible_base_url: snap.settings.openai_compatible_base_url.as_deref(),
            tray_registered: snap.tray_registered,
            answer: snap.answer,
            answer_is_problem: snap.answer_is_problem,
            answer_note: snap.answer_note,
            current_task: snap.current_task,
            recent_tasks: snap.recent_tasks,
            memory_preferences: &snap.memory.preferences,
            memory_tasks: &snap.memory.tasks,
            feedback: snap.feedback,
            feedback_is_error: snap.feedback_is_error,
            presets: build_presets(&snap.settings.provider),
            stt_presets: STT_PRESETS
                .iter()
                .map(|(l, s)| ((*l).to_string(), (*s).to_string()))
                .collect(),
            voice_presets: VOICE_PRESETS
                .iter()
                .map(|(l, s)| ((*l).to_string(), (*s).to_string()))
                .collect(),
            speech_status: snap.speech_status,
            running_apps: snap.running_apps,
            app_notes_json: snap.app_notes_json,
            audit_json: snap.audit_json,
        };
        if let Ok(line) = serde_json::to_string(&payload) {
            let _ = writeln!(self.stdin, "{line}");
            let _ = self.stdin.flush();
        }
    }

    pub fn send_confirm(&mut self, pending: &PendingConfirm) {
        let msg = json!({
            "type": "confirm",
            "confirm_id": pending.confirm_id,
            "summary": pending.summary,
            "timeout_s": pending.timeout.as_secs_f64(),
        });
        let _ = writeln!(self.stdin, "{msg}");
        let _ = self.stdin.flush();
    }

    pub fn send_overlay_event(&mut self, payload: &serde_json::Value) {
        let _ = writeln!(self.stdin, "{payload}");
        let _ = self.stdin.flush();
    }

    pub fn send_open_window(&mut self, which: &str) {
        let msg = json!({ "type": "open_window", "window": which });
        let _ = writeln!(self.stdin, "{msg}");
        let _ = self.stdin.flush();
    }

    pub fn send_toggle_visible(&mut self) {
        let _ = writeln!(self.stdin, r#"{{"type":"toggle_visible"}}"#);
        let _ = self.stdin.flush();
    }

    pub fn stop(&mut self) {
        let _ = writeln!(self.stdin, r#"{{"type":"quit"}}"#);
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(p) = self.script_path.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

impl Drop for GtkHost {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_presets_keeps_custom_ollama_model_at_top() {
        let presets = build_presets("ollama:gemma4:12b");
        assert_eq!(presets[0].1, "ollama:gemma4:12b");
        assert!(presets.len() == MODEL_PRESETS.len() + 1);

        let standard = build_presets("fake:demo");
        assert_eq!(standard.len(), MODEL_PRESETS.len());
    }

    #[test]
    fn gtk_events_deserialize_cleanly() {
        let ev: GtkEvent = serde_json::from_str(r#"{"type":"submit","prompt":"open firefox"}"#).unwrap();
        assert_eq!(
            ev,
            GtkEvent::Submit {
                prompt: "open firefox".into(),
                replay: false
            }
        );

        let live: GtkEvent = serde_json::from_str(r#"{"type":"toggle_live","on":true}"#).unwrap();
        assert_eq!(live, GtkEvent::ToggleLive { on: true });

        let save: GtkEvent = serde_json::from_str(
            r#"{"type":"save_settings","provider":"openai-compatible:gh/claude-haiku-5.5","stt":"whisper:small","private_app":"","allow_drive":true,"speak_replies":true,"api_key":""}"#,
        )
        .unwrap();
        assert!(matches!(save, GtkEvent::SaveSettings { allow_drive: true, .. }));
    }
}
