# Architecture

Status: approved design. Items marked **[verify]** are assumptions that a
phase must prove before later work depends on them.

## Overview

```
 Controller                    Server (one VPS)              Host
 Electron / React Native       srd-server + coturn           Rust
 ┌──────────────────┐  WSS   ┌──────────────────┐  WSS   ┌──────────────────┐
 │ UI + WebRTC      │───────▶│ presence, signals│◀───────│ srd-service      │
 └────────┬─────────┘        └──────────────────┘        │  keys, policy,   │
          │                                              │  WebRTC, audit   │
          │   WebRTC: direct, or relayed by coturn       └────────┬─────────┘
          └──────────────────────────────────────────────▶        │ local IPC
                                                         ┌────────┴─────────┐
                                                         │ srd-agent        │
                                                         │  capture, encode,│
                                                         │  input, files    │
                                                         └──────────────────┘
```

Media and commands never pass through `srd-server`. When a direct connection is
impossible, coturn relays packets it cannot decrypt.

## Components

| Component | Stack | Job |
| --- | --- | --- |
| `srd-proto` | Rust, TypeScript types generated from it | Message types, versioning |
| `srd-service` | Rust, privileged | Device keys, permissions, WebRTC, audit log, power actions |
| `srd-agent` | Rust, runs in the user's session | Capture, encode, input, clipboard, audio, files, terminal, tray indicator |
| `srd-server` | Rust, axum, SQLite | Device registry, presence, signalling, TURN credentials |
| `apps/desktop` | Electron, React, TypeScript | Desktop controller; host settings through local IPC |
| `apps/mobile` | React Native (Expo dev build) | Mobile controller |
| `packages/client` | TypeScript | Session, signalling and input logic shared by both apps |

### Today: one host process

`srd-host` currently does both jobs in one program that runs as the logged-in user. The
split below arrives with start-at-boot in Phase 5. Until then, access ends at logout.

The host's device key is in a file only that user can read, not yet in the system keystore.

The desktop app contains `srd-host` and runs it as `srd-host app`, controlled over standard
input and output. The host stops when the app stops, so it cannot run without its tray icon
and banner. Started from the command line, it shows a system notification instead.

### Why the host will be two processes

Services that start at boot cannot use the desktop, and desktop programs do not
survive logout. The service owns everything security-relevant. The agent does only
what the service tells it to.

Files and the terminal run in the agent **as the logged-in user**, never as root
or SYSTEM. A bug there must not become full control of the machine.

## Key decisions

### Desktop controller: Electron, not Tauri

Tauri uses the system webview. On Linux that is WebKitGTK, where WebRTC is
[disabled by default](https://bugs.webkit.org/show_bug.cgi?id=274711). A Tauri
controller would therefore need a separate native decoder, renderer and audio path.

Electron includes one tested WebRTC stack on all three systems and shares most
client code with mobile. The cost is a larger download and more memory. The host
stays in Rust, so an idle controlled machine does not run Electron.

### Host WebRTC: str0m

[str0m](https://github.com/algesten/str0m) provides ICE, DTLS, data channels, NACK
and bandwidth estimation. It leaves encoding to us, which suits hardware encoders.
It has no TURN client, and the host does not need one: the controller uses the relay and
the host sends to the relay's address. A host network that blocks all outgoing UDP is
not supported.

Phase 0 [confirmed](PHASE-0.md) this works with Chrome, directly and through coturn.

### Video: H.264

It has the widest hardware support across every target. AV1 and HEVC can be
negotiated later. Encoders run in low-latency mode: no B-frames, keyframes on
request, about one frame of buffering.

H.264 is patent-encumbered. Anyone distributing binaries must check their own
position. Hardware encoders come from the OS or GPU vendor; the software fallback is
OpenH264. x264 is excluded because it is GPL.

The same rule applies to every dependency: no GPL or AGPL code, since it would conflict
with selling commercial licences.

### Bulk transfer: a second peer connection

All data channels on one connection share a congestion window, so a large file could
delay input. File transfer opens its own connection on demand and closes it after.

### Fast path and portable path

macOS uses its own capture and hardware encoder. Linux and Windows start with portable
libraries and the OpenH264 software encoder at 30 fps. Hardware encoding for them comes in
Phases 6 and 7, behind the same interface.

## Platforms

| | macOS | Linux | Windows |
| --- | --- | --- | --- |
| Capture | ScreenCaptureKit | Wayland: portal + PipeWire. X11: XShm | Desktop Duplication |
| Input | CGEvent | Wayland: libei through the portal. X11: XTest | SendInput |
| Encode | VideoToolbox | VA-API, NVENC | Media Foundation, NVENC |
| System audio | ScreenCaptureKit | PipeWire | WASAPI loopback |
| Service | LaunchDaemon + LaunchAgent | systemd system + user units | SYSTEM service + per-session agent |
| Key storage | Keychain | Root-only file, TPM later | DPAPI / CNG |

### macOS limits

- The user must grant Screen Recording and Accessibility by hand. Onboarding detects
  each and opens the right settings page.
- macOS periodically asks users to reconfirm screen capture. Apple offers a
  [persistent capture entitlement](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.developer.persistent-content-capture)
  for VNC-type apps, but Apple must approve a request first. Approval is not
  guaranteed, so unattended access must be designed to work without it, with prompts.
- Login-window capture has mixed reports from developers **[verify]**.
- Nothing can connect at the FileVault unlock screen after a cold boot, because macOS
  has not started.

### Linux limits

- Wayland requires consent through the desktop portal. With `persist_mode = 2` it
  returns a single-use token that is replaced at each start, so the newest token must
  be saved every time.
- Persistence varies by desktop. KDE users have
  [reported](https://bugs.kde.org/show_bug.cgi?id=480235) tokens failing after reboot
  **[verify on current GNOME and KDE]**.
- The Wayland login screen is out of scope for the first release. X11 is the supported
  route for access before login.
- First targets: current Ubuntu LTS (GNOME) and Fedora KDE.

### Windows limits

- UAC prompts and the login screen are on a separate secure desktop that only
  SYSTEM-level processes can open. The service starts an agent there when Windows
  switches to it.
- Without that, input to elevated windows is dropped silently.
- Unsigned builds trigger SmartScreen warnings.

### Mobile limits

- iOS suspends background apps. A session pauses and resumes; it does not stay live.
- `react-native-webrtc` needs a custom build and does not run in Expo Go. Its Expo
  config plugin documents versions only up to SDK 56, so Phase 3 starts by proving a
  working set of versions **[verify]**.

## Management without the screen

Stats, power, processes and Wake-on-LAN use the same connection with no video track.
Capture and encoding do not start.

Wake-on-LAN needs a second SRD host awake on the same network, since a sleeping
machine cannot be reached from outside.

## Latency budget (LAN target: under 80 ms)

| Stage | Budget |
| --- | --- |
| Input to host | 5 ms |
| App redraw and display refresh | 17 ms |
| Capture | 10 ms |
| Encode | 10 ms |
| Network and pacing | 8 ms |
| Jitter buffer | 10 ms |
| Decode and present | 20 ms |
| **Total** | **80 ms** |

These are design targets, not measurements. Phase 0 replaces them with real numbers.

## Server deployment

Docker Compose runs `srd-server`, coturn and a TLS reverse proxy. Relayed 1080p video
uses several Mbit/s in each direction, so bandwidth, not CPU, sizes the VPS.
