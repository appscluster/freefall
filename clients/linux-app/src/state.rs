//! Desktop app state machine: sharing indicator, mode switching, and active
//! task lifecycle. Pure Rust so it is tested on every OS.

use freefall_protocol::Mode;

/// High-level companion / tray status for the desktop app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppStatus {
    Idle,
    Listening,
    Thinking,
    Working(String),
    Paused(String),
    Error(String),
    Done(String),
}

impl AppStatus {
    /// Short label shown in the popover header and tray tooltip.
    pub fn label(&self) -> &str {
        match self {
            AppStatus::Idle => "Idle",
            AppStatus::Listening => "Listening",
            AppStatus::Thinking => "Thinking",
            AppStatus::Working(_) => "Working",
            AppStatus::Paused(_) => "Paused",
            AppStatus::Error(_) => "Error",
            AppStatus::Done(_) => "Done",
        }
    }

    /// True while a session or voice capture is actively running.
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            AppStatus::Listening | AppStatus::Thinking | AppStatus::Working(_) | AppStatus::Paused(_)
        )
    }

    /// StatusNotifierItem `Status` property (`"Active"` or `"NeedsAttention"`).
    pub fn sni_status(&self) -> &'static str {
        match self {
            AppStatus::Paused(_) | AppStatus::Error(_) => "NeedsAttention",
            _ => "Active",
        }
    }

    /// Detail text when present.
    pub fn detail(&self) -> Option<&str> {
        match self {
            AppStatus::Working(s) | AppStatus::Paused(s) | AppStatus::Error(s) | AppStatus::Done(s)
                if !s.is_empty() =>
            {
                Some(s.as_str())
            }
            _ => None,
        }
    }
}

/// What the tray and popover show for live screen-sharing transparency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharingIndicator {
    pub active: bool,
    pub provider: String,
    pub private_app: Option<String>,
}

impl SharingIndicator {
    pub fn badge_text(&self) -> String {
        if !self.active {
            return "Idle".into();
        }
        match &self.private_app {
            Some(app) => format!("{app} → {}", self.provider),
            None => format!("Screen → {}", self.provider),
        }
    }

    pub fn tooltip(&self, status: &AppStatus) -> String {
        let badge = self.badge_text();
        match status.detail() {
            Some(d) => format!("Freefall — {badge} ({}: {d})", status.label()),
            None if self.active => format!("Freefall — {badge} ({})", status.label()),
            None => format!("Freefall — {badge}"),
        }
    }
}

/// Core controller for the desktop tray/popover app.
#[derive(Debug, Clone)]
pub struct AppController {
    pub mode: Mode,
    pub drive_consent: bool,
    pub private_app: Option<String>,
    pub provider_label: String,
    pub status: AppStatus,
    pub active_task: Option<String>,
    pub steps: Vec<String>,
    max_steps: usize,
}

impl AppController {
    pub fn new(provider_label: impl Into<String>) -> Self {
        Self {
            mode: Mode::DryRun,
            drive_consent: false,
            private_app: None,
            provider_label: provider_label.into(),
            status: AppStatus::Idle,
            active_task: None,
            steps: Vec::new(),
            max_steps: 12,
        }
    }

    /// Switch acting mode; only allowed while idle, and Drive requires explicit opt-in.
    pub fn set_mode(&mut self, next: Mode) -> Result<(), String> {
        if self.status.is_active() {
            return Err("cannot switch mode while a task is running; stop the current task first".into());
        }
        if next == Mode::Drive && !self.drive_consent {
            return Err("Drive mode requires explicit opt-in in Settings (--allow-drive)".into());
        }
        self.mode = next;
        Ok(())
    }

    /// Begin a new prompt task.
    pub fn submit_task(&mut self, prompt: &str) -> Result<String, String> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return Err("enter a task before running".into());
        }
        if self.status.is_active() {
            return Err("a task is already running; stop it before starting another".into());
        }
        self.active_task = Some(trimmed.to_string());
        self.status = AppStatus::Thinking;
        self.steps.clear();
        self.push_step(format!("Task ({}): {trimmed}", self.mode.as_str()));
        Ok(trimmed.to_string())
    }

    /// Record a line of output from the active session.
    pub fn push_step(&mut self, line: impl Into<String>) {
        let line = line.into();
        if line.is_empty() {
            return;
        }
        if self.steps.len() >= self.max_steps {
            self.steps.remove(0);
        }
        self.steps.push(line);
    }

    /// Mark the active task as working on a concrete action/step.
    pub fn mark_working(&mut self, detail: impl Into<String>) {
        let detail = detail.into();
        self.push_step(detail.clone());
        self.status = AppStatus::Working(detail);
    }

    /// Mark the active task complete.
    pub fn mark_done(&mut self, summary: impl Into<String>) {
        let summary = summary.into();
        self.active_task = None;
        self.push_step(format!("Done: {summary}"));
        self.status = AppStatus::Done(summary);
    }

    /// Mark the active task failed or stopped.
    pub fn mark_error(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        self.active_task = None;
        self.push_step(format!("Error: {reason}"));
        self.status = AppStatus::Error(reason);
    }

    /// Stop any running task and return to idle.
    pub fn mark_stopped(&mut self) {
        self.active_task = None;
        self.push_step("Stopped by user");
        self.status = AppStatus::Idle;
    }

    pub fn indicator(&self) -> SharingIndicator {
        SharingIndicator {
            active: self.status.is_active(),
            provider: self.provider_label.clone(),
            private_app: self.private_app.clone(),
        }
    }
}

/// Human-friendly provider label derived from a `vendor:model` spec.
pub fn provider_display_name(spec: Option<&str>) -> String {
    let Some(raw) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
        return "Local".into();
    };
    let vendor = raw.split(':').next().unwrap_or(raw).to_ascii_lowercase();
    match vendor.as_str() {
        "anthropic" => "Anthropic".into(),
        "openai" => "OpenAI".into(),
        "gemini" | "google" => "Google Gemini".into(),
        "ollama" | "local" | "fake" => "Local".into(),
        "openrouter" => "OpenRouter".into(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indicator_shows_idle_and_live_provider_sharing() {
        let mut ctrl = AppController::new(provider_display_name(Some("anthropic:claude-sonnet-4-6")));
        assert_eq!(ctrl.indicator().badge_text(), "Idle");
        assert_eq!(ctrl.indicator().tooltip(&ctrl.status), "Freefall — Idle");

        ctrl.submit_task("scroll down").unwrap();
        assert_eq!(ctrl.indicator().badge_text(), "Screen → Anthropic");
        assert!(ctrl.indicator().tooltip(&ctrl.status).contains("Screen → Anthropic"));

        ctrl.private_app = Some("Firefox".into());
        assert_eq!(ctrl.indicator().badge_text(), "Firefox → Anthropic");
    }

    #[test]
    fn mode_switching_requires_idle_and_drive_consent() {
        let mut ctrl = AppController::new("Local");
        assert_eq!(ctrl.mode, Mode::DryRun);
        assert!(ctrl.set_mode(Mode::Background).is_ok());
        assert!(ctrl.set_mode(Mode::Guide).is_ok());
        assert!(ctrl.set_mode(Mode::Drive).is_err());

        ctrl.drive_consent = true;
        assert!(ctrl.set_mode(Mode::Drive).is_ok());

        ctrl.submit_task("open settings").unwrap();
        assert!(ctrl.set_mode(Mode::DryRun).is_err());

        ctrl.mark_stopped();
        assert!(ctrl.set_mode(Mode::DryRun).is_ok());
    }

    #[test]
    fn task_lifecycle_caps_step_history() {
        let mut ctrl = AppController::new("Local");
        assert!(ctrl.submit_task("   ").is_err());
        ctrl.submit_task("check status").unwrap();
        for i in 0..20 {
            ctrl.mark_working(format!("step {i}"));
        }
        assert_eq!(ctrl.steps.len(), 12);
        assert_eq!(ctrl.steps.last().unwrap(), "step 19");
        ctrl.mark_done("complete");
        assert!(!ctrl.status.is_active());
        assert!(ctrl.active_task.is_none());
    }
}
