//! Guide-mode on-screen drawing engine implementing `x-draw` from
//! `protocol/freefall-protocol.v1.json`.
//!
//! Enforces every client-side safety & UX rule from the spec:
//! - At most `MAX_DRAWINGS` (24) active drawings (oldest non-kept fades first)
//!   and `MAX_KEPT` (8) kept drawings (`Err("draw_limit")`).
//! - Never draws over a password field (`ROLE_PASSWORD_TEXT` extents from
//!   AT-SPI): refuses with `Err("draw_secure_field")`.
//! - Refuses with `Err("draw_paused")` while drawing is paused by the user.
//! - Single `Esc` clears every drawing and returns their `@id`s so the session
//!   emits `draw.event { kind: "cleared", by: "user" }`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freefall_client_core::runner::DrawHooks;

use crate::ui::{Rect, Surface};

pub const MAX_DRAWINGS: usize = 24;
pub const MAX_KEPT: usize = 8;
pub const DEFAULT_FADE: Duration = Duration::from_secs(6);

/// Concrete drawing primitive parsed from an `x-draw` command line.
#[derive(Debug, Clone, PartialEq)]
pub enum DrawShape {
    Box {
        rect: Rect,
        fill: bool,
        label: Option<String>,
    },
    Circle {
        cx: i32,
        cy: i32,
        r: i32,
        label: Option<String>,
    },
    Ellipse {
        rect: Rect,
        label: Option<String>,
    },
    Line {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    Arrow {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        straight: bool,
        label: Option<String>,
    },
    Stroke {
        points: Vec<(i32, i32)>,
        marker: bool,
    },
    Step {
        n: u32,
        x: i32,
        y: i32,
        label: Option<String>,
    },
    Label {
        x: i32,
        y: i32,
        text: String,
    },
    Card {
        x: i32,
        y: i32,
        text: String,
        answer: bool,
    },
}

impl DrawShape {
    /// Axis-aligned bounding rectangle in screen/frame coordinates, used for
    /// password-field overlap refusal (`draw_secure_field`) and erase-by-rect.
    pub fn bounds(&self) -> Rect {
        match self {
            DrawShape::Box { rect, .. } | DrawShape::Ellipse { rect, .. } => *rect,
            DrawShape::Circle { cx, cy, r, .. } => Rect::new(cx - r, cy - r, r * 2, r * 2),
            DrawShape::Line { x1, y1, x2, y2 } | DrawShape::Arrow { x1, y1, x2, y2, .. } => {
                let x0 = (*x1).min(*x2);
                let y0 = (*y1).min(*y2);
                Rect::new(x0, y0, (x1 - x2).abs().max(4), (y1 - y2).abs().max(4))
            }
            DrawShape::Stroke { points, .. } => {
                if points.is_empty() {
                    return Rect::new(0, 0, 0, 0);
                }
                let mut x0 = i32::MAX;
                let mut y0 = i32::MAX;
                let mut x1 = i32::MIN;
                let mut y1 = i32::MIN;
                for &(px, py) in points {
                    x0 = x0.min(px);
                    y0 = y0.min(py);
                    x1 = x1.max(px);
                    y1 = y1.max(py);
                }
                Rect::new(x0, y0, (x1 - x0).max(4), (y1 - y0).max(4))
            }
            DrawShape::Step { x, y, .. } => Rect::new(x - 14, y - 14, 28, 28),
            DrawShape::Label { x, y, text } => {
                let w = ((text.chars().count() as i32) * 6 + 12).clamp(40, 420);
                Rect::new(*x, *y, w, 20)
            }
            DrawShape::Card { x, y, text, answer } => {
                let lines = text.lines().count().clamp(1, 20) as i32;
                let w = if *answer { 420 } else { 300 };
                let h = (lines * 14 + 22).clamp(44, 340);
                Rect::new(*x, *y, w, h)
            }
        }
    }
}

/// One live drawing entry on the overlay board.
#[derive(Debug, Clone)]
pub struct DrawItem {
    pub id: Option<String>,
    pub shape: DrawShape,
    pub color: (u8, u8, u8),
    pub width: i32,
    pub keep: bool,
    pub created_at: Instant,
}

/// Parsed `x-draw` command (either adds a drawing, erases, or clears).
#[derive(Debug, Clone, PartialEq)]
pub enum DrawCommand {
    Add {
        id: Option<String>,
        shape: DrawShape,
        color: (u8, u8, u8),
        width: i32,
        keep: bool,
    },
    EraseId(String),
    EraseRect(Rect),
    Clear,
}

/// Parse an `x-draw` command line into a [`DrawCommand`].
pub fn parse_draw_line(raw: &str) -> Result<DrawCommand, String> {
    let line = raw.trim();
    if line.is_empty() {
        return Err("empty draw command".into());
    }
    let tokens = tokenize(line)?;
    if tokens.is_empty() {
        return Err("empty draw command".into());
    }
    let verb = tokens[0].to_ascii_lowercase();
    if verb == "clear" {
        return Ok(DrawCommand::Clear);
    }

    let mut id: Option<String> = None;
    let mut color: (u8, u8, u8) = (56, 189, 248); // default cyan/sky
    let mut width: i32 = 3;
    let mut keep = false;
    let mut straight = false;
    let mut positional: Vec<String> = Vec::new();
    let mut quoted: Option<String> = None;

    for tok in &tokens[1..] {
        if let Some(rest) = tok.strip_prefix('@') {
            if is_valid_id(rest) {
                id = Some(rest.to_string());
                continue;
            }
            return Err(format!("invalid draw @id: {tok}"));
        }
        if tok.eq_ignore_ascii_case("keep") {
            keep = true;
            continue;
        }
        if tok.eq_ignore_ascii_case("straight") {
            straight = true;
            continue;
        }
        if let Some(c) = tok.strip_prefix("color=") {
            color = parse_color(c)?;
            continue;
        }
        if let Some(w) = tok.strip_prefix("width=") {
            let parsed: i32 = w.parse().map_err(|_| format!("bad width: {w}"))?;
            width = parsed.clamp(1, 24);
            continue;
        }
        if tok.starts_with("icon=") || tok.starts_with("speed=") {
            continue;
        }
        if tok.starts_with('"') && tok.ends_with('"') && tok.len() >= 2 {
            quoted = Some(unescape(&tok[1..tok.len() - 1]));
            continue;
        }
        if let Some(named) = named_color(tok) {
            color = named;
            continue;
        }
        positional.push(tok.clone());
    }

    let nums = |start: usize, count: usize| -> Result<Vec<i32>, String> {
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let s = positional
                .get(start + i)
                .ok_or_else(|| format!("{verb} missing coordinate #{}", i + 1))?;
            let n = s
                .trim_end_matches(',')
                .parse::<f64>()
                .map_err(|_| format!("{verb} bad number {s:?}"))?;
            out.push(n.round() as i32);
        }
        Ok(out)
    };

    if verb == "erase" {
        if let Some(target_id) = id {
            return Ok(DrawCommand::EraseId(target_id));
        }
        let n = nums(0, 4)?;
        return Ok(DrawCommand::EraseRect(Rect::new(n[0], n[1], n[2].max(1), n[3].max(1))));
    }

    let shape = match verb.as_str() {
        "box" | "highlight" => {
            let n = nums(0, 4)?;
            DrawShape::Box {
                rect: Rect::new(n[0], n[1], n[2].max(2), n[3].max(2)),
                fill: verb == "highlight",
                label: quoted,
            }
        }
        "circle" => {
            let n = nums(0, 3)?;
            DrawShape::Circle {
                cx: n[0],
                cy: n[1],
                r: n[2].max(2),
                label: quoted,
            }
        }
        "ellipse" => {
            let n = nums(0, 4)?;
            DrawShape::Ellipse {
                rect: Rect::new(n[0], n[1], n[2].max(2), n[3].max(2)),
                label: quoted,
            }
        }
        "line" => {
            let n = nums(0, 4)?;
            DrawShape::Line {
                x1: n[0],
                y1: n[1],
                x2: n[2],
                y2: n[3],
            }
        }
        "arrow" => {
            let n = nums(0, 4)?;
            DrawShape::Arrow {
                x1: n[0],
                y1: n[1],
                x2: n[2],
                y2: n[3],
                straight,
                label: quoted,
            }
        }
        "stroke" => {
            if positional.len() < 4 || positional.len() % 2 != 0 {
                return Err("stroke needs pairs of X Y coordinates".into());
            }
            let n = nums(0, positional.len())?;
            let pts: Vec<(i32, i32)> = n.chunks_exact(2).take(48).map(|p| (p[0], p[1])).collect();
            DrawShape::Stroke {
                points: pts,
                marker: false,
            }
        }
        "pen" | "marker" => {
            if positional.len() < 4 || positional.len() % 2 != 0 {
                return Err(format!("{verb} needs X Y and DX DY pairs"));
            }
            let n = nums(0, positional.len())?;
            let mut cx = n[0];
            let mut cy = n[1];
            let mut pts = vec![(cx, cy)];
            for pair in n[2..].chunks_exact(2).take(64) {
                cx += pair[0];
                cy += pair[1];
                pts.push((cx, cy));
            }
            DrawShape::Stroke {
                points: pts,
                marker: verb == "marker",
            }
        }
        "step" => {
            let n = nums(0, 3)?;
            let k = n[0].clamp(1, 99) as u32;
            DrawShape::Step {
                n: k,
                x: n[1],
                y: n[2],
                label: quoted,
            }
        }
        "label" | "text" => {
            let n = nums(0, 2)?;
            let text = quoted.ok_or_else(|| format!("{verb} needs quoted text"))?;
            DrawShape::Label {
                x: n[0],
                y: n[1],
                text: text.chars().take(120).collect(),
            }
        }
        "card" => {
            let n = nums(0, 2)?;
            let text = quoted.ok_or("card needs quoted text")?;
            DrawShape::Card {
                x: n[0],
                y: n[1],
                text: text.chars().take(600).collect(),
                answer: false,
            }
        }
        "answer" => {
            let text = quoted.ok_or("answer needs quoted markdown text")?;
            let (x, y) = if positional.len() >= 2 {
                let n = nums(0, 2)?;
                (n[0], n[1])
            } else {
                (64, 96)
            };
            DrawShape::Card {
                x,
                y,
                text: text.chars().take(4000).collect(),
                answer: true,
            }
        }
        other => return Err(format!("unknown draw verb: {other}")),
    };

    Ok(DrawCommand::Add {
        id,
        shape,
        color,
        width,
        keep,
    })
}

/// Live overlay drawing board enforcing `x-draw` limits, fading, and password
/// field exclusion (`draw_secure_field`).
#[derive(Debug, Default)]
pub struct DrawBoard {
    pub items: Vec<DrawItem>,
    pub paused: bool,
}

impl DrawBoard {
    /// Expire non-kept drawings older than `DEFAULT_FADE`.
    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.items.len();
        self.items
            .retain(|item| item.keep || now.saturating_duration_since(item.created_at) < DEFAULT_FADE);
        self.items.len() != before
    }

    /// Apply one parsed `DrawCommand`, checking `paused`, password-field bounds
    /// (`secure_rects`), and the `24` total / `8` kept limits.
    pub fn apply(&mut self, cmd: DrawCommand, secure_rects: &[Rect], now: Instant) -> Result<(), String> {
        self.expire(now);
        match cmd {
            DrawCommand::Clear => {
                self.items.clear();
                Ok(())
            }
            DrawCommand::EraseId(target) => {
                self.items.retain(|i| i.id.as_deref() != Some(target.as_str()));
                Ok(())
            }
            DrawCommand::EraseRect(rect) => {
                self.items.retain(|i| !rects_intersect(i.shape.bounds(), rect));
                Ok(())
            }
            DrawCommand::Add {
                id,
                shape,
                color,
                width,
                keep,
            } => {
                if self.paused {
                    return Err("draw_paused".into());
                }
                let bounds = shape.bounds();
                if secure_rects.iter().any(|&sec| rects_intersect(bounds, sec)) {
                    return Err("draw_secure_field".into());
                }
                // Replacing an existing `@id` does not consume an extra slot.
                if let Some(ref existing_id) = id {
                    self.items.retain(|i| i.id.as_deref() != Some(existing_id.as_str()));
                }
                if keep {
                    let kept_count = self.items.iter().filter(|i| i.keep).count();
                    if kept_count >= MAX_KEPT {
                        return Err("draw_limit".into());
                    }
                }
                while self.items.len() >= MAX_DRAWINGS {
                    if let Some(pos) = self.items.iter().position(|i| !i.keep) {
                        self.items.remove(pos);
                    } else {
                        return Err("draw_limit".into());
                    }
                }
                self.items.push(DrawItem {
                    id,
                    shape,
                    color,
                    width,
                    keep,
                    created_at: now,
                });
                Ok(())
            }
        }
    }

    /// Clear all active drawings (single `Esc`), returning `Some(ids)` when at
    /// least one drawing was cleared (for emitting `draw.event`).
    pub fn clear_all(&mut self) -> Option<Vec<String>> {
        if self.items.is_empty() {
            return None;
        }
        let ids: Vec<String> = self.items.drain(..).filter_map(|i| i.id).collect();
        Some(ids)
    }
}

/// Render all live drawings onto `surface`.
pub fn render_board(surface: &mut Surface, board: &DrawBoard) {
    for item in &board.items {
        let (r, g, b) = item.color;
        match &item.shape {
            DrawShape::Box { rect, fill, label } => {
                if *fill {
                    surface.fill_rect(*rect, r / 2, g / 2, b / 2);
                }
                stroke_thick_rect(surface, *rect, item.width.min(6), (r, g, b));
                if let Some(text) = label {
                    surface.draw_text(rect.x + 4, (rect.y - 14).max(2), text, 1, (r, g, b));
                }
            }
            DrawShape::Circle { cx, cy, r: rad, label } => {
                draw_ellipse_outline(surface, *cx, *cy, *rad, *rad, (r, g, b));
                if let Some(text) = label {
                    surface.draw_text(cx - rad, (cy - rad - 14).max(2), text, 1, (r, g, b));
                }
            }
            DrawShape::Ellipse { rect, label } => {
                draw_ellipse_outline(
                    surface,
                    rect.x + rect.w / 2,
                    rect.y + rect.h / 2,
                    rect.w / 2,
                    rect.h / 2,
                    (r, g, b),
                );
                if let Some(text) = label {
                    surface.draw_text(rect.x, (rect.y - 14).max(2), text, 1, (r, g, b));
                }
            }
            DrawShape::Line { x1, y1, x2, y2 } => {
                draw_line(surface, *x1, *y1, *x2, *y2, item.width.min(6), (r, g, b));
            }
            DrawShape::Arrow {
                x1, y1, x2, y2, label, ..
            } => {
                draw_line(surface, *x1, *y1, *x2, *y2, item.width.min(6), (r, g, b));
                // Simple triangular arrowhead at (x2, y2).
                let dx = (*x2 - *x1) as f64;
                let dy = (*y2 - *y1) as f64;
                let len = (dx * dx + dy * dy).sqrt().max(1.0);
                let ux = dx / len;
                let uy = dy / len;
                let hx1 = *x2 - (ux * 12.0 - uy * 6.0) as i32;
                let hy1 = *y2 - (uy * 12.0 + ux * 6.0) as i32;
                let hx2 = *x2 - (ux * 12.0 + uy * 6.0) as i32;
                let hy2 = *y2 - (uy * 12.0 - ux * 6.0) as i32;
                draw_line(surface, *x2, *y2, hx1, hy1, 2, (r, g, b));
                draw_line(surface, *x2, *y2, hx2, hy2, 2, (r, g, b));
                if let Some(text) = label {
                    surface.draw_text((*x1 + *x2) / 2, (*y1 + *y2) / 2 - 12, text, 1, (r, g, b));
                }
            }
            DrawShape::Stroke { points, marker } => {
                let w = if *marker {
                    (item.width * 2).min(12)
                } else {
                    item.width.min(6)
                };
                for pair in points.windows(2) {
                    draw_line(surface, pair[0].0, pair[0].1, pair[1].0, pair[1].1, w, (r, g, b));
                }
            }
            DrawShape::Step { n, x, y, label } => {
                let badge = Rect::new(x - 12, y - 12, 24, 24);
                surface.fill_rect(badge, r, g, b);
                surface.draw_text(x - 6, y - 4, &n.to_string(), 1, (15, 23, 42));
                if let Some(text) = label {
                    surface.draw_text(x + 16, y - 4, text, 1, (248, 250, 252));
                }
            }
            DrawShape::Label { x, y, text } => {
                let b_rect = item.shape.bounds();
                surface.fill_rect(b_rect, 18, 22, 31);
                surface.stroke_rect(b_rect, r, g, b);
                surface.draw_text(x + 6, y + 6, text, 1, (248, 250, 252));
            }
            DrawShape::Card { x, y, text, .. } => {
                let b_rect = item.shape.bounds();
                surface.fill_rect(b_rect, 18, 22, 31);
                surface.stroke_rect(b_rect, r, g, b);
                for (i, line) in text.lines().take(20).enumerate() {
                    let clipped: String = line.chars().take(64).collect();
                    surface.draw_text(x + 10, y + 10 + (i as i32) * 14, &clipped, 1, (241, 245, 249));
                }
            }
        }
    }
}

/// Thread-safe bridge sharing a [`DrawBoard`] between the worker session thread
/// and the desktop overlay loop.
#[derive(Clone)]
pub struct DrawBridge {
    board: Arc<Mutex<DrawBoard>>,
    secure_rects: Arc<Mutex<Vec<Rect>>>,
}

impl Default for DrawBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl DrawBridge {
    pub fn new() -> Self {
        Self {
            board: Arc::new(Mutex::new(DrawBoard::default())),
            secure_rects: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn set_secure_rects(&self, rects: Vec<Rect>) {
        if let Ok(mut guard) = self.secure_rects.lock() {
            *guard = rects;
        }
    }

    pub fn clear_all(&self) -> Option<Vec<String>> {
        self.board.lock().ok()?.clear_all()
    }

    pub fn snapshot(&self, now: Instant) -> Vec<DrawItem> {
        if let Ok(mut b) = self.board.lock() {
            b.expire(now);
            b.items.clone()
        } else {
            Vec::new()
        }
    }

    /// Serialize active drawings for the transparent Cairo overlay window.
    pub fn snapshot_json(&self, now: Instant) -> serde_json::Value {
        let items: Vec<serde_json::Value> = self
            .snapshot(now)
            .into_iter()
            .map(|item| {
                let color = [item.color.0, item.color.1, item.color.2];
                let mut obj = match item.shape {
                    DrawShape::Box { rect, fill, label } => serde_json::json!({
                        "kind": "box",
                        "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h,
                        "fill": fill, "label": label,
                    }),
                    DrawShape::Circle { cx, cy, r, label } => serde_json::json!({
                        "kind": "circle", "cx": cx, "cy": cy, "r": r, "label": label,
                    }),
                    DrawShape::Ellipse { rect, label } => serde_json::json!({
                        "kind": "ellipse",
                        "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h,
                        "label": label,
                    }),
                    DrawShape::Line { x1, y1, x2, y2 } => serde_json::json!({
                        "kind": "line", "x1": x1, "y1": y1, "x2": x2, "y2": y2,
                    }),
                    DrawShape::Arrow {
                        x1,
                        y1,
                        x2,
                        y2,
                        straight,
                        label,
                    } => serde_json::json!({
                        "kind": "arrow", "x1": x1, "y1": y1, "x2": x2, "y2": y2,
                        "straight": straight, "label": label,
                    }),
                    DrawShape::Stroke { points, marker } => serde_json::json!({
                        "kind": "stroke", "points": points, "marker": marker,
                    }),
                    DrawShape::Step { n, x, y, label } => serde_json::json!({
                        "kind": "step", "n": n, "x": x, "y": y, "label": label,
                    }),
                    DrawShape::Label { x, y, text } => serde_json::json!({
                        "kind": "label", "x": x, "y": y, "text": text,
                    }),
                    DrawShape::Card { x, y, text, answer } => serde_json::json!({
                        "kind": "card", "x": x, "y": y, "text": text, "answer": answer,
                    }),
                };
                if let Some(m) = obj.as_object_mut() {
                    m.insert("color".into(), serde_json::json!(color));
                    m.insert("width".into(), serde_json::json!(item.width));
                    m.insert("keep".into(), serde_json::json!(item.keep));
                }
                obj
            })
            .collect();
        serde_json::json!({
            "type": "overlay_draw",
            "items": items,
        })
    }

    /// Build [`DrawHooks`] for `RunHooks::draw` inside the worker thread.
    pub fn hooks(&self) -> DrawHooks {
        let board_h = self.board.clone();
        let sec_h = self.secure_rects.clone();
        let board_c = self.board.clone();
        DrawHooks {
            handler: Box::new(move |cmd| {
                let parsed = parse_draw_line(&cmd.line)?;
                let sec = sec_h.lock().map(|g| g.clone()).unwrap_or_default();
                let mut b = board_h.lock().map_err(|_| "draw board poisoned".to_string())?;
                b.apply(parsed, &sec, Instant::now())
            }),
            clear: Box::new(move || board_c.lock().ok()?.clear_all()),
        }
    }
}

fn rects_intersect(a: Rect, b: Rect) -> bool {
    a.w > 0 && a.h > 0 && b.w > 0 && b.h > 0 && a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

fn stroke_thick_rect(surface: &mut Surface, rect: Rect, thickness: i32, rgb: (u8, u8, u8)) {
    let t = thickness.max(1);
    for i in 0..t {
        surface.stroke_rect(
            Rect::new(rect.x + i, rect.y + i, (rect.w - 2 * i).max(1), (rect.h - 2 * i).max(1)),
            rgb.0,
            rgb.1,
            rgb.2,
        );
    }
}

fn draw_line(surface: &mut Surface, x1: i32, y1: i32, x2: i32, y2: i32, w: i32, rgb: (u8, u8, u8)) {
    let steps = (x2 - x1).abs().max((y2 - y1).abs()).max(1);
    let half = (w.max(1)) / 2;
    for s in 0..=steps {
        let px = x1 + (x2 - x1) * s / steps;
        let py = y1 + (y2 - y1) * s / steps;
        surface.fill_rect(Rect::new(px - half, py - half, w.max(1), w.max(1)), rgb.0, rgb.1, rgb.2);
    }
}

fn draw_ellipse_outline(surface: &mut Surface, cx: i32, cy: i32, rx: i32, ry: i32, rgb: (u8, u8, u8)) {
    let steps = ((rx.max(ry) as f64) * std::f64::consts::TAU).clamp(24.0, 360.0) as i32;
    for i in 0..steps {
        let theta = (i as f64 / steps as f64) * std::f64::consts::TAU;
        let px = cx + (rx as f64 * theta.cos()).round() as i32;
        let py = cy + (ry as f64 * theta.sin()).round() as i32;
        surface.fill_rect(Rect::new(px - 1, py - 1, 3, 3), rgb.0, rgb.1, rgb.2);
    }
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn tokenize(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut escaped = false;
    for ch in s.chars() {
        if in_quote {
            cur.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
                out.push(std::mem::take(&mut cur));
            }
        } else if ch == '"' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            cur.push(ch);
            in_quote = true;
        } else if ch.is_whitespace() || ch == ',' {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if in_quote {
        return Err("unterminated quote in draw line".into());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn named_color(tok: &str) -> Option<(u8, u8, u8)> {
    match tok.to_ascii_lowercase().as_str() {
        "red" => Some((239, 68, 68)),
        "orange" => Some((249, 115, 22)),
        "yellow" => Some((250, 204, 21)),
        "green" => Some((34, 197, 94)),
        "mint" => Some((52, 211, 153)),
        "teal" => Some((20, 184, 166)),
        "cyan" => Some((56, 189, 248)),
        "blue" => Some((59, 130, 246)),
        "indigo" => Some((129, 140, 248)),
        "purple" => Some((168, 85, 247)),
        "pink" => Some((236, 72, 153)),
        "brown" => Some((180, 83, 9)),
        "gray" | "grey" => Some((148, 163, 184)),
        "white" => Some((248, 250, 252)),
        "black" => Some((15, 23, 42)),
        _ => None,
    }
}

fn parse_color(spec: &str) -> Result<(u8, u8, u8), String> {
    if let Some(rgb) = named_color(spec) {
        return Ok(rgb);
    }
    let hex = spec.strip_prefix('#').ok_or_else(|| format!("unknown color: {spec}"))?;
    if hex.len() != 6 && hex.len() != 8 {
        return Err(format!("bad hex color: {spec}"));
    }
    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|_| format!("bad hex color: {spec}"))?;
    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|_| format!("bad hex color: {spec}"))?;
    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|_| format!("bad hex color: {spec}"))?;
    Ok((r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shapes_options_and_answer_cards() {
        let cmd = parse_draw_line("circle 120 200 40 @focus color=#ff0088 keep \"Click here\"").unwrap();
        match cmd {
            DrawCommand::Add {
                id,
                shape: DrawShape::Circle { cx, cy, r, label },
                color,
                keep,
                ..
            } => {
                assert_eq!(id.as_deref(), Some("focus"));
                assert_eq!((cx, cy, r), (120, 200, 40));
                assert_eq!(label.as_deref(), Some("Click here"));
                assert_eq!(color, (255, 0, 136));
                assert!(keep);
            }
            other => panic!("unexpected {other:?}"),
        }

        let ans = parse_draw_line("answer 40 50 \"Step 1\\nStep 2\"").unwrap();
        match ans {
            DrawCommand::Add {
                shape: DrawShape::Card { x, y, text, answer },
                ..
            } => {
                assert_eq!((x, y, answer), (40, 50, true));
                assert_eq!(text, "Step 1\nStep 2");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn board_refuses_secure_field_overlap_and_enforces_24_total_8_kept() {
        let now = Instant::now();
        let mut board = DrawBoard::default();
        let password_box = [Rect::new(100, 100, 200, 32)];

        // Overlapping password field is refused with `draw_secure_field`.
        let bad = parse_draw_line("box 110 105 50 20").unwrap();
        assert_eq!(board.apply(bad, &password_box, now).unwrap_err(), "draw_secure_field");
        assert!(board.items.is_empty());

        // 8 kept drawings succeed; the 9th kept drawing is refused with `draw_limit`.
        for i in 0..MAX_KEPT {
            let cmd = parse_draw_line(&format!("step {} 10 {} keep @k{i}", i + 1, 10 + i * 5)).unwrap();
            board.apply(cmd, &password_box, now).unwrap();
        }
        let ninth = parse_draw_line("circle 20 20 5 keep").unwrap();
        assert_eq!(board.apply(ninth, &password_box, now).unwrap_err(), "draw_limit");

        // Total drawings cap at MAX_DRAWINGS (24): oldest non-kept fades first.
        for i in 0..25 {
            let cmd = parse_draw_line(&format!("label 400 {} \"item {i}\"", 10 + i * 2)).unwrap();
            board.apply(cmd, &password_box, now).unwrap();
        }
        assert_eq!(board.items.len(), MAX_DRAWINGS);

        // Single Esc clears everything and returns named @ids.
        let cleared = board.clear_all().unwrap();
        assert_eq!(cleared.len(), MAX_KEPT);
        assert!(board.items.is_empty());
        assert_eq!(board.clear_all(), None);
    }

    #[test]
    fn render_board_draws_shapes_and_answer_cards_cleanly() {
        let now = Instant::now();
        let mut board = DrawBoard::default();
        for line in [
            "box 10 10 80 40 color=green \"Save\"",
            "arrow 20 80 120 120 color=orange \"Next\"",
            "answer 150 20 \"Summary\\nLine 2\"",
            "pen 10 150 10 5 10 -5 color=yellow",
        ] {
            board.apply(parse_draw_line(line).unwrap(), &[], now).unwrap();
        }
        let mut surf = Surface::new(600, 300);
        render_board(&mut surf, &board);
        assert!(surf.bgra.iter().any(|&b| b != 0));
    }
}
