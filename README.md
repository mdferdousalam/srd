# SRD

Self-hosted remote desktop. View and control your own computers from another
computer or your phone, and manage them without opening the screen.

> **Status: early preview.** It works in automated tests on three systems, but has had
> little use on real devices. See [what is tested](#what-is-tested). Do not rely on it as
> your only way into a computer.

| | Can be controlled | Can control |
| --- | --- | --- |
| macOS | yes | yes |
| Windows | experimental | yes |
| Linux | experimental | yes |
| Android, iOS | no | yes |

## What it does

- Live screen, mouse, keyboard, several displays, copied text in both directions
- Processor, memory and disk use, processes, lock, sleep, restart, shut down
- Works across networks: directly when possible, otherwise through your own server
- **Verified end to end.** Paired devices check each other's keys, so not even the server
  can watch or join.
- **Never hidden.** A banner shows who is connected and lets you end it.
- **You decide.** Each device gets its own permissions, and you can remove it at any time.

Not there yet: file transfer, sound, terminal, Wake-on-LAN, and access before login.

## Set up

1. **Server.** Follow [deploy/README.md](deploy/README.md). You need a small Linux server and
   a domain. It gives you a one-time code.
2. **Computer to control.** Install SRD from the
   [releases](https://github.com/mdferdousalam/srd/releases). Choose *Set up sharing* and enter
   your server and the code.
3. **Your other device.** Install SRD there. On the first computer choose *Pair a device*, then
   scan the code or paste the link. Confirm on the first computer.

### Installing the preview

The preview has no Apple or Microsoft certificate, so both systems warn about it. Check your
download against `SHA256SUMS` first.

- **macOS (Apple silicon):** open it once, then allow it in *System Settings → Privacy &
  Security → Open Anyway*. To share your screen, also allow SRD under *Screen & System Audio
  Recording* and *Accessibility*. You have to allow it again after each update.
- **Windows:** choose *More info → Run anyway*.
- **Linux:** use the `.deb`, or make the `.AppImage` executable. Needs glibc 2.39 or newer, as in
  Ubuntu 24.04.
- **Android:** install the APK. Android asks you to allow the source.
- **iOS:** there is no download. Build it with Xcode and your own Apple ID:
  `pnpm install && cd apps/mobile && npx expo run:ios --device --configuration Release`

## What is tested

| | Automated | By hand |
| --- | --- | --- |
| Pairing, signatures, permissions, removal | yes, on macOS, Linux, Windows | |
| Desktop app against a real host, with a test picture | yes, on macOS, Linux, Windows | |
| Real screen capture and pointer movement | | one Mac |
| Phone app | iOS simulator, Android emulator (pairing) | |
| Clicking, typing, copied text on a real computer | | **not yet** |
| Two separate computers, relay over the internet | | **not yet** |
| Real Linux or Windows desktop being controlled | | **not yet** |
| Real phones | | **not yet** |

No outside security review has been done.

## Develop

Needs Rust, Node 22 or newer, and pnpm.

```sh
pnpm install
cargo test --workspace
cargo build -p srd-server -p srd-host && pnpm test
pnpm desktop                                       # run the desktop app
pnpm --filter @srd/desktop test:e2e                # drive it against a real host
```

[Architecture](docs/ARCHITECTURE.md) ·
[Protocol](docs/PROTOCOL.md) ·
[Threat model](docs/THREAT_MODEL.md) ·
[Plan](docs/PLAN.md)

## Licence

Source-available, not open source. Copyright (c) 2026 Md Ferdous Alam.

- **Personal and other noncommercial use:** free, under the
  [PolyForm Noncommercial License 1.0.0](LICENSE).
- **Commercial and enterprise use:** needs a [paid licence](COMMERCIAL.md).
