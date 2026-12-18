# Linux (Ubuntu) Support — Ordered Task Checklist

Tracks implementation of [`tasks/plan.md`](plan.md). Follow phases in order; run checkpoint verification before starting the next phase.

---

## Phase 1: Linux Core Bugs & CLI Parity

### Task 1: Fix `local_platform()` and Python OS fallthroughs for Linux

**Description:** Update `src/freefall/platforms.py` so `local_platform()` returns `"linux"` on Linux instead of falling through to `"macos"`, and audit every `sys.platform == "win32"` / `else:` branch across `src/freefall/` so Linux never imports macOS-only `Quartz`/`AppKit` modules or recommends macOS keyboard shortcuts by default.

**Acceptance criteria:**
- [x] `local_platform()` returns `"linux"` when `sys.platform.startswith("linux")`, `"windows"` on `"win32"`, and `"macos"` on `"darwin"`.
- [x] `freefall run` on Linux prints a clear, actionable message directing users to `freefall-linux` (or uses `mss` for dry-run capture without crashing on `import Quartz`).
- [x] Platform resolution unit tests cover `"darwin"`, `"win32"`, and `"linux"`.

**Verification:**
- [x] Tests pass: `.venv/bin/python -m pytest tests/test_platform.py tests/test_linux_platform.py tests/test_protocol_spec.py`
- [x] Build succeeds: `.venv/bin/python -m freefall.cli --version`
- [x] Manual check: `.venv/bin/python -c "from freefall.platforms import local_platform; assert local_platform() == 'linux'"`

**Dependencies:** None

**Files likely touched:**
- `src/freefall/platforms.py`
- `src/freefall/capture/displays.py`
- `src/freefall/capture/backends.py`
- `src/freefall/act/backend.py`
- `tests/test_platforms.py`

**Estimated scope:** Medium (3-5 files)

---

### Task 2: Implement Linux-native diagnostics in `freefall doctor`

**Description:** Replace the macOS Quartz/System Settings fallthrough in `freefall doctor` with Linux-native environment checks: display server (`X11` vs `Wayland` + `DISPLAY`/`WAYLAND_DISPLAY`), AT-SPI bus reachability (`at-spi2-core`), `libpipewire-0.3` presence, `freefall-linux` binary availability, port check command (`ss` / `lsof`), and Linux-accurate remediation text (no `"on this Mac"` or `x-apple.systempreferences` URIs).

**Acceptance criteria:**
- [x] `freefall doctor` on Linux reports zero `No module named 'Quartz'` errors and zero macOS System Settings links.
- [x] Reports session type (`x11`/`wayland`), AT-SPI bus status, `libpipewire-0.3` availability, Ollama/local servers, and API key status accurately.
- [x] Offline unit tests verify Linux doctor output formatting and remediation tips on mocked X11 and Wayland environments.

**Verification:**
- [x] Tests pass: `.venv/bin/python -m pytest tests/test_doctor*.py`
- [x] Build succeeds: `.venv/bin/python -m freefall.cli doctor` exits 0 with clean Linux output
- [x] Manual check: Inspect `freefall doctor` output on this Ubuntu X11 session

**Dependencies:** Task 1

**Files likely touched:**
- `src/freefall/cli.py`
- `src/freefall/linux_status.py` (new)
- `tests/test_doctor_linux.py` (new)

**Estimated scope:** Medium (3 files)

---

### Task 3: Fix Linux multi-monitor Private-mode display selection

**Description:** Remove the Windows-only gate on `private_display(...)` in `clients/core/src/runner.rs` so Linux Private-mode sessions select the actual RandR monitor containing the bound target window instead of hardcoding `display = 1`.

**Acceptance criteria:**
- [x] `runner.rs` resolves the Private-mode display from `backends.capture.displays()` and `backends.capture.windows()` on Linux (as on Windows), falling back cleanly when Wayland portals omit global window coordinates.
- [x] Unit tests verify multi-monitor Private-mode target resolution on secondary monitors in `clients/linux` and `clients/core`.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-client-core -p freefall-linux`
- [x] Build succeeds: `cargo build --locked --release --manifest-path clients/Cargo.toml -p freefall-linux`
- [x] Manual check: Verify `x11::X11::monitors()` primary-first ordering and coordinate mapping

**Dependencies:** None

**Files likely touched:**
- `clients/core/src/runner.rs`
- `clients/linux/src/x11.rs`
- `clients/linux/src/display.rs`

**Estimated scope:** Small (2-3 files)

---

### Task 4: Implement `open` command backend for Linux apps, URLs, and folders

**Description:** Add an `Opener` trait to `clients/core/src/backend.rs` and implement the Linux backend in `clients/linux/src/open.rs` so `open "Firefox"`, `open "Downloads"`, `open "https://..."`, and `open "mailto:..."` work on Ubuntu while preserving Freefall's Private-mode and URL-scheme safety rules (`http`, `https`, `mailto` only; Private mode allows only the bound app and refuses mail drafts).

**Acceptance criteria:**
- [x] `.desktop` entry resolution checks standard XDG application dirs (`/usr/share/applications`, `~/.local/share/applications`) without executing arbitrary shell strings (`Command::new` argv only, no `sh -c`).
- [x] URLs validate strictly against `http`, `https`, and `mailto` schemes via `xdg-open` (refusing `file://`, `javascript:`, etc.).
- [x] Private mode refuses opening foreign apps or mailto drafts; Dry-run validates without launching.
- [x] Unit tests cover `.desktop` parsing, ambiguity refusal, URL scheme filtering, and Private-mode confinement.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-client-core -p freefall-linux`
- [x] Build succeeds: `cargo clippy --locked --manifest-path clients/Cargo.toml -p freefall-linux --all-targets -- -D warnings`
- [x] Manual check: Dry-run `open "https://example.com"` and `open "Files"` via `freefall-linux --fake`

**Dependencies:** None

**Files likely touched:**
- `clients/core/src/backend.rs`
- `clients/core/src/session.rs`
- `clients/linux/src/open.rs` (new)
- `clients/linux/src/lib.rs`

**Estimated scope:** Medium (4 files)

---

### Checkpoint 1: Linux Core & CLI Parity
- [x] Phase 1 Python test suite passes (`test_platform`, `test_linux_platform`, `test_doctor*`, `test_app_status`, `test_protocol_spec`, `test_server`)
- [x] `make test-linux` and `make test-protocol` pass
- [x] `FREEFALL_PYTHON="$(pwd)/.venv/bin/python" clients/linux/scripts/e2e.sh` passes
- [x] `freefall doctor` gives clean, accurate Linux/Ubuntu diagnostics

---

## Phase 2: Linux Security, Privacy & Interactive Safety

### Task 5: Add AT-SPI-backed visual password-field blackout to Linux screen capture

**Description:** Close the Linux-vs-macOS privacy gap by scanning password-role elements (`ROLE_PASSWORD_TEXT` / `"password text"`) via AT-SPI for their screen extents (`Component.GetExtents` only—never reading text values) and painting opaque black boxes over those coordinates in `clients/linux/src/pixels.rs` before JPEG encoding. Hold/refuse the frame if the focused element is a password field whose bounds cannot be read.

**Acceptance criteria:**
- [x] `pixels::Canvas::fill_black` / `mask_rects` masks every reported password-field rectangle in frame coordinates before JPEG encoding.
- [x] Focused password field bounds are checked before every frame (best-effort scan for non-focused password fields, matching `SECURITY.md` macOS semantics).
- [x] Unit tests verify pixel redaction on synthetic canvases and Xvfb E2E test verifies a GTK password entry is blacked out in the captured frame.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-linux`
- [x] E2E passes: `FREEFALL_PYTHON="$(pwd)/.venv/bin/python" clients/linux/scripts/e2e.sh`
- [x] Manual check: Confirm `SECURITY.md` accurately reflects Linux password-field masking coverage and browser caveats

**Dependencies:** None

**Files likely touched:**
- `clients/linux/src/pixels.rs`
- `clients/linux/src/atspi.rs`
- `clients/linux/src/atspi_dbus.rs`
- `clients/linux/src/x11.rs`
- `clients/linux/fixtures/gtk_fixture.py`
- `clients/linux/tests/xvfb_e2e.rs`

**Estimated scope:** Medium (5 files)

---

### Task 6: Add interactive confirmation callback seam to `clients/core` and terminal prompt in `freefall-linux`

**Description:** Replace the static `ConfirmPolicy::Deny | Approve` check in `clients/core/src/session.rs` with an optional interactive `ConfirmHandler` callback so TTY CLI runs (and later the desktop GUI) can prompt the user for `confirm.request` actions (sending, deleting, quitting, closing tabs) while preserving fail-closed auto-denial when non-interactive or timed out.

**Acceptance criteria:**
- [x] `Client` supports an interactive `ConfirmHandler` callback alongside `ConfirmPolicy::Deny` (default for non-TTY/headless) and `Approve` (tests only).
- [x] `freefall-linux` in an interactive TTY displays the action summary and timeout, requiring explicit `y`/`yes` (defaulting to Deny on empty/EOF/timeout/Ctrl+C).
- [x] Non-TTY runs continue to auto-deny every `confirm.request`.
- [x] Unit tests verify approve, deny, timeout, and Esc-twice stop-during-confirm behavior.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-client-core -p freefall-linux`
- [x] Build succeeds: `cargo clippy --locked --manifest-path clients/Cargo.toml --workspace --all-targets -- -D warnings`
- [x] Unit check: `confirm_handler_controls_approval_and_escape_twice_still_denies` and `parse_confirm_answer_requires_explicit_yes` pass

**Dependencies:** None

**Files likely touched:**
- `clients/core/src/safety.rs`
- `clients/core/src/session.rs`
- `clients/core/src/runner.rs`
- `clients/linux/src/lib.rs`

**Estimated scope:** Medium (4 files)

---

### Task 7: Unlock and E2E-test Linux Drive mode (X11 XTest & Wayland RemoteDesktop)

**Description:** Add an explicit Drive-mode opt-in flag/consent flow (`--allow-drive` plus interactive consent confirmation) to `clients/core/src/runner.rs` and verify the existing Linux `XTestInput` (`x11.rs`) and `RemoteInput` (`portal_dbus.rs`) backends end-to-end: modifier-held guard, held-key release on double-`Esc`/user takeover/drop, and Private-mode on-target bounds enforcement.

**Acceptance criteria:**
- [x] `--mode drive` remains refused unless explicitly opted in with `--allow-drive` AND a verified stop monitor is active.
- [x] Xvfb E2E test verifies Private Drive off-target refusal, agent-held modifier tracking, and held-key release on `let_go()`/drop.
- [x] `x11::XTestInput` and `portal_dbus::RemoteInput` track held keys/buttons (`plan::Held`), release them on mid-batch error/stop/drop, and `XTestInput` refuses clicks outside target window bounds in Private Drive mode.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-client-core -p freefall-linux`
- [x] E2E passes: `FREEFALL_PYTHON="$(pwd)/.venv/bin/python" clients/linux/scripts/e2e.sh`
- [x] Clippy passes: `cargo clippy --locked --manifest-path clients/Cargo.toml --workspace --all-targets -- -D warnings`

**Dependencies:** Task 5, Task 6

**Files likely touched:**
- `clients/core/src/runner.rs`
- `clients/linux/src/x11.rs`
- `clients/linux/src/portal_dbus.rs`
- `clients/linux/tests/xvfb_e2e.rs`

**Estimated scope:** Medium (4 files)

---

### Task 8: Harden manual `freefall serve` auth and `runs/` permissions

**Description:** Address the two local-host security risks identified during audit: warn clearly (and support `--require-owner-token` / automatic token file option) when `freefall serve` is launched manually without `FREEFALL_OWNER_TOKEN`, and verify/tighten permissions on an existing `runs/` directory when `Telemetry` opens a log file.

**Acceptance criteria:**
- [x] `freefall serve` prints a clear warning on stderr if started without `FREEFALL_OWNER_TOKEN`, explaining that any local user/process can connect to loopback port 8765.
- [x] `Telemetry` checks existing `runs/` directory permissions on POSIX, safely tightens read-only-to-others modes to `0o700`, refuses group/world-writable directories (`PermissionError`), and opens log files with `O_NOFOLLOW`.
- [x] Unit tests cover permission tightening, writable-dir refusal, and owner-token warning behavior.

**Verification:**
- [x] Tests pass: `.venv/bin/python -m pytest tests/test_serve_and_telemetry_hardening.py tests/test_server.py tests/test_safety_tasks_capture.py`
- [x] Manual check: Verified warning emitted on stderr when `FREEFALL_OWNER_TOKEN` is unset and suppressed when set

**Dependencies:** None

**Files likely touched:**
- `src/freefall/cli.py`
- `src/freefall/telemetry.py`
- `tests/test_server.py`

**Estimated scope:** Small (2-3 files)

---

### Checkpoint 2: Security & Safety Hardening
- [x] Xvfb E2E proves password blackout + Drive mode safety + held-key release (`clients/linux/scripts/e2e.sh`)
- [x] Interactive confirmation works in TTY and fails closed in non-TTY (and denies on Esc twice)
- [x] Phase 2 Python tests, workspace clippy `-D warnings`, Rust client tests, and release build pass

---

## Phase 3: Voice, Push-to-Talk & Audio Streaming

### Task 9: Add `audio_in`/`voice_out` binary frames and Live events to `clients/core`

**Description:** Extend `clients/core/src/session.rs` and `clients/core/src/media.rs` to send `audio_in` PCM16 24 kHz mono binary frames (kind `2`), `input.audio.end`, `live.start`/`live.stop`, and receive `voice_out` binary frames (kind `3`) plus `live.state`/`live.transcript`/`live.activity` envelopes, validated against `protocol/freefall-protocol.v1.json`.

**Acceptance criteria:**
- [x] `Client` exposes `send_audio_pcm16(&[i16])`, `end_audio()`, `start_live()`, `stop_live()`, and a `set_voice_out` callback.
- [x] `session.create` advertises `voice.out` and `live` capabilities only when enabled in `ClientConfig`.
- [x] Protocol spec tests (`test_protocol_spec.py`, `freefall-protocol --test spec`, `freefall-client-core --test spec`) and `clients/core` unit tests pass.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-client-core -p freefall-protocol`
- [x] Protocol check: `.venv/bin/python -m pytest tests/test_protocol_spec.py`

**Dependencies:** None

**Files likely touched:**
- `clients/core/src/media.rs`
- `clients/core/src/session.rs`
- `clients/core/src/backend.rs`
- `clients/core/src/fakes.rs`

**Estimated scope:** Medium (4 files)

---

### Task 10: Implement Linux microphone capture and audio playback backend

**Description:** Implement a Linux audio capture & playback module in `clients/linux/src/audio.rs` (24 kHz mono PCM16 capture for `audio_in`, 24 kHz mono PCM16 playback for `voice_out`, WAV parser/resampler for `--voice-file` & offline tests, and immediate stop on `Esc`/PTT) using Ubuntu-native PipeWire (`pw-cat`), PulseAudio (`parec`/`paplay`), or ALSA (`arecord`/`aplay`) with zero extra C build dependencies.

**Acceptance criteria:**
- [x] Captures from default PipeWire/PulseAudio/ALSA input device and emits 24 kHz mono PCM16 chunks only while active; closes immediately on `stop()` / `Drop`.
- [x] Plays `voice_out` PCM16 streams cleanly and aborts playback immediately on `stop()` / `Drop`.
- [x] Reports clear error messages when no audio tool is available; unit tests cover command selection, carry-byte PCM16 decoding, and stereo/sample-rate WAV resampling.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-linux`
- [x] Build succeeds: `cargo clippy --locked --manifest-path clients/Cargo.toml --workspace --all-targets -- -D warnings`
- [x] Verified `pw-cat`, `parec`, `paplay`, `arecord`, and `aplay` are present on Ubuntu 26.04

**Dependencies:** Task 9

**Files likely touched:**
- `clients/Cargo.toml`
- `clients/linux/Cargo.toml`
- `clients/linux/src/audio.rs` (new)
- `clients/linux/src/lib.rs`

**Estimated scope:** Medium (4 files)

---

### Task 11: Add Linux push-to-talk hotkey listener and local STT end-to-end wiring

**Description:** Extend the Linux input monitor (`x11.rs` XInput2 and `portal_dbus.rs` `GlobalShortcuts`) with a configurable push-to-talk shortcut (default `Ctrl+Space` or `Super+Space` to avoid desktop layout conflicts), wire `freefall-linux --voice` to stream PTT audio to the brain, and verify offline transcription on Ubuntu with `parakeet:v3` (ONNX) and `whisper-local`.

**Acceptance criteria:**
- [x] Holding the PTT shortcut opens the mic, streams `audio_in`, and sends `input.audio.end` on release; releasing stops capture immediately.
- [x] Pressing `Esc` or the PTT shortcut cancels any active spoken reply.
- [x] Works offline with `freefall serve --stt parakeet:v3` / `--stt whisper-local` / `--stt fake:...` on Ubuntu X11.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-linux`
- [x] End-to-end check: Real Python brain (`freefall serve --provider fake:demo --decider local --stt "fake:scroll down"`) + `freefall-linux --fake --yes --voice-file ...` streamed 24,000 PCM16 samples and completed with exit 0 and zero cloud calls

**Dependencies:** Task 10

**Files likely touched:**
- `clients/linux/src/monitor.rs`
- `clients/linux/src/x11.rs`
- `clients/linux/src/portal_dbus.rs`
- `clients/linux/src/lib.rs`

**Estimated scope:** Medium (4 files)

---

### Checkpoint 3: Voice & Push-to-Talk
- [x] Offline PTT (`whisper-local`, `parakeet:v3`, and `fake:...` E2E verified) executes instant commands and planner tasks on Ubuntu
- [x] Spoken reply playback cancels cleanly on single `Esc`, double `Esc`, or new PTT press
- [x] `make test-clients` and `make test-protocol` equivalents pass cleanly

---

## Phase 4: Native Linux Desktop App & Overlay

### Task 12: Create `clients/linux-app` tray indicator, quick-ask popover, and brain supervisor

**Description:** Add a new Rust workspace crate `clients/linux-app` providing a native Ubuntu desktop app: a `StatusNotifierItem` (AppIndicator) system tray icon showing live sharing state (`"Screen → <Provider>"` / `"Idle"`), a popover window with a quick-ask text field, Dry-run/Background/Drive/Guide mode selector, active task status + Stop button, and automatic brain process management (`FREEFALL_OWNER_TOKEN`, auto-port fallback when 8765 is busy, clean shutdown).

**Acceptance criteria:**
- [x] Tray icon renders in Ubuntu GNOME (AppIndicator), KDE Plasma, and LXQt panels (`org.kde.StatusNotifierItem` registered live on Ubuntu LXQt: `tray_registered=true`) and shows current sharing/provider status.
- [x] Popover submits text tasks, switches modes while idle, displays running task steps, and stops tasks cleanly.
- [x] Automatically starts and owns the local brain subprocess with a fresh 32-byte `FREEFALL_OWNER_TOKEN` and terminates it cleanly on quit.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-linux-app` (11 passed)
- [x] Build succeeds: `cargo build --locked --release --manifest-path clients/Cargo.toml -p freefall-linux-app`
- [x] Live check: `freefall-linux-app --smoke-test` (`owns_process=true tray_registered=true`) and `--ask "scroll down"` verified HMAC brain ownership and clean process exit on Ubuntu 26.04 LXQt

**Dependencies:** Task 6, Task 9

**Files likely touched:**
- `clients/Cargo.toml`
- `clients/linux-app/Cargo.toml` (new)
- `clients/linux-app/src/main.rs` (new)
- `clients/linux-app/src/tray.rs` (new)
- `clients/linux-app/src/brain.rs` (new)

**Estimated scope:** Medium (5 files)

---

### Task 13: Add Onboarding, Settings UI, and Secret Service (`org.freedesktop.secrets`) key storage

**Description:** Build the first-run onboarding flow ("See it work first" safe dry run, model/local Ollama/Demo picker, explicit privacy disclosure consent, and Linux prerequisite checks) and Settings panel (Models, Voice/PTT shortcut, Privacy whole-screen vs Private mode, Safety confirmations & Drive opt-in). Store API keys securely in the user's desktop keyring via D-Bus `org.freedesktop.secrets` (`zbus`) and pass them only via child brain env vars.

**Acceptance criteria:**
- [x] API keys are saved/read via `org.freedesktop.secrets` (GNOME Keyring / KWallet / Secret Service) with memory-only fallback when absent, and never written to config files or logs.
- [x] Changing model or saving a key restarts the managed brain cleanly.
- [x] Explicit disclosure screen must be accepted before any real screen frame is ever captured.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-linux-app` (15 passed)
- [x] Smoke test verifies graceful Secret Service check, disclosure gate (`disclosure_accepted=false`), and zero plaintext keys on disk

**Dependencies:** Task 12

**Files likely touched:**
- `clients/linux-app/src/secrets.rs` (new)
- `clients/linux-app/src/onboarding.rs` (new)
- `clients/linux-app/src/settings.rs` (new)
- `clients/linux-app/src/config_ui.rs` (new)

**Estimated scope:** Medium (4 files)

---

### Task 14: Build interactive confirmation pill and floating companion status overlay

**Description:** Implement a click-through transparent overlay window (X11 override-redirect + input shape; Wayland `zwlr-layer-shell-v1` with compositor-safe fallback) displaying the Freefall companion states (Idle, Listening, Thinking, Working, Paused, Error, Done) and an interactive Confirmation Pill (`confirm.request`) with countdown timer, Cancel, and Now buttons.

**Acceptance criteria:**
- [x] Confirmation pill appears above active windows (`override_redirect` X11 overlay), never steals focus preemptively before user interaction, enforces a 250ms arming delay so it cannot self-approve from stray clicks/keystrokes, and auto-denies on timeout or `Esc`.
- [x] Companion reflects live session state transitions (`Listening`, `Thinking`, `Working`, `Paused`, `Error`, `Done`) and uses an empty X11 `Shape` (`SK::INPUT`) region when non-interactive so pointer clicks pass straight through.
- [x] Unit tests cover confirmation pill state machine, bridge fail-closed semantics, and timeout auto-denial.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-linux-app` (19 passed)
- [x] Clippy passes: `cargo clippy --locked --manifest-path clients/Cargo.toml --workspace --all-targets -- -D warnings`

**Dependencies:** Task 6, Task 12

**Files likely touched:**
- `clients/linux-app/src/overlay.rs` (new)
- `clients/linux-app/src/confirm_ui.rs` (new)
- `clients/linux-app/src/companion.rs` (new)

**Estimated scope:** Medium (3-4 files)

---

### Task 15: Implement `draw` capability for Guide mode annotations and answer cards

**Description:** Implement the `x-draw` specification from `protocol/freefall-protocol.v1.json` in `clients/core` and `clients/linux-app`: render boxes/highlights, circles, ellipses, arrows, strokes, numbered steps, labels, ink pen/marker, and markdown answer cards on the Linux overlay; advertise `draw` capability; clear all drawings on single `Esc` (emitting `draw.event` cleared); refuse drawing over password fields (`draw_secure_field`); enforce drawing limits (`24` total / `8` kept).

**Acceptance criteria:**
- [x] `clients/linux-app` advertises `draw` capability and passes protocol spec tests (`test_protocol_spec.py`, `freefall-protocol --test spec`, `freefall-client-core --test spec`) with `x-draw.x-todo.linux` updated in `protocol/freefall-protocol.v1.json`.
- [x] Single `Esc` clears drawings and sends `draw.event` (`kind: "cleared"`, `by: "user"`); double `Esc` still stops everything.
- [x] Drawings over AT-SPI `ROLE_PASSWORD_TEXT` bounds are refused with `draw_secure_field` and board caps at `24` total / `8` kept (`draw_limit`).
- [x] Guide mode refuses every input-posting command regardless of what the brain sends.

**Verification:**
- [x] Tests pass: `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-protocol -p freefall-client-core -p freefall-linux -p freefall-linux-app` and `.venv/bin/python -m pytest tests/test_protocol_spec.py`
- [x] Unit checks: `guide_mode_allows_draw_refuses_input_and_single_esc_emits_draw_event`, `board_refuses_secure_field_overlap_and_enforces_24_total_8_kept`, `render_board_draws_shapes_and_answer_cards_cleanly` pass

**Dependencies:** Task 5, Task 14

**Files likely touched:**
- `protocol/freefall-protocol.v1.json`
- `clients/core/src/session.rs`
- `clients/linux-app/src/draw.rs` (new)
- `clients/linux-app/src/overlay.rs`

**Estimated scope:** Medium (4 files)

---

### Checkpoint 4: Full Desktop App Parity
- [x] Full desktop loop (`freefall-linux-app`: StatusNotifierItem tray `tray_registered=true`, Quick-Ask/Settings/Onboarding popover, managed brain with HMAC proof, confirmation pill, click-through companion overlay, Guide `draw` capability + `draw.event`) verified on Ubuntu
- [x] Protocol spec (`tests/test_protocol_spec.py`, `freefall-protocol`, `freefall-client-core`) and all Rust client tests pass (`cargo clippy -D warnings` + `cargo fmt --check`)
- [x] Zero plaintext API keys on disk (Secret Service keyring + memory-only fallback verified)

---

## Phase 5: Wayland Runtime Verification & Ubuntu Packaging

### Task 16: Add headless Wayland + PipeWire portal E2E test harness

**Description:** Add a Linux Wayland E2E test script (`clients/linux/scripts/e2e-wayland.sh`) using a headless Wayland compositor (e.g., `sway`/`weston` headless backend) + `pipewire` + `xdg-desktop-portal` to exercise `portal_dbus.rs` and `pw.rs` at runtime in CI, and fix any Ubuntu GNOME/KDE/Wayland compatibility bugs uncovered.

**Acceptance criteria:**
- [x] `clients/linux` compiles and runs with `--features pipewire` in Linux CI (`clients/linux/scripts/e2e-wayland.sh` wired into `.github/workflows/ci.yml` `linux-e2e` job).
- [x] Runtime D-Bus portal E2E test (`clients/linux/tests/wayland_portal_e2e.rs`) verifies ScreenCast, RemoteDesktop, GlobalShortcuts (stop + PTT), PipeWire serial matching, PortalCapture redaction, and RemoteInput held-key release over a real private D-Bus session.
- [x] Documented Ubuntu 24.04 & 26.04 (X11 + Wayland) test matrix in `clients/linux/scripts/e2e-wayland.sh`.

**Verification:**
- [x] Clippy passes: `cargo clippy --locked --manifest-path clients/Cargo.toml --workspace --all-targets -- -D warnings`
- [x] E2E passes: `clients/linux/scripts/e2e-wayland.sh` (`wayland_portal_e2e_screencast_remote_input_and_global_shortcuts` passed in 0.16s)

**Dependencies:** Task 7, Task 10

**Files likely touched:**
- `clients/linux/scripts/e2e-wayland.sh` (new)
- `clients/linux/src/pw.rs`
- `clients/linux/src/portal_dbus.rs`
- `.github/workflows/ci.yml`

**Estimated scope:** Medium (4 files)

---

### Task 17: Add Linux support to `scripts/install.sh`, `Makefile`, Ubuntu `.deb`, and `systemd --user`

**Description:** Remove the macOS-only guard from `scripts/install.sh` (supporting Linux source builds cleanly), add Linux targets (`make linux-app`, `make deb-linux`) to `Makefile`, update `build-appimage.sh` to bundle `freefall-linux-app` + `freefall-linux`, and add an Ubuntu `.deb` packaging script with proper dependencies (`libpipewire-0.3-0t64 | libpipewire-0.3-0`, `at-spi2-core`), desktop entry, icon, and optional `freefall-brain.service` (`systemd --user`).

**Acceptance criteria:**
- [x] `scripts/install.sh` works on Ubuntu without failing `"Freefall runs on macOS only."` (`scripts/install.sh --brain` ran in 8s and recorded `~/.config/freefall/brain.json`).
- [x] `clients/linux/packaging/build-deb.sh` produces a clean, zero-leak `.deb` (`freefall_0.3.0_amd64.deb`, 1.8 MB) installing `freefall-linux`, `freefall-linux-app`, `ai.freefall.app.desktop`, `freefall.svg`, and optional `freefall-brain.service` (`systemd --user`).
- [x] `build-appimage.sh` and `AppRun` bundle `freefall-linux-app` alongside `freefall-linux` (`Freefall.AppImage app`) with zero `$HOME`/`$ROOT` path leaks.

**Verification:**
- [x] Build succeeds: `scripts/install.sh --brain` and `clients/linux/packaging/build-deb.sh --no-pipewire` both succeeded with `dpkg-deb --info` & `--contents` verified
- [x] Shell syntax passes: `sh -n` / `bash -n` across `install.sh`, `AppRun`, `build-deb.sh`, `build-appimage.sh`, `e2e-wayland.sh`

**Dependencies:** Task 12

**Files likely touched:**
- `scripts/install.sh`
- `Makefile`
- `clients/linux/packaging/build-appimage.sh`
- `clients/linux/packaging/build-deb.sh` (new)
- `clients/linux/packaging/freefall-brain.service` (new)

**Estimated scope:** Medium (5 files)

---

### Checkpoint 5: Release Ready
- [x] Full verification passed on Ubuntu 26.04: `cargo fmt --check`, workspace `cargo clippy -D warnings`, full Rust workspace tests (all 8 crates + `brain_e2e`), Xvfb E2E (`e2e.sh`), Wayland portal D-Bus E2E (`e2e-wayland.sh`), full Python brain test suite (including Linux UPG `umask 0002` fix in `chatgpt._safe_owner`), and live `freefall doctor`
- [x] Packaging verified: `scripts/install.sh --brain` and zero-leak `.deb` (`freefall_0.3.0_amd64.deb`, 1.8 MB) built and verified (`dpkg-deb --info` & `--contents`); `build-appimage.sh` + `AppRun` updated to bundle `freefall-linux-app`
- [x] `README.md`, `SECURITY.md`, and `clients/README.md` updated to promote Linux from preview to supported
