//! Persistent local task history (`~/.local/share/freefall/history.json`) and
//! local memory (`~/.freefall/memory.json`), matching the macOS app's
//! `TaskRecord`, `Step`, and `MemoryStore`.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_HISTORY_TASKS: usize = 100;
const MAX_MEMORY_TASKS: usize = 12;

/// One step inside a task's timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRecord {
    pub id: String,
    pub text: String,
    /// `"active"`, `"done"`, `"failed"`, or `"waiting"`.
    pub status: String,
    pub duration_ms: u64,
}

fn default_source() -> String {
    "Desktop".into()
}

/// One completed or in-progress Freefall task, matching macOS `TaskRecord`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub title: String,
    pub mode: String,
    #[serde(default = "default_source")]
    pub source: String,
    pub started_ms: u64,
    pub duration_ms: u64,
    /// `"active"`, `"done"`, `"stopped"`, or `"failed"`.
    pub state: String,
    pub landed: bool,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub steps: Vec<StepRecord>,
}

impl TaskRecord {
    pub fn new(id: impl Into<String>, title: impl Into<String>, mode: impl Into<String>) -> Self {
        Self::with_source(id, title, mode, "Desktop")
    }

    pub fn with_source(
        id: impl Into<String>,
        title: impl Into<String>,
        mode: impl Into<String>,
        source: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            mode: mode.into(),
            source: source.into(),
            started_ms: now_epoch_ms(),
            duration_ms: 0,
            state: "active".into(),
            landed: false,
            notes: Vec::new(),
            steps: Vec::new(),
        }
    }

    pub fn push_step(&mut self, id: impl Into<String>, text: impl Into<String>) {
        // Mark any prior active step done so the vertical timeline reads cleanly.
        for s in &mut self.steps {
            if s.status == "active" {
                s.status = "done".into();
            }
        }
        self.steps.push(StepRecord {
            id: id.into(),
            text: text.into(),
            status: "active".into(),
            duration_ms: 0,
        });
    }

    pub fn finish_step(&mut self, id: &str, ok: bool, duration_ms: u64, detail: Option<&str>) {
        if let Some(step) = self.steps.iter_mut().rev().find(|s| s.id == id) {
            step.status = if ok { "done" } else { "failed" }.into();
            step.duration_ms = duration_ms;
            if let Some(d) = detail
                && !d.trim().is_empty()
                && !ok
            {
                step.text = format!("{} — {}", step.text, d.trim());
            }
        }
    }

    pub fn finish(&mut self, landed: bool, state: &str, note: Option<String>) {
        self.landed = landed;
        self.state = state.into();
        self.duration_ms = now_epoch_ms().saturating_sub(self.started_ms);
        for s in &mut self.steps {
            if s.status == "active" {
                s.status = if landed { "done" } else { "failed" }.into();
            }
        }
        if let Some(n) = note
            && !n.trim().is_empty()
            && !self.notes.iter().any(|existing| existing == &n)
        {
            self.notes.push(n);
        }
    }
}

/// Persistent list of recent tasks (newest first).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TaskHistory {
    pub tasks: Vec<TaskRecord>,
}

impl TaskHistory {
    pub fn default_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return Some(PathBuf::from(xdg).join("freefall/history.json"));
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| PathBuf::from(h).join(".local/share/freefall/history.json"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn record(&mut self, task: TaskRecord) {
        self.tasks.retain(|t| t.id != task.id);
        self.tasks.insert(0, task);
        if self.tasks.len() > MAX_HISTORY_TASKS {
            self.tasks.truncate(MAX_HISTORY_TASKS);
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_private_json(path, self)
    }
}

/// Local memory of recent tasks & user preferences (`~/.freefall/memory.json`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LocalMemory {
    #[serde(default)]
    pub preferences: Vec<String>,
    #[serde(default)]
    pub tasks: Vec<String>,
}

impl LocalMemory {
    pub fn default_path() -> Option<PathBuf> {
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| PathBuf::from(h).join(".freefall/memory.json"))
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        write_private_json(path, self)
    }

    pub fn add_task(&mut self, title: &str) {
        let clean = title.trim();
        if clean.is_empty() {
            return;
        }
        self.tasks.retain(|t| t != clean);
        self.tasks.insert(0, clean.chars().take(160).collect());
        if self.tasks.len() > MAX_MEMORY_TASKS {
            self.tasks.truncate(MAX_MEMORY_TASKS);
        }
    }

    pub fn add_preference(&mut self, pref: &str) {
        let clean = pref.trim();
        if clean.is_empty() {
            return;
        }
        if !self.preferences.iter().any(|p| p == clean) {
            self.preferences.push(clean.chars().take(200).collect());
        }
    }

    pub fn clear(&mut self) {
        self.preferences.clear();
        self.tasks.clear();
    }

    /// Plain summary sent to the brain via `memory.set` when memory is enabled.
    pub fn format_for_brain(&self) -> String {
        let mut lines = Vec::new();
        if !self.preferences.is_empty() {
            lines.push("Preferences:".to_string());
            for p in &self.preferences {
                lines.push(format!("- {p}"));
            }
        }
        if !self.tasks.is_empty() {
            lines.push("Recent tasks:".to_string());
            for t in self.tasks.iter().take(6) {
                lines.push(format!("- {t}"));
            }
        }
        lines.join("\n")
    }
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn write_private_json<T: Serialize>(path: &Path, val: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let body = serde_json::to_string_pretty(val).map_err(|e| format!("serialize: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, format!("{body}\n")).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("rename {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_record_and_memory_round_trip() {
        let mut t = TaskRecord::new("t1", "Open Firefox", "drive");
        t.push_step("c1", "Open \"Firefox\"");
        t.finish_step("c1", true, 320, None);
        t.finish(true, "done", Some("Opened Firefox".into()));
        assert!(t.landed);
        assert_eq!(t.steps[0].status, "done");
        assert_eq!(t.steps[0].duration_ms, 320);

        let mut mem = LocalMemory::default();
        mem.add_preference("Sign emails as Abdul");
        mem.add_task("Open Firefox");
        let text = mem.format_for_brain();
        assert!(text.contains("Sign emails as Abdul"));
        assert!(text.contains("Open Firefox"));
    }
}
