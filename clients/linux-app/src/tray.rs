//! Freedesktop / KDE StatusNotifierItem system tray icon (`org.kde.StatusNotifierItem`).
//!
//! Works across Ubuntu GNOME (with AppIndicator), KDE Plasma, and LXQt panels
//! using pure-Rust `zbus` over the user session D-Bus (zero C AppIndicator libs).
//! Embeds an ARGB32 24×24 status icon pixmap so the tray reflects live sharing
//! state even without an installed icon theme.

use crate::state::{AppStatus, SharingIndicator};

/// Action emitted by the tray icon back to the desktop app loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    /// Left-click / Activate: toggle the Quick-Ask popover.
    TogglePopover,
    /// Middle-click / SecondaryActivate: stop any active task immediately.
    StopTask,
    /// Right-click / ContextMenu: open the native tray context menu.
    OpenMenu,
}

/// ARGB32 icon pixel size for `IconPixmap` (network byte order per SNI spec).
pub const ICON_SIZE: i32 = 24;

/// Render a crisp 24×24 ARGB32 ring+dot icon in big-endian byte order as
/// required by `org.kde.StatusNotifierItem.IconPixmap`.
pub fn status_icon_argb32(status: &AppStatus) -> Vec<u8> {
    let (r, g, b): (u8, u8, u8) = match status {
        AppStatus::Idle => (148, 163, 184),     // slate
        AppStatus::Listening => (56, 189, 248), // sky blue
        AppStatus::Thinking => (129, 140, 248), // indigo
        AppStatus::Working(_) => (34, 197, 94), // emerald (sharing active)
        AppStatus::Paused(_) => (245, 158, 11), // amber (confirm / paused)
        AppStatus::Error(_) => (239, 68, 68),   // red
        AppStatus::Done(_) => (16, 185, 129),   // teal
    };
    let mut buf = vec![0u8; (ICON_SIZE * ICON_SIZE * 4) as usize];
    let center = (ICON_SIZE as f32 - 1.0) / 2.0;
    for y in 0..ICON_SIZE {
        for x in 0..ICON_SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let alpha = if dist <= 5.2 {
                255u8
            } else if (8.0..=10.5).contains(&dist) {
                235u8
            } else if dist <= 11.2 && dist > 10.5 {
                ((11.2 - dist) / 0.7 * 235.0) as u8
            } else {
                0u8
            };
            let idx = ((y * ICON_SIZE + x) * 4) as usize;
            // SNI IconPixmap uses network byte order: A, R, G, B.
            buf[idx] = alpha;
            buf[idx + 1] = r;
            buf[idx + 2] = g;
            buf[idx + 3] = b;
        }
    }
    buf
}

/// Snapshot of tray metadata shared between the app loop and the D-Bus service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayState {
    pub title: String,
    pub status: String,
    pub tooltip_title: String,
    pub tooltip_body: String,
    pub icon_argb32: Vec<u8>,
}

impl TrayState {
    pub fn from_app(status: &AppStatus, indicator: &SharingIndicator) -> Self {
        let badge = indicator.badge_text();
        Self {
            title: format!("Freefall: {badge}"),
            status: status.sni_status().into(),
            tooltip_title: format!("Freefall — {badge}"),
            tooltip_body: indicator.tooltip(status),
            icon_argb32: status_icon_argb32(status),
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_dbus {
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};

    use zbus::blocking::Connection;
    use zbus::object_server::SignalEmitter;

    use super::{ICON_SIZE, TrayAction, TrayState};

    const ITEM_PATH: &str = "/StatusNotifierItem";

    struct SniItem {
        state: Arc<Mutex<TrayState>>,
        actions: Sender<TrayAction>,
    }

    type IconPixmapEntry = (i32, i32, Vec<u8>);
    type ToolTipTuple = (String, Vec<IconPixmapEntry>, String, String);

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl SniItem {
        #[zbus(property)]
        fn category(&self) -> &'static str {
            "ApplicationStatus"
        }

        #[zbus(property)]
        fn id(&self) -> &'static str {
            "ai.freefall.app"
        }

        #[zbus(property)]
        fn title(&self) -> String {
            self.state
                .lock()
                .map(|s| s.title.clone())
                .unwrap_or_else(|_| "Freefall".into())
        }

        #[zbus(property)]
        fn status(&self) -> String {
            self.state
                .lock()
                .map(|s| s.status.clone())
                .unwrap_or_else(|_| "Active".into())
        }

        #[zbus(property)]
        fn window_id(&self) -> i32 {
            0
        }

        #[zbus(property)]
        fn item_is_menu(&self) -> bool {
            false
        }

        #[zbus(property)]
        fn icon_name(&self) -> &'static str {
            ""
        }

        #[zbus(property)]
        fn icon_pixmap(&self) -> Vec<IconPixmapEntry> {
            let bytes = self.state.lock().map(|s| s.icon_argb32.clone()).unwrap_or_default();
            vec![(ICON_SIZE, ICON_SIZE, bytes)]
        }

        #[zbus(property)]
        fn tool_tip(&self) -> ToolTipTuple {
            let (title, body) = self
                .state
                .lock()
                .map(|s| (s.tooltip_title.clone(), s.tooltip_body.clone()))
                .unwrap_or_else(|_| ("Freefall".into(), "Idle".into()));
            (String::new(), Vec::new(), title, body)
        }

        fn activate(&self, _x: i32, _y: i32) {
            let _ = self.actions.send(TrayAction::TogglePopover);
        }

        fn secondary_activate(&self, _x: i32, _y: i32) {
            let _ = self.actions.send(TrayAction::StopTask);
        }

        fn context_menu(&self, _x: i32, _y: i32) {
            let _ = self.actions.send(TrayAction::OpenMenu);
        }

        fn scroll(&self, _delta: i32, _orientation: &str) {}

        #[zbus(signal)]
        async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_icon(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn new_status(emitter: &SignalEmitter<'_>, status: &str) -> zbus::Result<()>;
    }

    pub struct TrayService {
        conn: Connection,
        state: Arc<Mutex<TrayState>>,
        registered: bool,
    }

    impl TrayService {
        pub fn start(initial: TrayState, actions: Sender<TrayAction>) -> Result<Self, String> {
            let state = Arc::new(Mutex::new(initial));
            let item = SniItem {
                state: state.clone(),
                actions,
            };
            let conn = zbus::blocking::connection::Builder::session()
                .map_err(|e| format!("D-Bus session builder failed: {e}"))?
                .serve_at(ITEM_PATH, item)
                .map_err(|e| format!("failed to serve StatusNotifierItem: {e}"))?
                .build()
                .map_err(|e| format!("failed to connect to session D-Bus: {e}"))?;

            let registered = conn
                .call_method(
                    Some("org.kde.StatusNotifierWatcher"),
                    "/StatusNotifierWatcher",
                    Some("org.kde.StatusNotifierWatcher"),
                    "RegisterStatusNotifierItem",
                    &ITEM_PATH,
                )
                .is_ok();

            Ok(Self {
                conn,
                state,
                registered,
            })
        }

        pub fn is_registered(&self) -> bool {
            self.registered
        }

        pub fn update(&self, next: TrayState) {
            let status_copy = next.status.clone();
            if let Ok(mut guard) = self.state.lock() {
                *guard = next;
            }
            if let Ok(iface_ref) = self.conn.object_server().interface::<_, SniItem>(ITEM_PATH) {
                let emitter = iface_ref.signal_emitter();
                zbus::block_on(async {
                    let _ = SniItem::new_title(emitter).await;
                    let _ = SniItem::new_icon(emitter).await;
                    let _ = SniItem::new_tool_tip(emitter).await;
                    let _ = SniItem::new_status(emitter, &status_copy).await;
                });
            }
        }
    }
}

/// Handle to the system tray service (no-op on non-Linux hosts or headless runs).
pub struct TrayHandle {
    #[cfg(target_os = "linux")]
    inner: Option<linux_dbus::TrayService>,
}

impl TrayHandle {
    pub fn start(initial: TrayState, actions: std::sync::mpsc::Sender<TrayAction>) -> (Self, Option<String>) {
        #[cfg(target_os = "linux")]
        {
            match linux_dbus::TrayService::start(initial, actions) {
                Ok(svc) => {
                    let note = if svc.is_registered() {
                        None
                    } else {
                        Some("StatusNotifierWatcher not found; running without panel tray icon".into())
                    };
                    (Self { inner: Some(svc) }, note)
                }
                Err(e) => (Self { inner: None }, Some(format!("tray unavailable: {e}"))),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (initial, actions);
            (Self {}, Some("Linux D-Bus tray disabled on non-Linux host".into()))
        }
    }

    pub fn update(&self, next: TrayState) {
        #[cfg(target_os = "linux")]
        if let Some(svc) = &self.inner {
            svc.update(next);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = next;
    }

    pub fn is_registered(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.inner.as_ref().is_some_and(linux_dbus::TrayService::is_registered)
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argb32_pixmap_dimensions_and_state_colors_match_sni_spec() {
        let idle = status_icon_argb32(&AppStatus::Idle);
        let working = status_icon_argb32(&AppStatus::Working("clicking".into()));
        let error = status_icon_argb32(&AppStatus::Error("failed".into()));
        assert_eq!(idle.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);
        assert_ne!(idle, working);
        assert_ne!(working, error);
        // Center pixel is opaque (alpha == 255) and carries the status RGB.
        let center = ((12 * ICON_SIZE + 12) * 4) as usize;
        assert_eq!(working[center], 255);
        assert_eq!(&working[center + 1..center + 4], &[34, 197, 94]);
        // Corner pixel is transparent (alpha == 0).
        assert_eq!(working[0], 0);
    }

    #[test]
    fn tray_state_formats_sharing_indicator() {
        let ind = SharingIndicator {
            active: true,
            provider: "Local".into(),
            private_app: None,
        };
        let state = TrayState::from_app(&AppStatus::Working("step 1".into()), &ind);
        assert_eq!(state.title, "Freefall: Screen → Local");
        assert_eq!(state.status, "Active");
        assert!(state.tooltip_body.contains("step 1"));
    }
}
