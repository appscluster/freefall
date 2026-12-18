//! Native GTK3 UI subprocess host for `freefall-linux-app`.
//!
//! Spawns `/usr/bin/python3` running the embedded `gtk_ui.py` frontend and
//! exchanges newline-delimited JSON messages over stdin/stdout pipes. Keeps
//! all security boundaries, D-Bus tray, Secret Service, brain supervision, and
//! Freefall capture/action execution inside the Rust binary while giving Linux
//! users a crisp, real native GTK3 window (blinking caret, selection, paste,
//! hover/focus states, pointer cursors, and native scrolling).

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use serde::{Deserialize, Serialize};

use crate::confirm_ui::PendingConfirm;
use crate::settings::{AppSettings, MODEL_PRESETS, STT_PRESETS};
use crate::state::AppController;

const GTK_SCRIPT: &str = include_str!("gtk_ui.py");

/// User interaction events emitted by the native GTK3 window.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GtkEvent {
    Ready,
    Submit {
        prompt: String,
    },
    ToggleMic,
    TestSpeak,
    Stop,
    SetMode {
        mode: String,
    },
    SetPrivate {
        app: String,
    },
    SaveSettings {
        provider: String,
        #[serde(default)]
        stt: String,
        private_app: String,
        allow_drive: bool,
        #[serde(default)]
        speak_replies: bool,
        api_key: String,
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

#[derive(Serialize)]
struct StatePayload<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    view: &'a str,
    status_label: &'a str,
    badge: String,
    active: bool,
    listening: bool,
    mode: &'a str,
    provider: &'a str,
    stt: &'a str,
    speak_replies: bool,
    ptt_shortcut: &'a str,
    private_app: Option<&'a str>,
    drive_consent: bool,
    tray_registered: bool,
    feedback: Option<&'a str>,
    feedback_is_error: bool,
    steps: &'a [String],
    presets: Vec<(String, String)>,
    stt_presets: Vec<(String, String)>,
}

/// Build the model preset list, ensuring the user's currently selected model
/// (e.g. `--provider ollama:gemma4:12b`) is always listed first if not already
/// in `MODEL_PRESETS`.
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
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("GTK3 probe failed: {e}"))?;
        if !check.success() {
            return Err("python3-gi / gir1.2-gtk-3.0 not available".into());
        }

        let mut child = Command::new(python)
            .args(["-u", "-c", GTK_SCRIPT])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("failed to launch GTK3 UI: {e}"))?;

        let stdin = child.stdin.take().ok_or("GTK3 UI missing stdin")?;
        let stdout = child.stdout.take().ok_or("GTK3 UI missing stdout")?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("freefall-gtk-ipc".into())
            .spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if let Ok(ev) = serde_json::from_str::<GtkEvent>(&line)
                        && tx.send(ev).is_err()
                    {
                        break;
                    }
                }
                let _ = tx.send(GtkEvent::Quit);
            })
            .map_err(|e| format!("failed to spawn GTK3 reader thread: {e}"))?;

        Ok(Self { child, stdin, rx })
    }

    pub fn poll_events(&self) -> Vec<GtkEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            out.push(ev);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn send_state(
        &mut self,
        view: &str,
        ctrl: &AppController,
        settings: &AppSettings,
        listening: bool,
        tray_registered: bool,
        feedback: Option<&str>,
        feedback_is_error: bool,
    ) {
        let payload = StatePayload {
            kind: "state",
            view,
            status_label: ctrl.status.label(),
            badge: ctrl.indicator().badge_text(),
            active: ctrl.status.is_active(),
            listening,
            mode: ctrl.mode.as_str(),
            provider: &settings.provider,
            stt: &settings.stt,
            speak_replies: settings.speak_replies,
            ptt_shortcut: &settings.ptt_shortcut,
            private_app: ctrl.private_app.as_deref(),
            drive_consent: ctrl.drive_consent,
            tray_registered,
            feedback,
            feedback_is_error,
            steps: &ctrl.steps,
            presets: build_presets(&settings.provider),
            stt_presets: STT_PRESETS
                .iter()
                .map(|(l, s)| ((*l).to_string(), (*s).to_string()))
                .collect(),
        };
        if let Ok(line) = serde_json::to_string(&payload) {
            let _ = writeln!(self.stdin, "{line}");
            let _ = self.stdin.flush();
        }
    }

    pub fn send_confirm(&mut self, pending: &PendingConfirm) {
        let payload = serde_json::json!({
            "type": "confirm",
            "confirm_id": pending.confirm_id,
            "summary": pending.summary,
            "timeout_s": pending.timeout.as_secs_f64(),
        });
        let _ = writeln!(self.stdin, "{payload}");
        let _ = self.stdin.flush();
    }

    pub fn send_toggle_visible(&mut self) {
        let _ = writeln!(self.stdin, "{{\"type\":\"toggle_visible\"}}");
        let _ = self.stdin.flush();
    }

    pub fn stop(&mut self) {
        let _ = writeln!(self.stdin, "{{\"type\":\"quit\"}}");
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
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
        assert!(presets.iter().any(|(_, s)| s == "fake:demo"));
    }

    #[test]
    fn gtk_events_deserialize_cleanly() {
        let ev: GtkEvent = serde_json::from_str(r#"{"type":"submit","prompt":"scroll down"}"#).unwrap();
        assert_eq!(
            ev,
            GtkEvent::Submit {
                prompt: "scroll down".into()
            }
        );
        let save: GtkEvent = serde_json::from_str(
            r#"{"type":"save_settings","provider":"ollama:gemma4:12b","private_app":"Firefox","allow_drive":true,"api_key":""}"#,
        )
        .unwrap();
        assert!(matches!(save, GtkEvent::SaveSettings { allow_drive: true, .. }));
    }
}
