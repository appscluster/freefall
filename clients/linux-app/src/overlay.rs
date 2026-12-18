//! Floating Companion status pill and Confirmation Pill overlay host.
//!
//! On X11 (and XWayland): uses an `override_redirect` always-on-top window with
//! the X11 `Shape` extension (`SK::INPUT`):
//! - While showing the Companion status pill only, the `SK::INPUT` region is
//!   EMPTY so every pointer click passes straight through to windows underneath
//!   and focus is never stolen.
//! - While a Confirmation Pill (`confirm.request`) is active, the `SK::INPUT`
//!   region covers only the pill's Cancel/Now surface without ever calling
//!   `set_input_focus`.

use std::time::Instant;

use crate::confirm_ui::{ConfirmPillState, PILL_H, PILL_W, render_confirm_pill};
use crate::state::{AppStatus, SharingIndicator};
use crate::ui::{Rect, Surface};

pub const COMPANION_W: u16 = 300;
pub const COMPANION_H: u16 = 38;

/// Visual theme for each Companion state.
pub fn companion_accent(status: &AppStatus) -> (u8, u8, u8) {
    match status {
        AppStatus::Idle => (100, 116, 139),
        AppStatus::Listening => (56, 189, 248),
        AppStatus::Thinking => (129, 140, 248),
        AppStatus::Working(_) => (34, 197, 94),
        AppStatus::Paused(_) => (245, 158, 11),
        AppStatus::Error(_) => (239, 68, 68),
        AppStatus::Done(_) => (16, 185, 129),
    }
}

/// Whether the floating companion overlay should be visible on screen.
pub fn should_show_companion(status: &AppStatus, confirm_active: bool) -> bool {
    confirm_active || !matches!(status, AppStatus::Idle)
}

/// Render the non-interactive Companion status pill onto `surface` (`COMPANION_W × COMPANION_H`).
pub fn render_companion_pill(surface: &mut Surface, status: &AppStatus, indicator: &SharingIndicator) {
    let (ar, ag, ab) = companion_accent(status);
    surface.clear(18, 22, 31);
    surface.stroke_rect(Rect::new(0, 0, COMPANION_W as i32, COMPANION_H as i32), ar, ag, ab);
    // Live colored status indicator square.
    surface.fill_rect(Rect::new(12, 13, 12, 12), ar, ag, ab);
    let label = match status.detail() {
        Some(d) => format!("{}: {d}", status.label()),
        None => format!("{} - {}", status.label(), indicator.badge_text()),
    };
    let clipped: String = label.chars().take(42).collect();
    surface.draw_text(32, 15, &clipped, 1, (241, 245, 249));
}

#[cfg(target_os = "linux")]
mod x11_overlay {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::shape::{self, SK, SO};
    use x11rb::protocol::xproto::{
        ClipOrdering, ConfigureWindowAux, ConnectionExt, CreateGCAux, CreateWindowAux, EventMask, ImageFormat,
        Rectangle, StackMode, WindowClass,
    };
    use x11rb::rust_connection::RustConnection;

    use super::{
        COMPANION_H, COMPANION_W, Instant, PILL_H, PILL_W, render_companion_pill, render_confirm_pill,
        should_show_companion,
    };
    use crate::confirm_ui::ConfirmPillState;
    use crate::state::{AppStatus, SharingIndicator};
    use crate::ui::Surface;

    /// Click coordinate in overlay-local pixels (only emitted while Confirm Pill is interactive).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct OverlayClick {
        pub x: i32,
        pub y: i32,
    }

    pub struct X11Overlay {
        conn: RustConnection,
        win: u32,
        gc: u32,
        depth: u8,
        screen_w: u16,
        mapped: bool,
        interactive: bool,
        cur_w: u16,
        cur_h: u16,
        surface: Surface,
    }

    impl X11Overlay {
        pub fn create() -> Result<Self, String> {
            let (conn, screen_num) =
                RustConnection::connect(None).map_err(|e| format!("X11 overlay connect failed: {e}"))?;
            let screen = &conn.setup().roots[screen_num];
            let root = screen.root;
            let depth = screen.root_depth;
            let visual = screen.root_visual;
            let screen_w = screen.width_in_pixels;

            let win = conn.generate_id().map_err(|e| format!("overlay id failed: {e}"))?;
            let gc = conn.generate_id().map_err(|e| format!("overlay gc failed: {e}"))?;
            let x = (screen_w.saturating_sub(COMPANION_W) / 2) as i16;
            let aux = CreateWindowAux::new()
                .override_redirect(1)
                .background_pixel(0x0012_161F)
                .event_mask(EventMask::EXPOSURE | EventMask::BUTTON_PRESS);
            conn.create_window(
                depth,
                win,
                root,
                x,
                16,
                COMPANION_W,
                COMPANION_H,
                0,
                WindowClass::INPUT_OUTPUT,
                visual,
                &aux,
            )
            .map_err(|e| format!("overlay create_window failed: {e}"))?;
            conn.create_gc(gc, win, &CreateGCAux::new())
                .map_err(|e| format!("overlay create_gc failed: {e}"))?;

            let mut overlay = Self {
                conn,
                win,
                gc,
                depth,
                screen_w,
                mapped: false,
                interactive: false,
                cur_w: COMPANION_W,
                cur_h: COMPANION_H,
                surface: Surface::new(PILL_W as usize, PILL_H as usize),
            };
            overlay.apply_input_passthrough(false);
            Ok(overlay)
        }

        /// Update input shape: empty `SK::INPUT` when non-interactive (true
        /// click-through), full pill rect when a confirmation needs a click.
        fn apply_input_passthrough(&mut self, interactive: bool) {
            self.interactive = interactive;
            let rects: Vec<Rectangle> = if interactive {
                vec![Rectangle {
                    x: 0,
                    y: 0,
                    width: self.cur_w,
                    height: self.cur_h,
                }]
            } else {
                Vec::new()
            };
            let _ = shape::rectangles(
                &self.conn,
                SO::SET,
                SK::INPUT,
                ClipOrdering::UNSORTED,
                self.win,
                0,
                0,
                &rects,
            );
            let _ = self.conn.flush();
        }

        pub fn sync(
            &mut self,
            status: &AppStatus,
            indicator: &SharingIndicator,
            confirm: &ConfirmPillState,
            now: Instant,
        ) {
            let confirm_active = confirm.is_active();
            if !should_show_companion(status, confirm_active) {
                if self.mapped {
                    let _ = self.conn.unmap_window(self.win);
                    let _ = self.conn.flush();
                    self.mapped = false;
                }
                return;
            }

            let (w, h) = if confirm_active {
                (PILL_W, PILL_H)
            } else {
                (COMPANION_W, COMPANION_H)
            };
            if w != self.cur_w || h != self.cur_h || self.interactive != confirm_active {
                self.cur_w = w;
                self.cur_h = h;
                let x = (self.screen_w.saturating_sub(w) / 2) as i32;
                let cfg = ConfigureWindowAux::new()
                    .x(x)
                    .y(16)
                    .width(u32::from(w))
                    .height(u32::from(h))
                    .stack_mode(StackMode::ABOVE);
                let _ = self.conn.configure_window(self.win, &cfg);
                self.surface = Surface::new(w as usize, h as usize);
                self.apply_input_passthrough(confirm_active);
            }

            if !self.mapped {
                let _ = self.conn.map_window(self.win);
                self.mapped = true;
            }

            if let Some(pending) = confirm.current() {
                render_confirm_pill(&mut self.surface, pending, now);
            } else {
                render_companion_pill(&mut self.surface, status, indicator);
            }

            let _ = self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                self.win,
                self.gc,
                w,
                h,
                0,
                0,
                0,
                self.depth,
                &self.surface.bgra,
            );
            let _ = self.conn.flush();
        }

        pub fn poll_clicks(&mut self) -> Vec<OverlayClick> {
            let mut out = Vec::new();
            while let Ok(Some(ev)) = self.conn.poll_for_event() {
                if let Event::ButtonPress(b) = ev
                    && b.detail == 1
                    && self.interactive
                {
                    out.push(OverlayClick {
                        x: b.event_x as i32,
                        y: b.event_y as i32,
                    });
                }
            }
            out
        }
    }
}

/// Platform overlay host handle (gracefully degrades if no X11/XWayland server).
pub struct OverlayHost {
    #[cfg(target_os = "linux")]
    inner: Option<x11_overlay::X11Overlay>,
}

impl OverlayHost {
    pub fn try_create() -> Self {
        #[cfg(target_os = "linux")]
        {
            Self {
                inner: x11_overlay::X11Overlay::create().ok(),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            Self {}
        }
    }

    pub fn sync(&mut self, status: &AppStatus, indicator: &SharingIndicator, confirm: &ConfirmPillState, now: Instant) {
        #[cfg(target_os = "linux")]
        if let Some(ov) = &mut self.inner {
            ov.sync(status, indicator, confirm, now);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (status, indicator, confirm, now);
    }

    pub fn poll_clicks(&mut self) -> Vec<(i32, i32)> {
        #[cfg(target_os = "linux")]
        {
            self.inner
                .as_mut()
                .map(|ov| ov.poll_clicks().into_iter().map(|c| (c.x, c.y)).collect())
                .unwrap_or_default()
        }
        #[cfg(not(target_os = "linux"))]
        {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companion_visibility_and_rendering_follow_session_states() {
        assert!(!should_show_companion(&AppStatus::Idle, false));
        assert!(should_show_companion(&AppStatus::Idle, true));
        assert!(should_show_companion(&AppStatus::Listening, false));
        assert!(should_show_companion(&AppStatus::Working("step".into()), false));
        assert!(should_show_companion(&AppStatus::Paused("confirm".into()), false));
        assert!(should_show_companion(&AppStatus::Error("oops".into()), false));
        assert!(should_show_companion(&AppStatus::Done("ok".into()), false));

        let ind = SharingIndicator {
            active: true,
            provider: "Local".into(),
            private_app: None,
        };
        let mut s = Surface::new(COMPANION_W as usize, COMPANION_H as usize);
        render_companion_pill(&mut s, &AppStatus::Working("scrolling".into()), &ind);
        assert!(s.bgra.chunks_exact(4).all(|px| px[3] == 255));
        // Status indicator dot at (16, 16) carries Working emerald green.
        let idx = (16 * (COMPANION_W as usize) + 16) * 4;
        assert_eq!((s.bgra[idx + 2], s.bgra[idx + 1], s.bgra[idx]), (34, 197, 94));
    }
}
