//! Non-secret persistent Linux app settings (`~/.config/freefall/linux-app.json`),
//! first-run onboarding state machine, and explicit privacy disclosure gate.
//!
//! API keys are NEVER part of `AppSettings`; they live exclusively in
//! `org.freedesktop.secrets` via [`crate::secrets`].

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::brain::BrainLaunchSpec;
use crate::secrets::SecretStore;

/// Model presets offered in Onboarding and Settings.
pub const MODEL_PRESETS: [(&str, &str); 5] = [
    ("Demo (offline, no model)", "fake:demo"),
    ("Ollama Local (qwen2.5vl)", "ollama:qwen2.5vl"),
    ("Anthropic Claude Sonnet", "anthropic:claude-sonnet-4-6"),
    ("OpenAI GPT-4o", "openai:gpt-4o"),
    ("Google Gemini 2.5 Flash", "gemini:gemini-2.5-flash"),
];

/// Speech-to-text presets offered in Settings > Voice.
pub const STT_PRESETS: [(&str, &str); 5] = [
    ("Whisper Small (on-device, local)", "whisper:small"),
    ("Parakeet v3 (on-device, local)", "parakeet:v3"),
    ("Local Whisper Server (localhost)", "whisper-local"),
    ("OpenAI Transcribe (cloud, needs key)", "openai:gpt-4o-mini-transcribe"),
    ("Off (text only)", "off"),
];

/// Neural & system reply voices offered in Settings > Voice.
pub const VOICE_PRESETS: [(&str, &str); 12] = [
    ("British Male — George (Kokoro)", "bm_george"),
    ("British Male — Daniel (Kokoro)", "bm_daniel"),
    ("British Male — Lewis (Kokoro)", "bm_lewis"),
    ("British Male — Fable (Kokoro)", "bm_fable"),
    ("British Female — Emma (Kokoro)", "bf_emma"),
    ("British Female — Isabella (Kokoro)", "bf_isabella"),
    ("US Female — Heart (Kokoro)", "af_heart"),
    ("US Female — Bella (Kokoro)", "af_bella"),
    ("US Female — Sky (Kokoro)", "af_sky"),
    ("US Male — Michael (Kokoro)", "am_michael"),
    ("US Male — Adam (Kokoro)", "am_adam"),
    ("System (espeak / spd-say)", "system"),
];

fn default_true() -> bool {
    true
}

fn default_countdown() -> u8 {
    30
}

fn default_voice_language() -> String {
    "auto".into()
}

fn default_voice_name() -> String {
    "bm_george".into()
}

fn default_voice_rate() -> u8 {
    50
}

fn default_pointer_tolerance() -> String {
    "standard".into()
}

/// Non-secret user preferences stored at `~/.config/freefall/linux-app.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppSettings {
    pub provider: String,
    pub decider: String,
    pub stt: String,
    pub private_app: Option<String>,
    pub allow_drive: bool,
    #[serde(default)]
    pub speak_replies: bool,
    #[serde(default = "default_true")]
    pub speak_on_voice: bool,
    pub ptt_shortcut: String,
    pub disclosure_accepted: bool,
    pub onboarding_done: bool,
    #[serde(default = "default_true")]
    pub show_buddy: bool,
    #[serde(default = "default_true")]
    pub follow_cursor: bool,
    #[serde(default = "default_true")]
    pub drawing_on: bool,
    #[serde(default)]
    pub memory_enabled: bool,
    #[serde(default = "default_true")]
    pub confirm_risky: bool,
    #[serde(default = "default_countdown")]
    pub countdown_s: u8,
    #[serde(default = "default_voice_language")]
    pub voice_language: String,
    #[serde(default = "default_voice_name")]
    pub voice_name: String,
    #[serde(default = "default_voice_rate")]
    pub voice_rate: u8,
    #[serde(default = "default_pointer_tolerance")]
    pub pointer_tolerance: String,
    /// Capture display id (`0` = all displays combined on multi-monitor X11,
    /// `1` = primary display, `2` = second display, etc.).
    #[serde(default)]
    pub capture_display: u32,
    #[serde(default)]
    pub openai_compatible_base_url: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            provider: "fake:demo".into(),
            decider: "local".into(),
            stt: "whisper:small".into(),
            private_app: None,
            allow_drive: false,
            speak_replies: false,
            speak_on_voice: true,
            ptt_shortcut: "Ctrl+Space".into(),
            disclosure_accepted: false,
            onboarding_done: false,
            show_buddy: true,
            follow_cursor: true,
            drawing_on: true,
            memory_enabled: false,
            confirm_risky: true,
            countdown_s: 30,
            voice_language: "auto".into(),
            voice_name: "bm_george".into(),
            voice_rate: 50,
            pointer_tolerance: "standard".into(),
            capture_display: 0,
            openai_compatible_base_url: None,
        }
    }
}

impl AppSettings {
    /// Default XDG config path (`$XDG_CONFIG_HOME/freefall/linux-app.json`).
    pub fn default_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.trim().is_empty()
        {
            return Some(PathBuf::from(xdg).join("freefall/linux-app.json"));
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.trim().is_empty())
            .map(|h| PathBuf::from(h).join(".config/freefall/linux-app.json"))
    }

    /// Load settings from `path`, returning defaults if the file does not exist.
    pub fn load(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw =
            std::fs::read_to_string(path).map_err(|e| format!("failed to read settings {}: {e}", path.display()))?;
        serde_json::from_str(&raw).map_err(|e| format!("invalid settings JSON in {}: {e}", path.display()))
    }

    /// Save non-secret settings to `path` with strict `0700`/`0600` POSIX permissions.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| format!("failed to encode settings: {e}"))?;
        std::fs::write(path, json.as_bytes()).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    /// Explicit disclosure gate: real screen frames may NEVER be captured until
    /// the user has accepted the privacy disclosure screen (or passed `--yes`).
    pub fn can_capture_real_screen(&self, cli_yes: bool) -> bool {
        cli_yes || self.disclosure_accepted
    }

    /// Build a `BrainLaunchSpec` combining non-secret preferences with API keys
    /// loaded directly from the Secret Service keyring (never from disk).
    pub fn to_brain_spec(&self, port: Option<u16>, secrets: Option<&dyn SecretStore>) -> BrainLaunchSpec {
        let mut secret_env = secrets.map(SecretStore::load_env_map).unwrap_or_default();
        if let Some(url) = self.openai_compatible_base_url.as_deref().map(str::trim)
            && !url.is_empty()
        {
            secret_env.insert("FREEFALL_OPENAI_COMPATIBLE_BASE_URL".into(), url.into());
        }
        BrainLaunchSpec {
            python: None,
            provider: Some(self.provider.clone()),
            decider: Some(self.decider.clone()),
            stt: Some(self.stt.clone()),
            stt_language: Some(self.voice_language.clone()),
            port,
            secret_env,
        }
    }

    /// Human-readable privacy disclosure shown during onboarding before capture.
    pub fn disclosure_summary(&self) -> String {
        let scope = match &self.private_app {
            Some(app) => format!("only windows of {app} (Private mode)"),
            None => "your screen while a task is running".into(),
        };
        let provider = crate::state::provider_display_name(Some(&self.provider));
        format!(
            "Freefall shares {scope} with {provider}. Password fields are blacked out before leaving your computer. Press Esc twice anytime to stop."
        )
    }
}

/// First-run onboarding steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingStep {
    /// Step 1: Pick Demo / Ollama / Cloud model ("See it work first").
    ModelPicker,
    /// Step 2: Explicit privacy disclosure consent before any real capture.
    Disclosure,
    /// Complete — app enters main Quick-Ask view.
    Done,
}

/// State machine for first-run onboarding.
#[derive(Debug, Clone)]
pub struct OnboardingFlow {
    pub step: OnboardingStep,
    pub preset_index: usize,
}

impl OnboardingFlow {
    pub fn for_settings(settings: &AppSettings) -> Self {
        let preset_index = MODEL_PRESETS
            .iter()
            .position(|(_, spec)| *spec == settings.provider)
            .unwrap_or(0);
        let step = if settings.onboarding_done && settings.disclosure_accepted {
            OnboardingStep::Done
        } else if settings.onboarding_done {
            OnboardingStep::Disclosure
        } else {
            OnboardingStep::ModelPicker
        };
        Self { step, preset_index }
    }

    pub fn select_preset(&mut self, index: usize, settings: &mut AppSettings) {
        if let Some((_, spec)) = MODEL_PRESETS.get(index) {
            self.preset_index = index;
            settings.provider = (*spec).to_string();
        }
    }

    pub fn advance_to_disclosure(&mut self) {
        if self.step == OnboardingStep::ModelPicker {
            self.step = OnboardingStep::Disclosure;
        }
    }

    pub fn accept_disclosure(&mut self, settings: &mut AppSettings) {
        settings.disclosure_accepted = true;
        settings.onboarding_done = true;
        self.step = OnboardingStep::Done;
    }

    pub fn decline_disclosure(&mut self, settings: &mut AppSettings) {
        settings.disclosure_accepted = false;
        self.step = OnboardingStep::ModelPicker;
    }
}

/// Apply a model/key update: store any new API key exclusively in the Secret
/// Service keyring, save non-secret settings to disk, and return the refreshed
/// `BrainLaunchSpec` so the supervisor restarts the managed brain cleanly.
pub fn apply_settings_and_key(
    settings: &AppSettings,
    settings_path: &Path,
    new_key: Option<(&str, &str)>,
    port: Option<u16>,
    secrets: &mut dyn SecretStore,
) -> Result<BrainLaunchSpec, String> {
    if let Some((provider, secret)) = new_key
        && !secret.trim().is_empty()
    {
        secrets.set_key(provider, secret)?;
    }
    settings.save(settings_path)?;
    Ok(settings.to_brain_spec(port, Some(secrets)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecrets;

    #[test]
    fn settings_round_trip_never_writes_api_keys_to_disk() {
        let tmp = std::env::temp_dir().join(format!("freefall-settings-test-{}", std::process::id()));
        let path = tmp.join("linux-app.json");
        let settings = AppSettings {
            provider: "anthropic:claude-sonnet-4-6".into(),
            allow_drive: true,
            ..Default::default()
        };

        let mut secrets = MemorySecrets::default();
        let spec = apply_settings_and_key(
            &settings,
            &path,
            Some(("anthropic", "sk-ant-super-secret-value")),
            Some(18772),
            &mut secrets,
        )
        .unwrap();

        let disk_text = std::fs::read_to_string(&path).unwrap();
        assert!(!disk_text.contains("sk-ant-super-secret-value"));
        assert!(!disk_text.contains("ANTHROPIC_API_KEY"));

        let loaded = AppSettings::load(&path).unwrap();
        assert_eq!(loaded, settings);
        assert_eq!(
            spec.secret_env.get("ANTHROPIC_API_KEY").map(String::as_str),
            Some("sk-ant-super-secret-value")
        );
        assert_eq!(spec.provider.as_deref(), Some("anthropic:claude-sonnet-4-6"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn disclosure_gate_blocks_real_capture_until_explicitly_accepted() {
        let mut settings = AppSettings::default();
        assert!(!settings.can_capture_real_screen(false));
        assert!(settings.can_capture_real_screen(true));

        let mut flow = OnboardingFlow::for_settings(&settings);
        assert_eq!(flow.step, OnboardingStep::ModelPicker);
        flow.select_preset(1, &mut settings);
        assert_eq!(settings.provider, "ollama:qwen2.5vl");
        flow.advance_to_disclosure();
        assert_eq!(flow.step, OnboardingStep::Disclosure);
        assert!(!settings.can_capture_real_screen(false));

        flow.decline_disclosure(&mut settings);
        assert_eq!(flow.step, OnboardingStep::ModelPicker);
        assert!(!settings.can_capture_real_screen(false));

        flow.advance_to_disclosure();
        flow.accept_disclosure(&mut settings);
        assert_eq!(flow.step, OnboardingStep::Done);
        assert!(settings.can_capture_real_screen(false));
    }
}
