//! The user's input, watched without consuming it, for the core runner's
//! `RunHooks.user_events`.
//!
//! X11: XInput2 raw events on the root window (every key, button and motion,
//! whatever window has focus). Events from an XTest device are the agent's
//! own (drive mode posts through XTest), so they carry `EVENT_TAG` and the
//! arbiter ignores them.
//!
//! Wayland: a client can not see global keys. The GlobalShortcuts portal
//! binds a stop shortcut the user confirms in the compositor; any activation
//! stops everything at once.
//!
//! The OS side runs on its own thread and sends here through a channel.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Instant;

use freefall_client_core::safety::{EVENT_TAG, UserEvent, UserEventKind};

/// XInput2 raw event types (XI2.h).
pub const XI_RAW_KEY_PRESS: u16 = 13;
pub const XI_RAW_KEY_RELEASE: u16 = 14;
pub const XI_RAW_BUTTON_PRESS: u16 = 15;
pub const XI_RAW_BUTTON_RELEASE: u16 = 16;
pub const XI_RAW_MOTION: u16 = 17;

/// One raw XI2 event to a user event. `escape` are the keycodes that carry
/// the Escape keysym; `xtest` the XTest slave device ids.
pub fn from_raw(evtype: u16, detail: u32, sourceid: u16, escape: &[u32], xtest: &[u16], t: f64) -> Option<UserEvent> {
    let kind = match evtype {
        XI_RAW_KEY_PRESS => UserEventKind::KeyDown {
            escape: escape.contains(&detail),
        },
        XI_RAW_KEY_RELEASE => UserEventKind::KeyUp,
        XI_RAW_BUTTON_PRESS if (4..=7).contains(&detail) => UserEventKind::Scroll,
        XI_RAW_BUTTON_PRESS => UserEventKind::MouseDown,
        XI_RAW_BUTTON_RELEASE if (4..=7).contains(&detail) => return None,
        XI_RAW_BUTTON_RELEASE => UserEventKind::MouseUp,
        XI_RAW_MOTION => UserEventKind::MouseMove,
        _ => return None,
    };
    let tag = if xtest.contains(&sourceid) { EVENT_TAG } else { 0 };
    Some(UserEvent { kind, tag, t })
}

/// XTest devices are named "Virtual core XTEST pointer" / "... keyboard".
pub fn is_xtest_device(name: &str) -> bool {
    name.contains("XTEST")
}

/// Shortcut ids bound through the GlobalShortcuts portal.
pub const STOP_SHORTCUT_ID: &str = "freefall-stop";
pub const STOP_SHORTCUT_TRIGGER: &str = "LOGO+Escape";
pub const PTT_SHORTCUT_ID: &str = "freefall-ptt";
pub const PTT_SHORTCUT_TRIGGER: &str = "CTRL+space";

/// Push-to-talk state transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PttEvent {
    Pressed,
    Released,
}

/// Parsed X11 keysym specification for a push-to-talk shortcut.
/// Each entry in `modifier_groups` is an OR-set of acceptable keysyms (e.g.
/// `[Control_L, Control_R]`), and every group plus one of `trigger_syms` must
/// be held simultaneously.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PttShortcutSpec {
    pub modifier_groups: Vec<Vec<u32>>,
    pub trigger_syms: Vec<u32>,
}

/// Parse a human-readable shortcut like `"Ctrl+Space"`, `"Alt+Space"`,
/// `"Super+Space"`, `"Ctrl+Shift+Space"`, `"Right Ctrl"`, `"Right Alt"`,
/// or `"F8"`..`"F12"` into X11 keysyms. Unknown inputs safely fall back to
/// `Ctrl+Space`.
pub fn parse_ptt_shortcut(spec: &str) -> PttShortcutSpec {
    let default_ctrl_space = || PttShortcutSpec {
        modifier_groups: vec![vec![0xffe3, 0xffe4]],
        trigger_syms: vec![0x0020],
    };
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return default_ctrl_space();
    }
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "right ctrl" | "rctrl" | "control_r" => {
            return PttShortcutSpec {
                modifier_groups: Vec::new(),
                trigger_syms: vec![0xffe4],
            };
        }
        "right alt" | "ralt" | "alt_r" => {
            return PttShortcutSpec {
                modifier_groups: Vec::new(),
                trigger_syms: vec![0xffea, 0xfe03], // Alt_R or ISO_Level3_Shift
            };
        }
        _ => {}
    }

    let parts: Vec<String> = trimmed
        .split('+')
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return default_ctrl_space();
    }

    let mut modifier_groups: Vec<Vec<u32>> = Vec::new();
    let mut trigger_syms: Option<Vec<u32>> = None;

    for (idx, part) in parts.iter().enumerate() {
        let is_last = idx + 1 == parts.len();
        if !is_last {
            match part.as_str() {
                "ctrl" | "control" => modifier_groups.push(vec![0xffe3, 0xffe4]),
                "alt" | "option" => modifier_groups.push(vec![0xffe9, 0xffea]),
                "shift" => modifier_groups.push(vec![0xffe1, 0xffe2]),
                "super" | "meta" | "logo" | "win" => modifier_groups.push(vec![0xffeb, 0xffec]),
                _ => return default_ctrl_space(),
            }
        } else {
            let syms = match part.as_str() {
                "space" => vec![0x0020],
                "tab" => vec![0xff09],
                "return" | "enter" => vec![0xff0d],
                "f1" => vec![0xffbe],
                "f2" => vec![0xffbf],
                "f3" => vec![0xffc0],
                "f4" => vec![0xffc1],
                "f5" => vec![0xffc2],
                "f6" => vec![0xffc3],
                "f7" => vec![0xffc4],
                "f8" => vec![0xffc5],
                "f9" => vec![0xffc6],
                "f10" => vec![0xffc7],
                "f11" => vec![0xffc8],
                "f12" => vec![0xffc9],
                "right ctrl" | "rctrl" => vec![0xffe4],
                "right alt" | "ralt" => vec![0xffea, 0xfe03],
                s if s.len() == 1 => {
                    let ch = s.chars().next().unwrap();
                    if ch.is_ascii_alphanumeric() {
                        vec![ch as u32]
                    } else {
                        return default_ctrl_space();
                    }
                }
                _ => return default_ctrl_space(),
            };
            trigger_syms = Some(syms);
        }
    }

    match trigger_syms {
        Some(t) if !t.is_empty() => PttShortcutSpec {
            modifier_groups,
            trigger_syms: t,
        },
        _ => default_ctrl_space(),
    }
}

/// Edge-triggered chord tracker for push-to-talk on X11 (default Ctrl+Space).
/// Supports zero, one, or multiple modifier groups and ignores events from
/// XTest slave devices.
#[derive(Debug, Clone)]
pub struct PttTracker {
    modifier_groups: Vec<Vec<u32>>,
    mods_down: Vec<bool>,
    triggers: Vec<u32>,
    trigger_down: bool,
    active: bool,
}

impl PttTracker {
    pub fn new(modifiers: Vec<u32>, triggers: Vec<u32>) -> Self {
        let groups = if modifiers.is_empty() {
            Vec::new()
        } else {
            vec![modifiers]
        };
        Self::with_groups(groups, triggers)
    }

    pub fn with_groups(modifier_groups: Vec<Vec<u32>>, triggers: Vec<u32>) -> Self {
        let mods_down = vec![false; modifier_groups.len()];
        PttTracker {
            modifier_groups,
            mods_down,
            triggers,
            trigger_down: false,
            active: false,
        }
    }

    pub fn observe(&mut self, evtype: u16, detail: u32, sourceid: u16, xtest: &[u16]) -> Option<PttEvent> {
        if xtest.contains(&sourceid) {
            return None;
        }
        let pressed = match evtype {
            XI_RAW_KEY_PRESS => true,
            XI_RAW_KEY_RELEASE => false,
            _ => return None,
        };
        let mut matched = false;
        for (idx, group) in self.modifier_groups.iter().enumerate() {
            if group.contains(&detail) {
                self.mods_down[idx] = pressed;
                matched = true;
            }
        }
        if self.triggers.contains(&detail) {
            self.trigger_down = pressed;
            matched = true;
        }
        if !matched {
            return None;
        }
        let all_mods = self.mods_down.iter().all(|down| *down);
        let now_active = all_mods && self.trigger_down;
        if now_active && !self.active {
            self.active = true;
            Some(PttEvent::Pressed)
        } else if !now_active && self.active {
            self.active = false;
            Some(PttEvent::Released)
        } else {
            None
        }
    }
}

/// What the OS side sends to the session.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// A key, button or pointer event: Esc twice and user takeover are the
    /// core arbiter's call.
    User(UserEvent),
    /// The stop shortcut: stop everything at once.
    Stop,
    /// Push-to-talk hotkey pressed (open microphone).
    PttStart,
    /// Push-to-talk hotkey released (close microphone and send audio.end).
    PttEnd,
}

pub fn shortcut_activated(id: &str) -> Option<Signal> {
    match id {
        STOP_SHORTCUT_ID => Some(Signal::Stop),
        PTT_SHORTCUT_ID => Some(Signal::PttStart),
        _ => None,
    }
}

pub fn shortcut_deactivated(id: &str) -> Option<Signal> {
    (id == PTT_SHORTCUT_ID).then_some(Signal::PttEnd)
}

/// The stop shortcut only counts when the compositor says which keys trigger
/// it (`trigger_description` from BindShortcuts): a binding the user never
/// confirmed, or one with no keys, is no way to stop the agent.
pub fn bound_trigger(shortcuts: &[(String, String)]) -> Result<String, String> {
    shortcuts
        .iter()
        .find(|(id, trigger)| id == STOP_SHORTCUT_ID && !trigger.trim().is_empty())
        .map(|(_, trigger)| trigger.trim().to_string())
        .ok_or_else(|| "the compositor bound no keys to the stop shortcut".into())
}

/// The app id Freefall registers with the portal before binding the stop
/// shortcut (public #906): GNOME refuses BindShortcuts from an unregistered
/// host app with "An app id is required". The portal accepts an id only when
/// a `.desktop` file of that basename is installed, so FREEFALL_APP_ID names
/// another one (for example the id a package manager gave the AppImage).
pub const DEFAULT_APP_ID: &str = "ai.freefall.app";

pub fn app_id(env: Option<String>) -> String {
    env.map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_APP_ID.into())
}

/// Registering is best-effort: portals before xdg-desktop-portal 1.19 have
/// no Registry, and KDE and wlroots bind shortcuts without one. Only when
/// binding then fails does the registration error matter, so it is added
/// to the bind error instead of stopping the monitor on its own.
pub fn bind_error(err: String, app_id: &str, registered: &Result<(), String>) -> String {
    match registered {
        Ok(()) => err,
        Err(why) => format!(
            "{err}; registering the portal app id {app_id:?} failed ({why}): install {app_id}.desktop \
             or set FREEFALL_APP_ID to the id of an installed .desktop file"
        ),
    }
}

/// Two Escape presses at the same instant: the core arbiter's "Esc twice",
/// which stops everything. How a stop reaches the session through
/// `RunHooks.user_events`.
pub fn stop_events(t: f64) -> [UserEvent; 2] {
    let esc = UserEvent {
        kind: UserEventKind::KeyDown { escape: true },
        tag: 0,
        t,
    };
    [esc, esc]
}

/// The session's end of the monitor thread. A thread that dies (lost X
/// connection, portal closed) is reported as a stop: the user would
/// otherwise have no way to stop the agent.
#[derive(Debug)]
pub struct ChannelMonitor {
    rx: Receiver<Signal>,
    start: Instant,
    dead: bool,
    ptt_events: Vec<PttEvent>,
    /// `idle()` keeps its own sender, so the channel never disconnects.
    _keep: Option<Sender<Signal>>,
}

impl ChannelMonitor {
    pub fn new() -> (ChannelMonitor, Sender<Signal>) {
        let (tx, rx) = channel();
        (
            ChannelMonitor {
                rx,
                start: Instant::now(),
                dead: false,
                ptt_events: Vec::new(),
                _keep: None,
            },
            tx,
        )
    }

    /// A monitor with no OS side, for modes that post nothing (dry-run,
    /// Guide) when no real monitor could start: it never reports anything,
    /// in particular never a disconnect (which would read as a stop).
    pub fn idle() -> ChannelMonitor {
        let (tx, rx) = channel();
        ChannelMonitor {
            rx,
            start: Instant::now(),
            dead: false,
            ptt_events: Vec::new(),
            _keep: Some(tx),
        }
    }

    /// Events since the last call, for `RunHooks.user_events`. Never blocks.
    pub fn drain(&mut self) -> Vec<UserEvent> {
        let mut out = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(Signal::User(e)) => out.push(e),
                Ok(Signal::Stop) => out.extend(stop_events(self.start.elapsed().as_secs_f64())),
                Ok(Signal::PttStart) => self.ptt_events.push(PttEvent::Pressed),
                Ok(Signal::PttEnd) => self.ptt_events.push(PttEvent::Released),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.dead {
                        self.dead = true;
                        out.extend(stop_events(self.start.elapsed().as_secs_f64()));
                    }
                    break;
                }
            }
        }
        out
    }

    /// Push-to-talk transitions buffered since the last call. Never blocks.
    pub fn drain_ptt(&mut self) -> Vec<PttEvent> {
        std::mem::take(&mut self.ptt_events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_portal_app_id_defaults_and_can_be_overridden() {
        assert_eq!(app_id(None), DEFAULT_APP_ID);
        assert_eq!(app_id(Some("  ".into())), DEFAULT_APP_ID);
        assert_eq!(app_id(Some("io.example.Freefall".into())), "io.example.Freefall");
    }

    #[test]
    fn a_failed_registration_is_named_only_when_binding_fails() {
        // public #906: GNOME refuses BindShortcuts with "An app id is required".
        let bind = "An app id is required".to_string();
        assert_eq!(bind_error(bind.clone(), DEFAULT_APP_ID, &Ok(())), bind);
        let e = bind_error(bind, "ai.freefall.app", &Err("App info not found".into()));
        assert!(e.starts_with("An app id is required; registering"), "{e}");
        assert!(
            e.contains("ai.freefall.app.desktop") && e.contains("FREEFALL_APP_ID"),
            "{e}"
        );
    }
    use freefall_client_core::safety::{Decision, InputArbiter};

    #[test]
    fn raw_events_map_and_xtest_is_tagged() {
        let esc = [9];
        let key = from_raw(XI_RAW_KEY_PRESS, 9, 3, &esc, &[4, 5], 1.0).unwrap();
        assert_eq!((key.kind, key.tag), (UserEventKind::KeyDown { escape: true }, 0));
        let ours = from_raw(XI_RAW_KEY_PRESS, 9, 5, &esc, &[4, 5], 1.0).unwrap();
        assert_eq!(ours.tag, EVENT_TAG);
        assert_eq!(
            from_raw(XI_RAW_KEY_PRESS, 38, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::KeyDown { escape: false }
        );
        assert_eq!(
            from_raw(XI_RAW_BUTTON_PRESS, 4, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::Scroll
        );
        assert_eq!(from_raw(XI_RAW_BUTTON_RELEASE, 5, 3, &esc, &[], 1.0), None);
        assert_eq!(
            from_raw(XI_RAW_BUTTON_PRESS, 1, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::MouseDown
        );
        assert_eq!(
            from_raw(XI_RAW_MOTION, 0, 3, &esc, &[], 1.0).unwrap().kind,
            UserEventKind::MouseMove
        );
        assert_eq!(from_raw(2, 0, 3, &esc, &[], 1.0), None);
        assert!(is_xtest_device("Virtual core XTEST keyboard"));
        assert!(!is_xtest_device("AT Translated Set 2 keyboard"));
    }

    fn kills(events: &[UserEvent], arbiter: &mut InputArbiter) -> bool {
        events.iter().any(|e| arbiter.observe(*e, true) == Decision::KillAll)
    }

    #[test]
    fn a_stop_or_a_dead_thread_is_esc_twice_to_the_core() {
        let (mut m, tx) = ChannelMonitor::new();
        assert!(m.drain().is_empty());
        let user = from_raw(XI_RAW_KEY_PRESS, 38, 3, &[9], &[], 0.1).unwrap();
        tx.send(Signal::User(user)).unwrap();
        assert_eq!(m.drain(), vec![user]);
        // A single real Esc earlier does not change the outcome.
        let mut a = InputArbiter::new();
        assert!(!kills(
            &[UserEvent {
                kind: UserEventKind::KeyDown { escape: true },
                tag: 0,
                t: 99.0
            }],
            &mut a
        ));
        tx.send(shortcut_activated(STOP_SHORTCUT_ID).unwrap()).unwrap();
        assert!(kills(&m.drain(), &mut a), "the stop shortcut stops everything");
        assert_eq!(shortcut_activated("other"), None);
        drop(tx);
        assert!(
            kills(&m.drain(), &mut InputArbiter::new()),
            "a dead monitor stops everything"
        );
        assert!(m.drain().is_empty(), "reported once");
    }

    #[test]
    fn an_idle_monitor_never_reports_a_stop() {
        let mut m = ChannelMonitor::idle();
        for _ in 0..5 {
            assert!(m.drain().is_empty(), "no disconnect, no Esc twice");
        }
    }

    #[test]
    fn the_stop_shortcut_needs_keys_the_compositor_bound() {
        let s = |id: &str, t: &str| (id.to_string(), t.to_string());
        assert_eq!(
            bound_trigger(&[s(STOP_SHORTCUT_ID, "Super+Escape")]),
            Ok("Super+Escape".into())
        );
        assert!(bound_trigger(&[s(STOP_SHORTCUT_ID, "  ")]).is_err());
        assert!(bound_trigger(&[s("other", "Ctrl+Q")]).is_err());
        assert!(bound_trigger(&[]).is_err());
    }

    #[test]
    fn ptt_tracker_fires_on_chord_and_ignores_xtest() {
        let mut ptt = PttTracker::new(vec![37, 105], vec![65]);
        assert_eq!(ptt.observe(XI_RAW_KEY_PRESS, 37, 3, &[5]), None);
        assert_eq!(ptt.observe(XI_RAW_KEY_PRESS, 65, 3, &[5]), Some(PttEvent::Pressed));
        // Key repeat while held emits nothing.
        assert_eq!(ptt.observe(XI_RAW_KEY_PRESS, 65, 3, &[5]), None);
        // XTest events are ignored.
        assert_eq!(ptt.observe(XI_RAW_KEY_RELEASE, 65, 5, &[5]), None);
        // Releasing Space ends PTT.
        assert_eq!(ptt.observe(XI_RAW_KEY_RELEASE, 65, 3, &[5]), Some(PttEvent::Released));
        assert_eq!(ptt.observe(XI_RAW_KEY_RELEASE, 37, 3, &[5]), None);
        // Wayland portal activation/deactivation mapping.
        assert_eq!(shortcut_activated(PTT_SHORTCUT_ID), Some(Signal::PttStart));
        assert_eq!(shortcut_deactivated(PTT_SHORTCUT_ID), Some(Signal::PttEnd));
        assert_eq!(shortcut_deactivated(STOP_SHORTCUT_ID), None);
    }

    #[test]
    fn parse_ptt_shortcut_supports_single_keys_and_multi_modifier_chords() {
        let f9 = parse_ptt_shortcut("F9");
        assert!(f9.modifier_groups.is_empty());
        assert_eq!(f9.trigger_syms, vec![0xffc6]);

        let chord = parse_ptt_shortcut("Ctrl+Shift+Space");
        assert_eq!(chord.modifier_groups.len(), 2);
        assert_eq!(chord.trigger_syms, vec![0x0020]);

        let rctrl = parse_ptt_shortcut("Right Ctrl");
        assert!(rctrl.modifier_groups.is_empty());
        assert_eq!(rctrl.trigger_syms, vec![0xffe4]);

        // Multi-modifier tracker requires BOTH modifier groups + trigger.
        let mut tracker = PttTracker::with_groups(vec![vec![37, 105], vec![50, 62]], vec![65]);
        assert_eq!(tracker.observe(XI_RAW_KEY_PRESS, 37, 3, &[]), None);
        assert_eq!(tracker.observe(XI_RAW_KEY_PRESS, 65, 3, &[]), None); // Shift missing
        assert_eq!(tracker.observe(XI_RAW_KEY_PRESS, 50, 3, &[]), Some(PttEvent::Pressed));
        assert_eq!(tracker.observe(XI_RAW_KEY_RELEASE, 50, 3, &[]), Some(PttEvent::Released));

        // Single-key tracker fires immediately on trigger press/release.
        let mut single = PttTracker::with_groups(vec![], vec![75]);
        assert_eq!(single.observe(XI_RAW_KEY_PRESS, 75, 3, &[]), Some(PttEvent::Pressed));
        assert_eq!(single.observe(XI_RAW_KEY_RELEASE, 75, 3, &[]), Some(PttEvent::Released));
    }
}
