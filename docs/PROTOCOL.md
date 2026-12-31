# Protocol

Status: draft, version 1. `srd-proto` will be the source of truth once it exists.

## Conventions

- Messages are JSON, except file and terminal data, which are binary.
- Every message has a `type`. Receivers ignore unknown fields and answer unknown
  types with `error/unsupported`.
- Peers exchange `protocol: {min, max}` and use the highest shared version. With none
  in common, the session is refused with a clear "update required" error.
- Limits: 64 KiB per message, 16 KiB per binary chunk.

## Identity

Each device has an ECDSA P-256 key pair. P-256 is used because Apple's Secure Enclave,
Android Keystore and Windows TPM-backed keys all support it. The device ID is the
SHA-256 of the public key.

## Server connection

WebSocket over TLS at `/v1/ws`.

1. Server sends `challenge {nonce}`.
2. Device sends `auth {public_key, signature}` over
   `"srd-auth-v1" || server_name || nonce`.
3. Server replies `ready {presence, ice_servers}`.

A new device must first enrol with a token created by the server owner. This stops
strangers from using the server. Enrolment gives **no** access to any host.

| Message | Direction | Purpose |
| --- | --- | --- |
| `presence` | server → device | Paired device online or offline |
| `signal {to, body}` | both | Opaque relay between paired devices |
| `turn_credentials` | server → device | Short-lived credentials, 10 minutes |
| `error {code, message}` | server → device | |

## Pairing

1. The host shows a QR code: server address, host public key, and a random 128-bit
   secret that expires after 2 minutes and works once.
2. The controller scans it and sends its public key, name, and an HMAC-SHA-256, keyed
   with the secret, over both public keys.
3. The host verifies it, then asks the person at the host to confirm the name and
   choose permissions.
4. The host replies with its own HMAC over the same data plus the granted permissions.
   Both sides store each other's key.

Desktop controllers without a camera paste the same data as a text link. There is no
short typed code: a server could guess one offline.

## Starting a session

1. Controller sends `offer {session_id, timestamp, nonce, sdp, signature}`.
2. Host checks pairing, signature, freshness and replay, then sends
   `answer {session_id, offer_nonce, nonce, sdp, signature}`.
3. ICE candidates follow and are not signed.

Signatures cover a role label (`srd-offer-v1` / `srd-answer-v1`), both device IDs and
every other field. The SDP contains the DTLS fingerprint, so a server that swaps it
breaks the signature. Unsigned candidates are safe: they only change the route, and
DTLS still has to match the fingerprint.

## Channels

| Channel | Delivery | Carries |
| --- | --- | --- |
| video, audio | RTP | H.264, Opus |
| `control` | reliable, ordered | Hello, permissions, displays, quality, ping |
| `input` | reliable, ordered | Keys, buttons, scroll, text |
| `pointer` | unordered, no retransmit | Pointer movement |
| `clipboard` | reliable, ordered | Text |
| `manage` | reliable, ordered | Stats, power, processes, apps, volume, wake |
| `term` | reliable, ordered | Terminal |
| `file` | reliable, ordered, **second connection** | Files |

The second connection is negotiated over `control`.

## Input rules

- Keys are sent as physical USB HID codes with press or release. The host's own layout
  decides the character. Phone keyboards send `text` instead.
- Shortcut mapping (such as Cmd to Ctrl) happens in the controller and can be disabled.
- Positions are `display_id` plus x and y from 0 to 65535, so resolution changes do not
  matter.
- Pointer moves have a sequence number; older ones are dropped. Button messages include
  the position, so a lost move cannot misplace a click.
- On disconnect, or after 3 seconds without a ping, the host releases all held keys and
  buttons.

## Management

Requests have an `id`; replies repeat it.

| Request | Permission |
| --- | --- |
| `stats.subscribe {interval_ms}` | view |
| `power {lock, sleep, restart, shutdown}` | power |
| `wake {mac}` | power |
| `process.list` | view |
| `process.kill {pid, start_time}` | control |
| `app.launch {app_id}`, `volume.set` | control |

`start_time` prevents killing a different process that reused the PID. `app_id` comes
from a list the host supplies; it is never a command line.

## Files

`file.open {path, size, sha256}` → `file.accept {offset}` → chunks → `file.done`.

A non-zero `offset` resumes a transfer. Data goes to a temporary file, is checked
against the hash, then renamed into place. Existing files are never overwritten without
confirmation.

## Reconnect

After a network change, the controller tries an ICE restart. If that fails within 3
seconds, it starts a new signed session. The host checks permissions again each time.
