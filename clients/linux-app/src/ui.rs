//! Pure-Rust Quick-Ask popover UI model, software pixel renderer (24-bit BGRA),
//! and X11 window host (`x11rb`). Zero GTK/Qt C dependencies.

use freefall_protocol::Mode;

use crate::state::AppController;

pub const POPOVER_W: u16 = 440;
pub const POPOVER_H: u16 = 340;

/// Simple integer rectangle in popover pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

/// Interactive click target inside the Quick-Ask popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Mode(Mode),
    InputBox,
    SubmitOrStop,
    Close,
}

/// Layout geometry for the Quick-Ask popover (pure, hit-tested in unit tests).
pub struct PopoverLayout {
    pub mode_pills: [(Mode, Rect); 4],
    pub input_box: Rect,
    pub action_btn: Rect,
    pub close_btn: Rect,
}

impl PopoverLayout {
    pub const fn standard() -> Self {
        Self {
            mode_pills: [
                (Mode::DryRun, Rect::new(16, 56, 94, 28)),
                (Mode::Background, Rect::new(118, 56, 108, 28)),
                (Mode::Drive, Rect::new(234, 56, 86, 28)),
                (Mode::Guide, Rect::new(328, 56, 96, 28)),
            ],
            input_box: Rect::new(16, 98, 316, 36),
            action_btn: Rect::new(340, 98, 84, 36),
            close_btn: Rect::new(404, 12, 24, 24),
        }
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<HitTarget> {
        if self.close_btn.contains(x, y) {
            return Some(HitTarget::Close);
        }
        for (mode, rect) in &self.mode_pills {
            if rect.contains(x, y) {
                return Some(HitTarget::Mode(*mode));
            }
        }
        if self.input_box.contains(x, y) {
            return Some(HitTarget::InputBox);
        }
        if self.action_btn.contains(x, y) {
            return Some(HitTarget::SubmitOrStop);
        }
        None
    }
}

/// Editable Quick-Ask input state (separated from X11 so keyboard handling is unit-tested).
#[derive(Debug, Clone, Default)]
pub struct PopoverModel {
    pub prompt: String,
    pub feedback: Option<String>,
    pub visible: bool,
}

impl PopoverModel {
    pub fn push_char(&mut self, ch: char) {
        if !ch.is_control() && self.prompt.chars().count() < 240 {
            self.prompt.push(ch);
            self.feedback = None;
        }
    }

    pub fn backspace(&mut self) {
        self.prompt.pop();
    }

    pub fn take_prompt(&mut self) -> String {
        std::mem::take(&mut self.prompt)
    }
}

/// Software BGRA pixel surface used for rendering the popover (and later overlays).
pub struct Surface {
    pub width: usize,
    pub height: usize,
    /// Little-endian BGRA pixels (`ZPixmap` 24/32-bit X11 layout).
    pub bgra: Vec<u8>,
}

impl Surface {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            bgra: vec![0; width * height * 4],
        }
    }

    pub fn clear(&mut self, r: u8, g: u8, b: u8) {
        for px in self.bgra.chunks_exact_mut(4) {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
        }
    }

    pub fn fill_rect(&mut self, rect: Rect, r: u8, g: u8, b: u8) {
        let x0 = rect.x.max(0) as usize;
        let y0 = rect.y.max(0) as usize;
        let x1 = (rect.x + rect.w).min(self.width as i32).max(0) as usize;
        let y1 = (rect.y + rect.h).min(self.height as i32).max(0) as usize;
        for y in y0..y1 {
            let row = y * self.width * 4;
            for x in x0..x1 {
                let idx = row + x * 4;
                self.bgra[idx] = b;
                self.bgra[idx + 1] = g;
                self.bgra[idx + 2] = r;
                self.bgra[idx + 3] = 255;
            }
        }
    }

    pub fn stroke_rect(&mut self, rect: Rect, r: u8, g: u8, b: u8) {
        self.fill_rect(Rect::new(rect.x, rect.y, rect.w, 1), r, g, b);
        self.fill_rect(Rect::new(rect.x, rect.y + rect.h - 1, rect.w, 1), r, g, b);
        self.fill_rect(Rect::new(rect.x, rect.y, 1, rect.h), r, g, b);
        self.fill_rect(Rect::new(rect.x + rect.w - 1, rect.y, 1, rect.h), r, g, b);
    }

    /// Render ASCII text using the built-in 5×7 bitmap font (scaled by `scale`).
    pub fn draw_text(&mut self, x: i32, y: i32, text: &str, scale: i32, rgb: (u8, u8, u8)) {
        let (r, g, b) = rgb;
        let step = 6 * scale;
        for (i, ch) in text.chars().enumerate() {
            let gx = x + (i as i32) * step;
            if gx >= self.width as i32 {
                break;
            }
            let glyph = glyph_5x7(ch);
            for (row_idx, bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits >> (4 - col)) & 1 == 1 {
                        self.fill_rect(
                            Rect::new(gx + col * scale, y + (row_idx as i32) * scale, scale, scale),
                            r,
                            g,
                            b,
                        );
                    }
                }
            }
        }
    }
}

/// Render the Quick-Ask popover UI into `surface`.
pub fn render_popover(surface: &mut Surface, ctrl: &AppController, model: &PopoverModel) {
    let layout = PopoverLayout::standard();
    // Dark slate background + crisp border.
    surface.clear(18, 22, 31);
    surface.stroke_rect(Rect::new(0, 0, POPOVER_W as i32, POPOVER_H as i32), 51, 65, 85);

    // Header bar.
    surface.fill_rect(Rect::new(1, 1, POPOVER_W as i32 - 2, 42), 26, 32, 44);
    surface.draw_text(16, 15, "FREEFALL", 2, (241, 245, 249));

    let badge = ctrl.indicator().badge_text();
    let badge_rect = Rect::new(140, 12, 250, 22);
    let (br, bg, bb) = if ctrl.status.is_active() {
        (22, 101, 52)
    } else {
        (38, 47, 64)
    };
    surface.fill_rect(badge_rect, br, bg, bb);
    surface.draw_text(148, 19, &truncate_chars(&badge, 38), 1, (226, 232, 240));

    // Close button.
    surface.fill_rect(layout.close_btn, 51, 65, 85);
    surface.draw_text(layout.close_btn.x + 8, layout.close_btn.y + 8, "X", 1, (226, 232, 240));

    // Mode selector pills.
    for (mode, rect) in &layout.mode_pills {
        let selected = ctrl.mode == *mode;
        let disabled = ctrl.status.is_active() || (*mode == Mode::Drive && !ctrl.drive_consent);
        let (r, g, b) = if selected {
            (37, 99, 235)
        } else if disabled {
            (28, 34, 46)
        } else {
            (38, 47, 64)
        };
        surface.fill_rect(*rect, r, g, b);
        surface.stroke_rect(*rect, 71, 85, 105);
        let label = match mode {
            Mode::DryRun => "Dry-run",
            Mode::Background => "Background",
            Mode::Drive => "Drive",
            Mode::Guide => "Guide",
        };
        let fg = if disabled && !selected { 100 } else { 241 };
        surface.draw_text(rect.x + 8, rect.y + 10, label, 1, (fg, fg, fg));
    }

    // Quick-ask input box.
    surface.fill_rect(layout.input_box, 12, 15, 22);
    surface.stroke_rect(layout.input_box, 96, 165, 250);
    let display_text = if model.prompt.is_empty() {
        "Ask Freefall to do something..."
    } else {
        model.prompt.as_str()
    };
    let text_rgb = if model.prompt.is_empty() {
        (120, 134, 156)
    } else {
        (248, 250, 252)
    };
    let shown = tail_chars(display_text, 48);
    surface.draw_text(layout.input_box.x + 8, layout.input_box.y + 14, &shown, 1, text_rgb);

    // Run / Stop button.
    let active = ctrl.status.is_active();
    let (ar, ag, ab) = if active { (220, 38, 38) } else { (34, 197, 94) };
    surface.fill_rect(layout.action_btn, ar, ag, ab);
    let btn_label = if active { "STOP" } else { "RUN" };
    surface.draw_text(
        layout.action_btn.x + 22,
        layout.action_btn.y + 14,
        btn_label,
        1,
        (255, 255, 255),
    );

    // Status line + feedback.
    let status_line = match &model.feedback {
        Some(msg) => format!("Note: {msg}"),
        None => match ctrl.status.detail() {
            Some(d) => format!("{}: {d}", ctrl.status.label()),
            None => format!("Status: {}", ctrl.status.label()),
        },
    };
    surface.draw_text(16, 148, &truncate_chars(&status_line, 66), 1, (148, 163, 184));

    // Step log box.
    let log_rect = Rect::new(16, 168, POPOVER_W as i32 - 32, 136);
    surface.fill_rect(log_rect, 12, 15, 22);
    surface.stroke_rect(log_rect, 51, 65, 85);
    let visible_steps = ctrl.steps.iter().rev().take(8).rev();
    for (i, line) in visible_steps.enumerate() {
        surface.draw_text(
            log_rect.x + 8,
            log_rect.y + 10 + (i as i32) * 15,
            &truncate_chars(line, 64),
            1,
            (203, 213, 225),
        );
    }

    // Footer hint.
    surface.draw_text(
        16,
        316,
        "Esc twice stops everything  |  Enter runs task",
        1,
        (100, 116, 139),
    );
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max && max >= 3 {
        out.truncate(out.char_indices().nth(max - 3).map(|(i, _)| i).unwrap_or(out.len()));
        out.push_str("...");
    }
    out
}

fn tail_chars(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        s.to_string()
    } else {
        s.chars().skip(count - max).collect()
    }
}

/// Compact 5×7 uppercase+lowercase+symbol bitmap font (printable ASCII).
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '|' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '→' | '>' => [0x00, 0x04, 0x02, 0x1F, 0x02, 0x04, 0x00],
        ' ' => [0x00; 7],
        _ => [0x0E, 0x11, 0x02, 0x04, 0x00, 0x04, 0x00],
    }
}

/// X11 window host for the Quick-Ask popover (works on X11 & XWayland).
#[cfg(target_os = "linux")]
pub mod x11_window {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt, CreateGCAux, CreateWindowAux, EventMask, ImageFormat, KeyButMask, PropMode,
        WindowClass,
    };
    use x11rb::rust_connection::RustConnection;

    use super::{HitTarget, POPOVER_H, POPOVER_W, PopoverLayout, PopoverModel, Surface, render_popover};
    use crate::state::AppController;

    /// High-level UI events polled from the X11 popover window.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum WindowEvent {
        Click(HitTarget),
        Char(char),
        Backspace,
        Enter,
        Escape,
        CloseRequested,
    }

    pub struct X11Popover {
        conn: RustConnection,
        win: u32,
        gc: u32,
        depth: u8,
        wm_delete: u32,
        min_keycode: u8,
        keysyms_per_keycode: usize,
        keysyms: Vec<u32>,
        surface: Surface,
        mapped: bool,
    }

    impl X11Popover {
        pub fn create() -> Result<Self, String> {
            let (conn, screen_num) =
                RustConnection::connect(None).map_err(|e| format!("X11 popover connect failed: {e}"))?;
            let screen = &conn.setup().roots[screen_num];
            let root = screen.root;
            let root_depth = screen.root_depth;
            let root_visual = screen.root_visual;
            let screen_w = screen.width_in_pixels;
            let win = conn.generate_id().map_err(|e| format!("X11 id failed: {e}"))?;
            let gc = conn.generate_id().map_err(|e| format!("X11 gc id failed: {e}"))?;

            let x = (screen_w.saturating_sub(POPOVER_W) / 2) as i16;
            let y = 64i16;
            let aux = CreateWindowAux::new().background_pixel(0x0012_161F).event_mask(
                EventMask::EXPOSURE | EventMask::BUTTON_PRESS | EventMask::KEY_PRESS | EventMask::STRUCTURE_NOTIFY,
            );
            conn.create_window(
                root_depth,
                win,
                root,
                x,
                y,
                POPOVER_W,
                POPOVER_H,
                1,
                WindowClass::INPUT_OUTPUT,
                root_visual,
                &aux,
            )
            .map_err(|e| format!("create_window failed: {e}"))?;

            conn.create_gc(gc, win, &CreateGCAux::new())
                .map_err(|e| format!("create_gc failed: {e}"))?;

            // Title + WM_DELETE_WINDOW protocol so closing hides instead of killing X11.
            let _ = conn.change_property(
                PropMode::REPLACE,
                win,
                AtomEnum::WM_NAME,
                AtomEnum::STRING,
                8,
                b"Freefall".len() as u32,
                b"Freefall",
            );
            let wm_protocols = intern(&conn, b"WM_PROTOCOLS");
            let wm_delete = intern(&conn, b"WM_DELETE_WINDOW");
            if let (Some(proto), Some(del)) = (wm_protocols, wm_delete) {
                let bytes = del.to_ne_bytes();
                let _ = conn.change_property(PropMode::REPLACE, win, proto, AtomEnum::ATOM, 32, 1, &bytes);
            }

            let min_kc = conn.setup().min_keycode;
            let max_kc = conn.setup().max_keycode;
            let count = max_kc.saturating_sub(min_kc).saturating_add(1);
            let mapping = conn
                .get_keyboard_mapping(min_kc, count)
                .map_err(|e| format!("keyboard mapping failed: {e}"))?
                .reply()
                .map_err(|e| format!("keyboard mapping reply failed: {e}"))?;
            let _ = conn.flush();

            Ok(Self {
                conn,
                win,
                gc,
                depth: root_depth,
                wm_delete: wm_delete.unwrap_or(0),
                min_keycode: min_kc,
                keysyms_per_keycode: mapping.keysyms_per_keycode as usize,
                keysyms: mapping.keysyms,
                surface: Surface::new(POPOVER_W as usize, POPOVER_H as usize),
                mapped: false,
            })
        }

        pub fn set_visible(&mut self, visible: bool) {
            if visible && !self.mapped {
                let _ = self.conn.map_window(self.win);
                let _ = self.conn.flush();
                self.mapped = true;
            } else if !visible && self.mapped {
                let _ = self.conn.unmap_window(self.win);
                let _ = self.conn.flush();
                self.mapped = false;
            }
        }

        pub fn is_visible(&self) -> bool {
            self.mapped
        }

        pub fn redraw(&mut self, ctrl: &AppController, model: &PopoverModel) {
            if !self.mapped {
                return;
            }
            render_popover(&mut self.surface, ctrl, model);
            let _ = self.conn.put_image(
                ImageFormat::Z_PIXMAP,
                self.win,
                self.gc,
                POPOVER_W,
                POPOVER_H,
                0,
                0,
                0,
                self.depth,
                &self.surface.bgra,
            );
            let _ = self.conn.flush();
        }

        pub fn poll_events(&mut self) -> Vec<WindowEvent> {
            let mut out = Vec::new();
            let layout = PopoverLayout::standard();
            while let Ok(Some(ev)) = self.conn.poll_for_event() {
                match ev {
                    Event::ButtonPress(b) if b.detail == 1 => {
                        if let Some(hit) = layout.hit_test(b.event_x as i32, b.event_y as i32) {
                            out.push(WindowEvent::Click(hit));
                        }
                    }
                    Event::KeyPress(k) => {
                        let shifted = k.state.contains(KeyButMask::SHIFT);
                        if let Some(sym) = self.keycode_to_keysym(k.detail, shifted) {
                            match sym {
                                0xFF08 => out.push(WindowEvent::Backspace),
                                0xFF0D | 0xFF8D => out.push(WindowEvent::Enter),
                                0xFF1B => out.push(WindowEvent::Escape),
                                0x0020..=0x007E => out.push(WindowEvent::Char(sym as u8 as char)),
                                _ => {}
                            }
                        }
                    }
                    Event::ClientMessage(cm) if cm.data.as_data32()[0] == self.wm_delete => {
                        out.push(WindowEvent::CloseRequested);
                    }
                    _ => {}
                }
            }
            out
        }

        fn keycode_to_keysym(&self, keycode: u8, shifted: bool) -> Option<u32> {
            if keycode < self.min_keycode || self.keysyms_per_keycode == 0 {
                return None;
            }
            let base = (keycode - self.min_keycode) as usize * self.keysyms_per_keycode;
            let idx = if shifted && self.keysyms_per_keycode > 1 {
                base + 1
            } else {
                base
            };
            let sym = *self.keysyms.get(idx)?;
            if sym == 0 && shifted {
                self.keysyms.get(base).copied().filter(|&s| s != 0)
            } else if sym == 0 {
                None
            } else {
                Some(sym)
            }
        }
    }

    fn intern(conn: &RustConnection, name: &[u8]) -> Option<u32> {
        conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popover_layout_hit_tests_modes_input_and_action_button() {
        let layout = PopoverLayout::standard();
        assert_eq!(layout.hit_test(30, 65), Some(HitTarget::Mode(Mode::DryRun)));
        assert_eq!(layout.hit_test(140, 65), Some(HitTarget::Mode(Mode::Background)));
        assert_eq!(layout.hit_test(250, 65), Some(HitTarget::Mode(Mode::Drive)));
        assert_eq!(layout.hit_test(350, 65), Some(HitTarget::Mode(Mode::Guide)));
        assert_eq!(layout.hit_test(100, 110), Some(HitTarget::InputBox));
        assert_eq!(layout.hit_test(360, 110), Some(HitTarget::SubmitOrStop));
        assert_eq!(layout.hit_test(410, 20), Some(HitTarget::Close));
        assert_eq!(layout.hit_test(5, 5), None);
    }

    #[test]
    fn popover_model_edits_and_renders_clean_surface() {
        let mut model = PopoverModel::default();
        for c in "scroll down".chars() {
            model.push_char(c);
        }
        model.backspace();
        model.push_char('n');
        assert_eq!(model.prompt, "scroll down");

        let ctrl = AppController::new("Local");
        let mut surface = Surface::new(POPOVER_W as usize, POPOVER_H as usize);
        render_popover(&mut surface, &ctrl, &model);
        assert_eq!(surface.bgra.len(), (POPOVER_W as usize) * (POPOVER_H as usize) * 4);
        // Header text & dark background rendered (non-zero alpha everywhere).
        assert!(surface.bgra.chunks_exact(4).all(|px| px[3] == 255));
    }
}
