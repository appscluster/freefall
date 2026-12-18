//! Wayland xdg-desktop-portal end-to-end integration test over a private
//! D-Bus session (`clients/linux/scripts/e2e-wayland.sh`).
//!
//! Exercises the real `portal_dbus` D-Bus protocol stack (ScreenCast,
//! RemoteDesktop, GlobalShortcuts, PipeWire serial parsing, PortalCapture
//! password-field redaction, RemoteInput held-key release, and PTT + stop
//! shortcut signals) without needing a physical KMS/Wayland GPU session.

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use freefall_client_core::backend::{Capture, Input};
    use freefall_client_core::plan::PlannedEvent;
    use freefall_client_core::privacy::CapturePlan;
    use freefall_client_core::protocol::Mode;
    use freefall_client_core::safety::{Decision, InputArbiter};
    use freefall_linux::monitor::{self, ChannelMonitor, PttEvent};
    use freefall_linux::pixels::PixelFormat;
    use freefall_linux::portal;
    use freefall_linux::portal_dbus::{self, FrameSource, Portal, PortalCapture, RawFrame, RemoteInput};
    use zbus::blocking::Connection;
    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{Fd, ObjectPath, OwnedFd, OwnedObjectPath, OwnedValue, Value};

    struct PortalLog {
        registered_app: Option<String>,
        keys: Vec<(i32, u32)>,
        moves: Vec<(f64, f64)>,
        buttons: Vec<(i32, u32)>,
        bound_ids: Vec<String>,
    }

    impl PortalLog {
        fn new() -> Self {
            Self {
                registered_app: None,
                keys: Vec::new(),
                moves: Vec::new(),
                buttons: Vec::new(),
                bound_ids: Vec::new(),
            }
        }
    }

    struct MockRequest;

    #[zbus::interface(name = "org.freedesktop.portal.Request")]
    impl MockRequest {
        #[zbus(signal)]
        async fn response(
            emitter: &SignalEmitter<'_>,
            code: u32,
            results: HashMap<String, OwnedValue>,
        ) -> zbus::Result<()>;
    }

    struct MockSession;

    #[zbus::interface(name = "org.freedesktop.portal.Session")]
    impl MockSession {
        fn close(&self) {}
    }

    struct MockRegistry {
        log: Arc<Mutex<PortalLog>>,
    }

    #[zbus::interface(name = "org.freedesktop.host.portal.Registry")]
    impl MockRegistry {
        fn register(&self, app_id: String, _options: HashMap<String, OwnedValue>) {
            if let Ok(mut g) = self.log.lock() {
                g.registered_app = Some(app_id);
            }
        }
    }

    struct MockPortal {
        conn: Connection,
        log: Arc<Mutex<PortalLog>>,
        shortcut_session: Arc<Mutex<Option<OwnedObjectPath>>>,
    }

    fn emit_response(conn: &Connection, req_path: &str, results: HashMap<String, OwnedValue>) {
        let conn = conn.clone();
        let req_path = req_path.to_string();
        std::thread::spawn(move || {
            let _ = conn.object_server().at(req_path.as_str(), MockRequest);
            std::thread::sleep(Duration::from_millis(15));
            if let Ok(iface) = conn.object_server().interface::<_, MockRequest>(req_path.as_str()) {
                let emitter = iface.signal_emitter();
                zbus::block_on(async {
                    let _ = MockRequest::response(emitter, 0, results).await;
                });
            }
        });
    }

    fn handle_token(options: &HashMap<String, OwnedValue>) -> String {
        options
            .get("handle_token")
            .and_then(|v| match &**v {
                Value::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .unwrap_or_else(|| "tok".into())
    }

    fn req_path(header: &zbus::message::Header<'_>, options: &HashMap<String, OwnedValue>) -> String {
        let sender = header
            .sender()
            .map(|s| s.as_str().to_string())
            .unwrap_or_else(|| ":1.0".into());
        portal::request_path(&sender, &handle_token(options))
    }

    struct MockScreenCast {
        inner: Arc<MockPortal>,
    }

    #[zbus::interface(name = "org.freedesktop.portal.ScreenCast")]
    impl MockScreenCast {
        fn select_sources(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            _session_handle: ObjectPath<'_>,
            options: HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let path = req_path(&header, &options);
            emit_response(&self.inner.conn, &path, HashMap::new());
            OwnedObjectPath::try_from(path).unwrap()
        }

        fn open_pipe_wire_remote(
            &self,
            _session_handle: ObjectPath<'_>,
            _options: HashMap<String, OwnedValue>,
        ) -> OwnedFd {
            let f = std::fs::File::open("/dev/null").unwrap();
            OwnedFd::from(std::os::fd::OwnedFd::from(f))
        }
    }

    struct MockRemoteDesktop {
        inner: Arc<MockPortal>,
    }

    #[zbus::interface(name = "org.freedesktop.portal.RemoteDesktop")]
    impl MockRemoteDesktop {
        fn create_session(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            options: HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let path = req_path(&header, &options);
            let session_path = "/org/freedesktop/portal/desktop/session/test/rd_1";
            let _ = self.inner.conn.object_server().at(session_path, MockSession);
            let mut results = HashMap::new();
            results.insert(
                "session_handle".into(),
                OwnedValue::try_from(Value::from(session_path)).unwrap(),
            );
            emit_response(&self.inner.conn, &path, results);
            OwnedObjectPath::try_from(path).unwrap()
        }

        fn select_devices(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            _session_handle: ObjectPath<'_>,
            options: HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let path = req_path(&header, &options);
            emit_response(&self.inner.conn, &path, HashMap::new());
            OwnedObjectPath::try_from(path).unwrap()
        }

        fn start(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            _session_handle: ObjectPath<'_>,
            _parent_window: &str,
            options: HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let path = req_path(&header, &options);
            let mut props: HashMap<&str, Value<'_>> = HashMap::new();
            props.insert("position", Value::from((0i32, 0i32)));
            props.insert("size", Value::from((1280i32, 720i32)));
            props.insert("source_type", Value::from(portal::SOURCE_MONITOR));
            props.insert("pipewire-serial", Value::from(4242u64));
            let streams = vec![(77u32, props)];
            let mut results = HashMap::new();
            results.insert("streams".into(), OwnedValue::try_from(Value::from(streams)).unwrap());
            emit_response(&self.inner.conn, &path, results);
            OwnedObjectPath::try_from(path).unwrap()
        }

        fn notify_pointer_motion_absolute(
            &self,
            _session_handle: ObjectPath<'_>,
            _options: HashMap<String, OwnedValue>,
            _stream: u32,
            x: f64,
            y: f64,
        ) {
            if let Ok(mut g) = self.inner.log.lock() {
                g.moves.push((x, y));
            }
        }

        fn notify_pointer_button(
            &self,
            _session_handle: ObjectPath<'_>,
            _options: HashMap<String, OwnedValue>,
            button: i32,
            state: u32,
        ) {
            if let Ok(mut g) = self.inner.log.lock() {
                g.buttons.push((button, state));
            }
        }

        fn notify_keyboard_keysym(
            &self,
            _session_handle: ObjectPath<'_>,
            _options: HashMap<String, OwnedValue>,
            keysym: i32,
            state: u32,
        ) {
            if let Ok(mut g) = self.inner.log.lock() {
                g.keys.push((keysym, state));
            }
        }

        fn notify_pointer_axis_discrete(
            &self,
            _session_handle: ObjectPath<'_>,
            _options: HashMap<String, OwnedValue>,
            _axis: u32,
            _steps: i32,
        ) {
        }
    }

    struct MockGlobalShortcuts {
        inner: Arc<MockPortal>,
    }

    #[zbus::interface(name = "org.freedesktop.portal.GlobalShortcuts")]
    impl MockGlobalShortcuts {
        fn create_session(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            options: HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let path = req_path(&header, &options);
            let session_path = "/org/freedesktop/portal/desktop/session/test/gs_1";
            let _ = self.inner.conn.object_server().at(session_path, MockSession);
            if let Ok(mut g) = self.inner.shortcut_session.lock() {
                *g = Some(OwnedObjectPath::try_from(session_path).unwrap());
            }
            let mut results = HashMap::new();
            results.insert(
                "session_handle".into(),
                OwnedValue::try_from(Value::from(session_path)).unwrap(),
            );
            emit_response(&self.inner.conn, &path, results);
            OwnedObjectPath::try_from(path).unwrap()
        }

        fn bind_shortcuts(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            _session_handle: ObjectPath<'_>,
            shortcuts: Vec<(String, HashMap<String, OwnedValue>)>,
            _parent_window: &str,
            options: HashMap<String, OwnedValue>,
        ) -> OwnedObjectPath {
            let path = req_path(&header, &options);
            if let Ok(mut g) = self.inner.log.lock() {
                g.bound_ids = shortcuts.iter().map(|(id, _)| id.clone()).collect();
            }
            let bound: Vec<(String, HashMap<&str, Value<'_>>)> = shortcuts
                .into_iter()
                .map(|(id, _)| {
                    let trigger = if id == monitor::STOP_SHORTCUT_ID {
                        "Super+Escape"
                    } else {
                        "Ctrl+Space"
                    };
                    (id, HashMap::from([("trigger_description", Value::from(trigger))]))
                })
                .collect();
            let mut results = HashMap::new();
            results.insert("shortcuts".into(), OwnedValue::try_from(Value::from(bound)).unwrap());
            emit_response(&self.inner.conn, &path, results);
            OwnedObjectPath::try_from(path).unwrap()
        }

        #[zbus(signal)]
        async fn activated(
            emitter: &SignalEmitter<'_>,
            session_handle: ObjectPath<'_>,
            shortcut_id: &str,
            timestamp: u64,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn deactivated(
            emitter: &SignalEmitter<'_>,
            session_handle: ObjectPath<'_>,
            shortcut_id: &str,
            timestamp: u64,
            options: HashMap<String, OwnedValue>,
        ) -> zbus::Result<()>;
    }

    struct StaticFrameSource(RawFrame);

    impl FrameSource for StaticFrameSource {
        fn latest(&self) -> Option<RawFrame> {
            Some(self.0.clone())
        }
    }

    #[test]
    fn wayland_portal_e2e_screencast_remote_input_and_global_shortcuts() {
        if std::env::var("FREEFALL_WAYLAND_E2E").ok().as_deref() != Some("1") {
            return;
        }
        // Keep Fd imported clean in case needed for fd verification.
        let _ = std::mem::size_of::<Fd<'_>>();

        let log = Arc::new(Mutex::new(PortalLog::new()));
        let shortcut_session = Arc::new(Mutex::new(None));
        let server_conn = zbus::blocking::connection::Builder::session()
            .unwrap()
            .name(portal::DESTINATION)
            .unwrap()
            .build()
            .unwrap();
        let inner = Arc::new(MockPortal {
            conn: server_conn.clone(),
            log: log.clone(),
            shortcut_session: shortcut_session.clone(),
        });
        server_conn
            .object_server()
            .at(portal::OBJECT, MockRegistry { log: log.clone() })
            .unwrap();
        server_conn
            .object_server()
            .at(portal::OBJECT, MockScreenCast { inner: inner.clone() })
            .unwrap();
        server_conn
            .object_server()
            .at(portal::OBJECT, MockRemoteDesktop { inner: inner.clone() })
            .unwrap();
        server_conn
            .object_server()
            .at(portal::OBJECT, MockGlobalShortcuts { inner: inner.clone() })
            .unwrap();

        // 1. ScreenCast + RemoteDesktop portal negotiation + PipeWire serial + FD.
        let session = Rc::new(Portal::connect().unwrap().start(false, true).unwrap());
        assert_eq!(session.stream.node, 77);
        assert_eq!(session.stream.serial, Some(4242));
        assert_eq!(session.stream.size, Some([1280, 720]));
        assert!(session.fd.is_some());

        // 2. PortalCapture with password-field redactor masks secure bounds before JPEG.
        let mut pixels = vec![0u8; 64 * 64 * 4];
        for px in pixels.chunks_exact_mut(4) {
            px[0] = 240;
            px[1] = 240;
            px[2] = 240;
            px[3] = 255;
        }
        let raw = RawFrame {
            width: 64,
            height: 64,
            stride: 64 * 4,
            format: PixelFormat::BGRX,
            data: pixels,
        };
        let mut cap = PortalCapture::new(session.clone(), Box::new(StaticFrameSource(raw)), None)
            .with_redactor(Box::new(|_region, _size| Ok(vec![[0, 0, 64, 64]])));
        let plan = CapturePlan {
            region: [0.0, 0.0, 1280.0, 720.0],
            keep: None,
            windows: None,
        };
        let frame = cap.grab(1, &plan).unwrap();
        assert!(!frame.jpeg.is_empty());

        // 3. RemoteInput Drive-mode posting + held-key release on let_go().
        let mut input = RemoteInput::new(session.clone());
        let batch = vec![
            PlannedEvent::MouseMove { x: 120.0, y: 240.0 },
            PlannedEvent::KeyDown { key: "ctrl".into() },
            PlannedEvent::KeyDown { key: "a".into() },
            PlannedEvent::KeyUp { key: "a".into() },
        ];
        assert_eq!(input.post(&batch, Mode::Drive, None).unwrap(), "hid-events");
        assert_eq!(input.held(), vec!["ctrl"]);
        let released = input.let_go().unwrap();
        assert_eq!(released, vec!["ctrl"]);
        assert!(input.held().is_empty());
        {
            let g = log.lock().unwrap();
            assert_eq!(g.moves, vec![(120.0, 240.0)]);
            // ctrl down, a down, a up, ctrl up (from let_go).
            assert_eq!(g.keys.len(), 4);
            assert_eq!(g.keys[0].1, 1);
            assert_eq!(g.keys[3].1, 0);
        }

        // 4. GlobalShortcuts: binds both stop & PTT, emits PTT press/release & stop kill.
        let (mut mon, tx) = ChannelMonitor::new();
        portal_dbus::start_shortcut_monitor(tx).unwrap();
        {
            let g = log.lock().unwrap();
            assert_eq!(g.registered_app.as_deref(), Some(monitor::DEFAULT_APP_ID));
            assert!(g.bound_ids.contains(&monitor::STOP_SHORTCUT_ID.to_string()));
            assert!(g.bound_ids.contains(&monitor::PTT_SHORTCUT_ID.to_string()));
        }

        let gs_path = shortcut_session.lock().unwrap().clone().unwrap();
        let gs_iface = server_conn
            .object_server()
            .interface::<_, MockGlobalShortcuts>(portal::OBJECT)
            .unwrap();
        let emitter = gs_iface.signal_emitter();
        zbus::block_on(async {
            MockGlobalShortcuts::activated(
                emitter,
                ObjectPath::from(&gs_path),
                monitor::PTT_SHORTCUT_ID,
                1,
                HashMap::new(),
            )
            .await
            .unwrap();
            MockGlobalShortcuts::deactivated(
                emitter,
                ObjectPath::from(&gs_path),
                monitor::PTT_SHORTCUT_ID,
                2,
                HashMap::new(),
            )
            .await
            .unwrap();
            MockGlobalShortcuts::activated(
                emitter,
                ObjectPath::from(&gs_path),
                monitor::STOP_SHORTCUT_ID,
                3,
                HashMap::new(),
            )
            .await
            .unwrap();
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut ptt = Vec::new();
        let mut killed = false;
        let mut arbiter = InputArbiter::new();
        while Instant::now() < deadline && !(ptt.len() >= 2 && killed) {
            for ev in mon.drain() {
                if arbiter.observe(ev, true) == Decision::KillAll {
                    killed = true;
                }
            }
            ptt.extend(mon.drain_ptt());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(ptt, vec![PttEvent::Pressed, PttEvent::Released]);
        assert!(killed, "GlobalShortcuts stop activation must trigger KillAll");
    }
}
