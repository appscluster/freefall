//! Helper runners for Linux desktop Settings panels:
//! - On-device speech model status / install / remove (`freefall speech-model`)
//! - Per-app notes (`freefall notes --json`)
//! - Running desktop applications list for Private mode & Per-App Notes pickers
//! - Redacted diagnostic report for Settings > About.

#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};

use serde::Serialize;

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

/// Non-secret readiness snapshot persisted to `~/.local/share/freefall/readiness.json`
/// (matching macOS `readiness.json`: permissions/display, active model, voice,
/// shortcut, and any detected problems — never API keys or user text).
#[derive(Debug, Clone, Serialize)]
pub struct ReadinessReport {
    pub platform: &'static str,
    pub version: &'static str,
    pub display_server: String,
    pub python_brain: String,
    pub gtk3_available: bool,
    pub tray_registered: bool,
    pub brain_connected: bool,
    pub provider: String,
    pub stt: String,
    pub ptt_shortcut: String,
    pub pointer_tolerance: String,
    pub allow_drive: bool,
    pub disclosure_accepted: bool,
    pub problems: Vec<String>,
}

/// Default path for Linux `readiness.json` (`$XDG_DATA_HOME/freefall/readiness.json`).
pub fn readiness_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg).join("freefall/readiness.json"));
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".local/share/freefall/readiness.json"))
}

/// Check if system Python has GTK3 + Cairo (`gi.repository.Gtk` 3.0) available.
pub fn check_gtk3_available() -> bool {
    for py in ["/usr/bin/python3", "python3"] {
        if let Ok(out) = Command::new(py)
            .args([
                "-c",
                "import gi; gi.require_version('Gtk', '3.0'); from gi.repository import Gtk; import cairo",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            && out.success()
        {
            return true;
        }
    }
    false
}

/// Build a redacted `ReadinessReport` and persist it to `readiness.json` (`0600`).
pub fn write_readiness(
    settings: &AppSettings,
    tray_registered: bool,
    brain_connected: bool,
) -> ReadinessReport {
    let display = match freefall_linux::display::detect(&|k| std::env::var(k).ok()) {
        freefall_linux::display::DisplayServer::X11 => "x11",
        freefall_linux::display::DisplayServer::Wayland => "wayland",
        freefall_linux::display::DisplayServer::None => "none",
    };
    let python = brain_python();
    let gtk3_available = check_gtk3_available();
    let mut problems = Vec::new();
    if display == "none" {
        problems.push("No X11 or Wayland display detected (DISPLAY / WAYLAND_DISPLAY unset).".into());
    }
    if !gtk3_available {
        problems.push("Python GTK3/Cairo bindings not found (install python3-gi gir1.2-gtk-3.0 python3-cairo).".into());
    }
    if !brain_connected {
        problems.push("Brain WebSocket is not connected yet.".into());
    }
    if !settings.disclosure_accepted {
        problems.push("First-run privacy disclosure has not been accepted yet.".into());
    }
    let report = ReadinessReport {
        platform: "linux",
        version: env!("CARGO_PKG_VERSION"),
        display_server: display.into(),
        python_brain: python.display().to_string(),
        gtk3_available,
        tray_registered,
        brain_connected,
        provider: settings.provider.clone(),
        stt: settings.stt.clone(),
        ptt_shortcut: settings.ptt_shortcut.clone(),
        pointer_tolerance: settings.pointer_tolerance.clone(),
        allow_drive: settings.allow_drive,
        disclosure_accepted: settings.disclosure_accepted,
        problems,
    };
    if let Some(path) = readiness_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        if let Ok(json) = serde_json::to_string_pretty(&report) {
            let _ = std::fs::write(&path, json.as_bytes());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    report
}

/// Default path for the caller audit log (`$XDG_DATA_HOME/freefall/audit.jsonl`).
pub fn audit_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg).join("freefall/audit.jsonl"));
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".local/share/freefall/audit.jsonl"))
}

/// Append a local Voice or Desktop event into `audit.jsonl` (0600 permissions)
/// so every caller (local and external) appears in one unified log.
pub fn append_audit_event(client: &str, op: &str, mode: &str, detail: &str, ok: bool) {
    use std::io::Write;
    let Some(path) = audit_path() else { return };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let time_str = Command::new("date")
        .arg("+%Y-%m-%d %H:%M:%S")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| secs.to_string());
    let entry = serde_json::json!({
        "ts": secs,
        "time": time_str,
        "client": client,
        "op": op,
        "mode": mode,
        "detail": detail.chars().take(220).collect::<String>(),
        "ok": ok,
    });
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{entry}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
}

/// Return the most recent external caller seen in `audit.jsonl` within the last
/// `window_secs` seconds (used to attribute remote MCP/REST actions to Cursor,
/// Antigravity, Hermes, HTTP API, or CLI).
pub fn recent_external_client(window_secs: f64) -> Option<String> {
    let path = audit_path()?;
    let raw = std::fs::read_to_string(&path).ok()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    for line in raw.lines().rev().take(20) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let ts = v.get("ts").and_then(|x| x.as_f64()).unwrap_or(0.0);
        if now - ts > window_secs {
            break;
        }
        let client = v.get("client").and_then(|x| x.as_str()).unwrap_or("").trim();
        let op = v.get("op").and_then(|x| x.as_str()).unwrap_or("");
        if !client.is_empty()
            && !matches!(client, "Voice" | "Desktop")
            && matches!(op, "run_task" | "act" | "say" | "set_mode" | "observe")
        {
            return Some(client.to_string());
        }
    }
    None
}

/// Read summarized callers and latest 25 audit events as JSON for the GTK UI.
pub fn read_audit_json() -> Option<String> {
    let path = audit_path()?;
    let raw = std::fs::read_to_string(&path).unwrap_or_default();
    let mut events: Vec<serde_json::Value> = Vec::new();
    let mut clients: std::collections::BTreeMap<String, (u64, f64, String, String, String)> =
        std::collections::BTreeMap::new();
    for line in raw.lines().rev().take(200) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let client = v
            .get("client")
            .and_then(|x| x.as_str())
            .unwrap_or("unknown")
            .to_string();
        let ts = v.get("ts").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let time_s = v.get("time").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let op = v.get("op").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let detail = v.get("detail").and_then(|x| x.as_str()).unwrap_or("").to_string();
        clients
            .entry(client)
            .and_modify(|slot| slot.0 += 1)
            .or_insert((1, ts, time_s, op, detail));
        if events.len() < 25 {
            events.push(v);
        }
    }
    let mut client_rows: Vec<serde_json::Value> = clients
        .into_iter()
        .map(|(name, (calls, ts, time_s, op, detail))| {
            serde_json::json!({
                "client": name,
                "calls": calls,
                "last_ts": ts,
                "last_time": time_s,
                "last_op": op,
                "last_detail": detail,
            })
        })
        .collect();
    client_rows.sort_by(|a, b| {
        let ta = a.get("last_ts").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let tb = b.get("last_ts").and_then(|x| x.as_f64()).unwrap_or(0.0);
        tb.partial_cmp(&ta).unwrap_or(std::cmp::Ordering::Equal)
    });
    Some(
        serde_json::json!({
            "path": path.display().to_string(),
            "clients": client_rows,
            "events": events,
        })
        .to_string(),
    )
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
