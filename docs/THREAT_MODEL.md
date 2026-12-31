# Threat model

SRD gives remote control of a computer. A serious flaw means someone else owns that
machine, so security is part of every phase.

## What we protect

Host control, screen contents, files, clipboard, keystrokes, device private keys.

## Trust

| Party | Trusted for |
| --- | --- |
| Host OS and its administrator | Everything |
| Paired controller | Only its granted permissions |
| `srd-server`, coturn, VPS provider | Availability only |
| Network | Nothing |

## Threats and defences

| Threat | Defence |
| --- | --- |
| Server is compromised and tries to intercept | Offers and answers are signed by paired keys and include DTLS fingerprints |
| Server adds its own device to a host | Pairing needs the QR secret and confirmation at the host |
| Old messages are replayed | Nonces, timestamps, used session IDs rejected |
| Pairing is guessed | 128-bit single-use secret, 2-minute expiry, rate limit |
| Someone sees the QR code | Matching codes on both devices, link works for one device only, sessions stop while pairing |
| Phone is stolen | Key in the system keystore, face, finger or code to open the app, remove at the host and with `srd-server remove` |
| Controller exceeds its permissions | `srd-service` checks every message, never the UI |
| Malicious data from a controller | Memory-safe parsing, size limits, fuzz tests |
| Malicious host attacks a controller | Electron sandbox and context isolation on, no remote content, host strings shown as text, received filenames sanitised |
| Local program talks to `srd-service` | IPC restricted by OS permissions, caller identity checked |
| Path tricks in file transfer | Resolved paths, symlink checks, runs as the user |
| TURN server abused as an open proxy | Short-lived credentials, private address ranges blocked |
| Malicious update or dependency | Signed releases, lockfiles, `cargo-deny`, CI audit |
| Used to spy on someone | Permanent visible indicator, local confirmation when pairing, no hidden mode |

## Permissions

`view`, `control`, `clipboard`, `files`, `power`, `terminal`. All start off and are
granted per device at the host.

- `terminal` can only be enabled at the host.
- `control` is close to full access: someone with mouse and keyboard can open a
  terminal themselves. The pairing screen must say so.
- Revoking a device ends its active session immediately.

## Known gaps in the preview

- The phone's key is stored encrypted but is used by the app itself, so malware that
  controls the unlocked phone could copy it. Hardware-held keys are planned.
- The six digits can be faked by someone who has both seen the QR code and controls the
  server.
- On Windows, another user of the same computer could block or imitate the local control
  pipe of the `srd-host` command line.
- The desktop app on Linux stores its key unencrypted if there is no system keyring.

## Logging

The host keeps a local log of pairings, sessions, permission changes, power actions,
killed processes and file names. Keystrokes, clipboard contents, terminal contents,
file contents and secrets are never logged.

The server stores public keys, device names, pairings and last-seen times. It can see
who connects to whom, when, and from which IP address.

## Not protected

- A host or controller already infected with malware
- An attacker with administrator rights on the host
- Traffic patterns visible to the server or network
- Server outages: existing direct sessions continue, new ones cannot start

## Before the first public release

- [ ] Independent review of pairing and session authentication
- [ ] Fuzzing of all parsers that read network input
- [ ] A private channel for reporting vulnerabilities
