# Implementation Plan: Full Linux (Ubuntu) Support for Freefall

## Overview

Freefall v0.3.0 already has a cross-platform Python brain (`src/freefall/`) and a working Rust headless Linux CLI preview (`clients/linux/`) with X11 capture/AT-SPI/XInput2 and Wayland portal/PipeWire backends. However, Linux currently suffers from macOS fallthrough bugs in the Python CLI (`local_platform()`, `freefall doctor`), missing core client capabilities (`open`, multi-monitor Private matching, interactive confirmations, Drive mode unlock, audio streaming), a visual password-redaction privacy gap, and no native desktop UI or Ubuntu packaging.

This plan resolves the codebase gaps incrementally across five vertically-sliced phases—starting with immediate Linux correctness and safety fixes, then adding voice/push-to-talk, a native desktop tray/popover and overlay app, and finally Wayland runtime verification and Ubuntu `.deb`/AppImage packaging.

## Architecture Decisions

1. **Extend Freefall's existing split architecture (Python Brain + Rust Linux Client):** Keep `src/freefall/` as the model-agnostic planner/decider/safety-gate brain and `clients/core` + `clients/linux` as the memory-safe OS layer communicating over `protocol/freefall-protocol.v1.json` (`ws://127.0.0.1:8765/v1/session`). Avoid duplicating planner or safety logic.
2. **Protocol-first parity:** Every capability added to Linux (`confirm.reply`, `audio_in`/`voice_out`, `live.*`, `draw`, `routines`) must validate against `protocol/freefall-protocol.v1.json` via `make test-protocol`.
3. **Fail-closed privacy on Linux:** Close the macOS-vs-Linux privacy gap before unlocking Drive mode or shipping a desktop GUI by adding AT-SPI-backed visual password-field blackout in `clients/linux/src/pixels.rs` (masking `ROLE_PASSWORD_TEXT` extents before JPEG encoding, and refusing frames if the focused password field cannot be bounded).
4. **Native Linux GUI stack (GTK4 + StatusNotifierItem / D-Bus):** Build the desktop shell as a separate workspace crate (`clients/linux-app`) reusing `freefall-client-core` and `freefall-linux` backends so the headless `freefall-linux` binary stays small and dependency-light for CI, SSH/Xvfb, and AppImage CLI usage. Use `org.kde.StatusNotifierItem` over `zbus` (works on Ubuntu GNOME with AppIndicator, KDE Plasma, and LXQt) and `org.freedesktop.secrets` over `zbus` for keyring storage without adding heavy C dependencies where pure Rust suffices.
5. **Dual display-server support (X11 + Wayland) with graceful degradation:** X11 (e.g., LXQt, Xorg Ubuntu sessions) uses X11 Composite/Damage, XTest, XInput2, and override-redirect transparent overlay windows. Wayland (default Ubuntu GNOME/KDE) uses `xdg-desktop-portal` (`ScreenCast`, `RemoteDesktop`, `GlobalShortcuts`) + PipeWire, with `zwlr-layer-shell-v1` (where supported) and compositor-safe popup fallbacks on GNOME Mutter.
6. **Exact dependency pinning:** Follow repository policy (`=x.y.z` in `Cargo.toml`, `--locked`, exact `==` pins in `pyproject.toml`, offline unit tests via OS-seam fakes).

## Dependency Graph

```text
Phase 1: Linux Core & CLI Fixes
  ├── Task 1: local_platform() & Python OS fallthrough audit
  ├── Task 2: Linux-native `freefall doctor` (depends on Task 1)
  ├── Task 3: Linux multi-monitor Private-mode display selection
  └── Task 4: Linux `open` command backend (.desktop + xdg-open)
          │
Phase 2: Security, Privacy & Interactive Safety
  ├── Task 5: Visual password-field blackout on Linux frames
  ├── Task 6: Interactive ConfirmHandler in core + terminal prompt
  ├── Task 7: Unlock & E2E-verify Linux Drive mode (depends on Tasks 5, 6)
  └── Task 8: Harden manual `freefall serve` & `runs/` permissions
          │
Phase 3: Voice, Push-to-Talk & Audio Streaming
  ├── Task 9: Audio/Live media transport in `clients/core`
  ├── Task 10: Linux mic capture & playback (PipeWire/PulseAudio) (depends on Task 9)
  └── Task 11: Push-to-talk hotkey & local ONNX/Whisper STT wiring (depends on Task 10)
          │
Phase 4: Native Linux Desktop App & Overlay
  ├── Task 12: Desktop tray + popover shell (`clients/linux-app`) (depends on Tasks 6, 9)
  ├── Task 13: Onboarding, Settings & Secret Service keyring (depends on Task 12)
  ├── Task 14: Interactive confirmation pill & companion status overlay (depends on Tasks 6, 12)
  └── Task 15: Guide mode `draw` capability & overlay rendering (depends on Tasks 5, 14)
          │
Phase 5: Wayland Verification & Ubuntu Packaging
  ├── Task 16: Headless Wayland + PipeWire CI E2E suite (depends on Tasks 7, 10)
  └── Task 17: Linux `install.sh`, Makefile targets, `.deb` & systemd user service (depends on Task 12)
```

## Task List

Detailed tasks with acceptance criteria, verification commands, and file scopes are tracked in [`tasks/todo.md`](todo.md).

### Phase 1: Linux Core Bugs & CLI Parity
- [x] Task 1: Fix `local_platform()` and Python `win32`/`darwin` fallthroughs for Linux
- [x] Task 2: Implement Linux-native diagnostics in `freefall doctor`
- [x] Task 3: Fix Linux multi-monitor Private-mode display selection
- [x] Task 4: Implement `open` command backend for Linux apps, URLs, and folders

### Checkpoint 1: Linux Core & CLI Parity
- [x] Phase 1 Python tests, `make test-linux`, `make test-protocol`, and `make e2e-linux` pass cleanly
- [x] `freefall doctor` prints accurate Linux/Ubuntu diagnostics with zero macOS Quartz errors

### Phase 2: Linux Security, Privacy & Interactive Safety
- [x] Task 5: Add AT-SPI-backed visual password-field blackout to Linux screen capture
- [x] Task 6: Add interactive confirmation callback seam to `clients/core` and terminal prompt in `freefall-linux`
- [x] Task 7: Unlock and E2E-test Linux Drive mode (X11 XTest & Wayland RemoteDesktop) with safety guards
- [x] Task 8: Harden manual `freefall serve` auth warnings and `runs/` directory permissions

### Checkpoint 2: Security & Safety Hardening
- [x] Password fields are visually blacked out in Xvfb E2E screenshots before JPEG encoding
- [x] Drive mode releases held keys on double-`Esc`, user takeover, and process exit
- [x] Confirmations can be approved/denied interactively; non-TTY runs still fail closed (deny)

### Phase 3: Voice, Push-to-Talk & Audio Streaming
- [x] Task 9: Add `audio_in`/`voice_out` binary streaming and Live session events to `clients/core`
- [x] Task 10: Implement Linux microphone capture and audio playback backend
- [x] Task 11: Add Linux push-to-talk hotkey listener and wire local STT (`parakeet:v3` / `whisper-local`)

### Checkpoint 3: Voice & Push-to-Talk
- [x] Push-to-talk audio streams to brain and transcribes offline with `parakeet:v3`, `whisper-local`, or `fake:` E2E
- [x] Spoken replies play locally and stop immediately on `Esc` or PTT press

### Phase 4: Native Linux Desktop App & Overlay
- [x] Task 12: Create `clients/linux-app` tray indicator, quick-ask popover, and brain supervisor
- [x] Task 13: Add Onboarding, Settings UI, and Secret Service (`org.freedesktop.secrets`) key storage
- [x] Task 14: Build interactive confirmation pill and floating companion status overlay
- [x] Task 15: Implement `draw` capability for Guide mode annotations and answer cards

### Checkpoint 4: Full Desktop App Parity
- [x] Full desktop loop works on Ubuntu: tray -> ask/PTT -> confirm -> act/guide -> overlay/draw -> stop
- [x] API keys stay in GNOME Keyring / Secret Service (or session memory when unavailable) and never touch disk in plaintext

### Phase 5: Wayland Runtime Verification & Ubuntu Packaging
- [x] Task 16: Add real Wayland + PipeWire portal E2E harness and resolve GNOME/KDE/LXQt edge cases
- [x] Task 17: Add Linux support to `scripts/install.sh`, `Makefile`, Ubuntu `.deb`, and `systemd --user` unit

### Checkpoint 5: Release Ready
- [x] Full Linux verification (Python brain + UPG fix, Rust workspace, protocol spec, Xvfb E2E, Wayland portal E2E, zero-leak `.deb` & `install.sh`) passes on Ubuntu 26.04
- [x] Ubuntu `.deb` (`freefall_0.3.0_amd64.deb`), AppImage desktop bundling, `README.md`, `SECURITY.md`, and `clients/README.md` updated for full Linux support

## Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| **GNOME Wayland lacks `zwlr-layer-shell-v1`**, restricting always-on-top click-through overlays for Guide/Companion | High | Design overlay backend with pluggable surface strategy: X11 override-redirect (`Shape` click-through), `wlr-layer-shell` on wlroots/KDE/niri, and fallback notification/HUD popover + GNOME Shell extension option on Mutter. |
| **Wayland GlobalShortcuts & RemoteDesktop portal inconsistency** across Ubuntu GNOME, KDE, and LXQt | High | Keep fail-closed stop-monitor requirement for acting modes; surface exact portal error messages; test on X11, GNOME Wayland, and a wlroots compositor in Phase 5. |
| **Visual password blackout reliability in Chromium/Electron/Firefox** on Linux AT-SPI | High | Enable accessibility flag hints in `freefall doctor`; fail closed (hold frame) when focused element is a password field whose bounds cannot be read; document browser caveats clearly in `SECURITY.md`. |
| **PipeWire dynamic library ABI differences** across Ubuntu 22.04/24.04/26.04 (`libpipewire-0.3-0` vs `libpipewire-0.3-0t64`) | Medium | Keep `libpipewire` dynamically loaded/checked in launcher, build `.deb` per LTS series or use `dlopen` wrapper, and keep X11 usable even if PipeWire dev headers aren't present at source-build time. |
| **Crate dependency bloat / Cargo lock & license audit failures (`cargo-deny`)** for GUI + audio | Medium | Prefer pure-Rust crates already aligned with workspace (`zbus`, `x11rb`) and evaluate minimal GTK4 vs `iced`/`egui` bindings against `cargo-deny` before Phase 4 starts. |

## Open Questions

1. **Scope preference:** Do you want to land these changes directly into this Freefall repository (upstream-compatible PRs/commits), or maintain a separate Ubuntu-focused fork/app?
2. **Primary desktop environment target:** Your current machine runs **Ubuntu 26.04.1 LTS on X11 (LXQt)**. Should Phase 4 prioritize X11 (LXQt/XFCE/i3) first and add GNOME/KDE Wayland overlay support second, or target GNOME Wayland + X11 simultaneously?
3. **GUI toolkit preference for `clients/linux-app`:** Native **GTK4 + libadwaita (`gtk4-rs`)** (best Ubuntu/GNOME integration & accessibility, requires system GTK4 libs) vs. lightweight **Rust-native UI (`egui`/`iced` + `ksni` tray)** (fewer system C deps, easier AppImage bundling)?
4. **Voice priority:** Should Phase 3 prioritize offline on-device ONNX (`parakeet:v3` / `whisper:small` via Python brain) + `whisper-local`, or cloud Realtime/Live mode first?
