# Plan

Each phase ends with something that runs on real devices, and stops for approval.

## Design

- [x] Architecture, protocol, threat model and plan written
- [x] Design approved

## Phase 0: Spike (macOS)

Code from this phase may be thrown away.

- [x] Synthetic source → VideoToolbox → str0m → Chrome on the same Mac
- [ ] Real screen capture (needs macOS permission)
- [ ] Viewer on a second device over the network
- [x] Relay through coturn works
- [x] Measured on one Mac: latency, frame rate, CPU at 1080p ([results](PHASE-0.md))
- [x] Decision recorded: str0m

**Done when:** 1080p at 30 fps or better and under 80 ms on LAN, or a written reason
and a changed plan.

## Phase 1: Connect and view (macOS host)

- [x] `srd-proto`, generated TypeScript types, CI
- [x] `srd-server`: enrolment, presence, signalling, TURN credentials, Docker Compose
- [ ] Server deployed on a real VPS
- [x] Host program: device keys, local control, command line
- [x] Pairing, signed sessions, permissions, revocation
- [x] Desktop controller
- [x] Permission onboarding, session indicator, disconnect button

**Done when:** two machines on different networks connect, and tests prove that a
tampering server is rejected.

## Phase 2: Control

- [x] Mouse, keyboard, shortcut mapping
- [x] Multiple monitors, text clipboard
- [x] Adaptive bitrate, automatic reconnect
- [ ] Checked by hand: clicking, typing, layouts, clipboard and a second monitor on real computers
- [ ] Adaptive resolution; reconnect measured under 5 seconds

**Done when:** an hour of normal work is comfortable and no keys get stuck.

## Phase 3: Mobile

- [ ] Working Expo and WebRTC version set proven on both platforms
- [ ] QR pairing, app lock
- [ ] Trackpad and direct touch, zoom, scroll, right-click, key bar
- [ ] iOS background and resume

**Needs:** Android SDK and JDK, one Android phone, one iPhone.

## Phase 4: Manage from mobile

- [ ] Device list with live stats
- [ ] Lock, sleep, restart, shut down, Wake-on-LAN
- [ ] Processes, app launch, volume

## Phase 5: Daily use

- [ ] File transfer with resume, system audio
- [ ] Service and agent split, start at boot, unattended access, login window findings documented
- [ ] Terminal, audit log viewer

## Phase 6: Linux host

The portable path (software encoding, `xcap`, `enigo`) is written and tested with a test
picture only. It has not been used on a real Linux desktop.

- [ ] X11 capture and input
- [ ] Wayland through the portal, with saved consent
- [ ] VA-API and NVENC, software fallback
- [ ] Tested on Ubuntu GNOME and Fedora KDE

## Phase 7: Windows host

Same state as Linux: portable path only, never used on a real Windows PC.

- [ ] Service, session agent, capture, input, encoding
- [ ] UAC prompts and login screen

**Needs:** a physical Windows PC. A virtual machine cannot test GPU encoding properly.

## Phase 8: Release

- [ ] Signed installers and automatic updates
- [ ] App Store and Play Store, or direct installation
- [ ] Threat model release checklist
- [ ] Lawyer review of the licence and commercial terms
- [ ] Server deployment guide

**Needs:** Apple Developer Program membership and a Windows signing certificate.

## Main risks

| Risk | Response |
| --- | --- |
| str0m or its TURN pairing falls short | Decide in Phase 0; libwebrtc fallback |
| Apple refuses the persistent capture entitlement | Request early; support periodic prompts |
| Wayland consent does not persist | Test early in Phase 6; document X11 |
| Three hosts and two mobile systems is a lot | Finish macOS end to end before adding hosts |

## Approved decisions

1. Electron for the desktop controller instead of Tauri
2. Host order: macOS, Linux, Windows
3. Wayland login screen left out of the first release
4. QR or pasted link for pairing, with no short typed code
5. Free for noncommercial use (PolyForm Noncommercial 1.0.0); paid licence for
   commercial and enterprise use
