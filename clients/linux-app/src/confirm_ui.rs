//! Interactive Confirmation Pill state machine and thread-safe bridge for
//! `confirm.request` actions from the Freefall brain.
//!
//! Safety invariants:
//! - Never steals keyboard focus preemptively.
//! - Cannot self-approve from pre-existing keystrokes or instantaneous stray
//!   clicks (requires explicit click on `NOW` after a short arming guard).
//! - Auto-denies on countdown timeout, `Cancel`, `Esc`, or bridge drop.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use freefall_client_core::session::ConfirmHandler;
use freefall_protocol::ConfirmRequest;

use crate::ui::{Rect, Surface};

/// Minimum time a newly shown confirmation pill must be visible before `NOW`
/// accepts approval, preventing accidental approval from an in-flight click.
pub const ARM_DELAY: Duration = Duration::from_millis(250);

pub const PILL_W: u16 = 460;
pub const PILL_H: u16 = 104;

/// Button hit targets on the Confirmation Pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillHit {
    Cancel,
    Approve,
}

/// Resolution of a pending confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmOutcome {
    Approved,
    Denied,
    TimedOut,
}

/// Active confirmation request shown in the overlay pill.
#[derive(Debug, Clone)]
pub struct PendingConfirm {
    pub confirm_id: String,
    pub cmd_id: String,
    pub summary: String,
    pub timeout: Duration,
    pub shown_at: Instant,
    reply_tx: Option<Sender<bool>>,
}

impl PendingConfirm {
    pub fn from_request(req: &ConfirmRequest, shown_at: Instant, reply_tx: Option<Sender<bool>>) -> Self {
        let secs = if req.countdown_s > 0.0 && req.countdown_s.is_finite() {
            req.countdown_s.clamp(1.0, 120.0)
        } else {
            15.0
        };
        Self {
            confirm_id: req.confirm_id.clone(),
            cmd_id: req.cmd_id.clone().unwrap_or_default(),
            summary: req.summary.clone(),
            timeout: Duration::from_secs_f64(secs),
            shown_at,
            reply_tx,
        }
    }

    pub fn remaining(&self, now: Instant) -> Duration {
        self.timeout
            .saturating_sub(now.saturating_duration_since(self.shown_at))
    }

    pub fn is_expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.shown_at) >= self.timeout
    }

    pub fn is_armed(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.shown_at) >= ARM_DELAY
    }

    fn resolve(mut self, approved: bool) {
        if let Some(tx) = self.reply_tx.take() {
            let _ = tx.send(approved);
        }
    }
}

/// Layout for the Confirmation Pill buttons.
pub struct PillLayout {
    pub cancel_btn: Rect,
    pub approve_btn: Rect,
}

impl PillLayout {
    pub const fn standard() -> Self {
        Self {
            cancel_btn: Rect::new(260, 66, 90, 26),
            approve_btn: Rect::new(358, 66, 86, 26),
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<PillHit> {
        if self.cancel_btn.contains(x, y) {
            return Some(PillHit::Cancel);
        }
        if self.approve_btn.contains(x, y) {
            return Some(PillHit::Approve);
        }
        None
    }
}

/// Pure state machine driving the Confirmation Pill.
#[derive(Debug, Default)]
pub struct ConfirmPillState {
    current: Option<PendingConfirm>,
}

impl ConfirmPillState {
    pub fn is_active(&self) -> bool {
        self.current.is_some()
    }

    pub fn current(&self) -> Option<&PendingConfirm> {
        self.current.as_ref()
    }

    /// Show a new confirmation request. If an older one was somehow still open,
    /// deny the old one fail-closed first.
    pub fn show(&mut self, pending: PendingConfirm) {
        if let Some(old) = self.current.take() {
            old.resolve(false);
        }
        self.current = Some(pending);
    }

    /// Cap a confirmation timeout to the user's configured countdown preference
    /// (clamped to 1..=120 s) so timeouts honor Settings > Safety.
    pub fn apply_countdown_cap(pending: &mut PendingConfirm, max_secs: u8) {
        if max_secs > 0 {
            let cap = Duration::from_secs(u64::from(max_secs.clamp(1, 120)));
            if pending.timeout > cap {
                pending.timeout = cap;
            }
        }
    }

    /// Tick countdown timer; auto-denies when expired.
    pub fn tick(&mut self, now: Instant) -> Option<ConfirmOutcome> {
        if self.current.as_ref().is_some_and(|p| p.is_expired(now)) {
            if let Some(p) = self.current.take() {
                p.resolve(false);
            }
            return Some(ConfirmOutcome::TimedOut);
        }
        None
    }

    /// Handle a pointer click at pill-local coordinates `(x, y)`.
    pub fn click(&mut self, x: i32, y: i32, now: Instant) -> Option<ConfirmOutcome> {
        let hit = PillLayout::standard().hit_test(x, y)?;
        match hit {
            PillHit::Cancel => self.deny(),
            PillHit::Approve => {
                if self.current.as_ref().is_some_and(|p| p.is_armed(now)) {
                    if let Some(p) = self.current.take() {
                        p.resolve(true);
                    }
                    Some(ConfirmOutcome::Approved)
                } else {
                    // Still within anti-accidental-click arming window.
                    None
                }
            }
        }
    }

    /// Cancel/deny immediately (e.g. Esc key, Stop button, or Cancel button).
    pub fn deny(&mut self) -> Option<ConfirmOutcome> {
        let pending = self.current.take()?;
        pending.resolve(false);
        Some(ConfirmOutcome::Denied)
    }

    /// Resolve the active confirmation from an external native UI (e.g. GTK3 dialog),
    /// still enforcing the anti-accidental-click arming delay on approval.
    pub fn resolve_explicit(&mut self, approved: bool, now: Instant) -> Option<ConfirmOutcome> {
        if !approved {
            return self.deny();
        }
        if self.current.as_ref().is_some_and(|p| p.is_armed(now)) {
            if let Some(p) = self.current.take() {
                p.resolve(true);
            }
            Some(ConfirmOutcome::Approved)
        } else {
            None
        }
    }
}

/// Render the Confirmation Pill onto `surface` (`PILL_W × PILL_H`).
pub fn render_confirm_pill(surface: &mut Surface, pending: &PendingConfirm, now: Instant) {
    let layout = PillLayout::standard();
    surface.clear(24, 24, 34);
    surface.stroke_rect(Rect::new(0, 0, PILL_W as i32, PILL_H as i32), 245, 158, 11);

    let secs = pending.remaining(now).as_secs_f64().ceil() as u64;
    let header = format!("CONFIRM ACTION ({secs}S)");
    surface.draw_text(14, 12, &header, 1, (251, 191, 36));

    let summary: String = pending.summary.chars().take(68).collect();
    surface.draw_text(14, 30, &summary, 1, (248, 250, 252));

    if !pending.cmd_id.is_empty() {
        let detail = format!("Command {}", pending.cmd_id);
        surface.draw_text(14, 46, &detail, 1, (148, 163, 184));
    }

    surface.draw_text(14, 75, "ESC CANCELS", 1, (148, 163, 184));

    surface.fill_rect(layout.cancel_btn, 71, 85, 105);
    surface.draw_text(
        layout.cancel_btn.x + 22,
        layout.cancel_btn.y + 9,
        "CANCEL",
        1,
        (248, 250, 252),
    );

    let armed = pending.is_armed(now);
    let (r, g, b) = if armed { (22, 163, 74) } else { (55, 65, 81) };
    surface.fill_rect(layout.approve_btn, r, g, b);
    surface.draw_text(
        layout.approve_btn.x + 28,
        layout.approve_btn.y + 9,
        "NOW",
        1,
        (255, 255, 255),
    );
}

/// Channel bridge connecting `Client::set_confirm_handler` (worker thread) to
/// the UI event loop's [`ConfirmPillState`].
#[derive(Clone)]
pub struct ConfirmBridge {
    tx: Sender<PendingConfirm>,
}

impl ConfirmBridge {
    pub fn new() -> (Self, Receiver<PendingConfirm>) {
        let (tx, rx) = mpsc::channel();
        (Self { tx }, rx)
    }

    /// Build a `ConfirmHandler` closure for `RunHooks::confirm_handler`.
    /// Fails closed (`false`) if the UI loop closes or times out.
    pub fn handler(&self) -> ConfirmHandler {
        let tx = self.tx.clone();
        Box::new(move |req: &ConfirmRequest| {
            let (reply_tx, reply_rx) = mpsc::channel();
            let pending = PendingConfirm::from_request(req, Instant::now(), Some(reply_tx));
            let wait = pending.timeout + Duration::from_secs(1);
            if tx.send(pending).is_err() {
                return false;
            }
            reply_rx.recv_timeout(wait).unwrap_or(false)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_req(countdown_s: f64) -> ConfirmRequest {
        ConfirmRequest {
            confirm_id: "cf_1".into(),
            cmd_id: Some("c_1".into()),
            summary: "Send email to team".into(),
            countdown_s,
        }
    }

    #[test]
    fn confirm_pill_blocks_premature_approve_then_approves_after_arm_delay() {
        let start = Instant::now();
        let (tx, rx) = mpsc::channel();
        let mut pill = ConfirmPillState::default();
        pill.show(PendingConfirm::from_request(&sample_req(10.0), start, Some(tx)));

        // Clicking NOW at t+50ms is ignored (anti-accidental-click guard).
        assert_eq!(pill.click(380, 75, start + Duration::from_millis(50)), None);
        assert!(pill.is_active());

        // Clicking NOW after ARM_DELAY approves cleanly.
        assert_eq!(
            pill.click(380, 75, start + ARM_DELAY + Duration::from_millis(10)),
            Some(ConfirmOutcome::Approved)
        );
        assert!(!pill.is_active());
        assert!(rx.recv().unwrap());
    }

    #[test]
    fn confirm_pill_auto_denies_on_timeout_and_esc() {
        let start = Instant::now();
        let (tx1, rx1) = mpsc::channel();
        let mut pill = ConfirmPillState::default();
        pill.show(PendingConfirm::from_request(&sample_req(5.0), start, Some(tx1)));
        assert_eq!(pill.tick(start + Duration::from_secs(4)), None);
        assert_eq!(
            pill.tick(start + Duration::from_secs(6)),
            Some(ConfirmOutcome::TimedOut)
        );
        assert!(!rx1.recv().unwrap());

        let (tx2, rx2) = mpsc::channel();
        pill.show(PendingConfirm::from_request(&sample_req(10.0), start, Some(tx2)));
        assert_eq!(pill.deny(), Some(ConfirmOutcome::Denied));
        assert!(!rx2.recv().unwrap());
    }

    #[test]
    fn confirm_bridge_round_trips_handler_and_fails_closed_when_dropped() {
        let (bridge, rx) = ConfirmBridge::new();
        let bridge_worker = bridge.clone();
        let handle = std::thread::spawn(move || {
            let mut handler = bridge_worker.handler();
            handler(&sample_req(5.0))
        });

        let pending = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        let mut pill = ConfirmPillState::default();
        let shown = pending.shown_at;
        pill.show(pending);
        assert_eq!(
            pill.click(280, 75, shown + Duration::from_millis(10)),
            Some(ConfirmOutcome::Denied)
        );
        assert!(!handle.join().unwrap());

        // Dropped receiver fails closed immediately.
        drop(rx);
        let mut handler2 = bridge.handler();
        assert!(!handler2(&sample_req(5.0)));
    }
}
