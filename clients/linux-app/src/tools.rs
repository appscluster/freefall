//! Helper runners for Linux desktop Settings panels:
//! - On-device speech model status / install / remove (`freefall speech-model`)
//! - Per-app notes (`freefall notes --json`)
//! - Running desktop applications list for Private mode & Per-App Notes pickers
//! - Redacted diagnostic report for Settings > About.

#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use crate::brain::resolve_python;
use crate::settings::AppSettings;

fn brain_python() -> std::path::PathBuf {
    let env_py = std::env::var("FREEFALL_PYTHON").ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let cwd = std::env::current_dir().ok();
    resolve_python(None, env_py.as_deref(), exe_dir.as_deref(), cwd.as_deref())
}

/// Query `freefall speech-model status` and return `(model_id, status)` pairs.
pub fn fetch_speech_model_status() -> Vec<(String, String)> {
    let python = brain_python();
    let Ok(out) = Command::new(&python)
        .args(["-m", "freefall.cli", "speech-model", "status"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    parse_speech_status(&String::from_utf8_lossy(&out.stdout))
}

/// Parse lines like `"whisper:small ready"` or `"parakeet:v3 missing"`.
pub fn parse_speech_status(stdout: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for line in stdout.lines() {
        let mut parts = line.split_whitespace();
        if let (Some(id), Some(state)) = (parts.next(), parts.next())
            && id.contains(':')
        {
            rows.push((id.to_string(), state.to_string()));
        }
    }
    rows
}

/// Result delivered when a background `speech-model install/remove` completes.
#[derive(Debug, Clone)]
pub struct SpeechJobResult {
    pub model: String,
    pub action: String,
    pub ok: bool,
    pub message: String,
    pub statuses: Vec<(String, String)>,
}

/// Spawn `freefall speech-model <action> <model>` on a background thread.
pub fn spawn_speech_model_job(action: String, model: String) -> Receiver<SpeechJobResult> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("freefall-speech-model".into())
        .spawn(move || {
            let python = brain_python();
            let res = Command::new(&python)
                .args(["-m", "freefall.cli", "speech-model", &action, &model])
                .stdin(Stdio::null())
                .output();
            let (ok, message) = match res {
                Ok(o) if o.status.success() => (true, format!("{model}: {action} completed.")),
                Ok(o) => {
                    let text = format!(
                        "{} {}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    let last = text
                        .lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("speech-model command failed")
                        .trim()
                        .to_string();
                    (false, last)
                }
                Err(e) => (false, format!("failed to run speech-model: {e}")),
            };
            let statuses = fetch_speech_model_status();
            let _ = tx.send(SpeechJobResult {
                model,
                action,
                ok,
                message,
                statuses,
            });
        })
        .ok();
    rx
}

/// Query `freefall notes --json` (list, add, or remove) and return raw JSON string.
pub fn run_app_notes(action: &str, app: &str, note: &str) -> Option<String> {
    let python = brain_python();
    let mut cmd = Command::new(&python);
    cmd.args(["-m", "freefall.cli", "notes", "--json"]);
    match action {
        "add" if !app.trim().is_empty() && !note.trim().is_empty() => {
            cmd.args(["add", app.trim(), note.trim()]);
        }
        "remove" if !app.trim().is_empty() => {
            cmd.args(["remove", app.trim()]);
        }
        _ => {
            cmd.arg("list");
        }
    }
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let body = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!body.is_empty()).then_some(body)
}

/// Enumerate currently visible desktop application names for Private mode / Notes pickers.
pub fn list_running_apps() -> Vec<String> {
    let mut names = BTreeSet::new();
    // Try reading X11 windows via xprop/wmctrl or freefall_linux::x11 if available.
    if let Ok(out) = Command::new("wmctrl")
        .args(["-lx"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if let Some(wm_class) = cols.get(2) {
                let app = wm_class.split('.').next_back().unwrap_or(wm_class).trim();
                if !app.is_empty() && !app.eq_ignore_ascii_case("freefall") && app != "-c" {
                    names.insert(app.to_string());
                }
            }
        }
    }
    if names.is_empty()
        && let Ok(out) = Command::new("xwininfo")
            .args(["-root", "-tree"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        && out.status.success()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some(start) = line.find(": (\"") {
                let rest = &line[start + 4..];
                if let Some(end) = rest.find('"') {
                    let cls = rest[..end].trim();
                    if !cls.is_empty()
                        && cls != "-c"
                        && !cls.eq_ignore_ascii_case("freefall")
                        && !cls.starts_with("ibus")
                        && !cls.starts_with("xdg-desktop")
                    {
                        names.insert(cls.to_string());
                    }
                }
            }
        }
    }
    names.into_iter().take(40).collect()
}

/// Build a redacted diagnostic report for Settings > About (never includes API keys).
pub fn diagnostic_report(settings: &AppSettings, conn_status: &str, brain_url: &str) -> String {
    let display = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "unknown".into());
    format!(
        "Freefall Linux {}\nSession: {} ({})\nBrain: {} ({})\nProvider: {}\nDecider: {}\nSTT: {}\nDrive allowed: {}\nSpeak replies: {}\nBuddy: {} | Drawings: {}\n",
        env!("CARGO_PKG_VERSION"),
        display,
        desktop,
        brain_url,
        conn_status,
        settings.provider,
        settings.decider,
        settings.stt,
        settings.allow_drive,
        settings.speak_replies,
        settings.show_buddy,
        settings.drawing_on,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_speech_model_status_lines() {
        let parsed = parse_speech_status("parakeet:v3 missing\nwhisper:small ready\n");
        assert_eq!(
            parsed,
            vec![
                ("parakeet:v3".to_string(), "missing".to_string()),
                ("whisper:small".to_string(), "ready".to_string()),
            ]
        );
    }
}
