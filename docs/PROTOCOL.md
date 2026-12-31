# Protocol

Status: version 1. `crates/srd-proto` is the source of truth for message types; TypeScript
types in `packages/protocol/generated` are generated from it.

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

1. Server sends `challenge {nonce, server_name}`.
2. Device sends `auth {public_key, signature, enrol_token}`, signing the nonce and the
   server name **it connected to**, so a login cannot be reused on another server.
3. Server replies `ready {online, ice_servers}`.

A new device must first enrol with a single-use token. The server owner creates the
first one; after that, any registered host can request a 2-minute token to place in its
pairing QR code. This stops strangers from using the server. Enrolment gives **no**
access to any host.

Each device tells the server which peers it accepts with `allow` and `revoke`. The server
relays signals and shows presence only when **both** sides accept each other. Pairing
messages are the exception and are limited to 5 a minute per connection.

TURN credentials last 10 minutes. `get_ice_servers` returns fresh ones.

Signed and authenticated data is always a list of length-prefixed fields that starts with
a label such as `srd-offer-v1`, so one kind of message can never pass as another.

## Pairing

1. The host shows a QR code: server address, host public key, a random 128-bit
   secret, and an enrolment token. All expire after 2 minutes and work once.
2. The controller scans it and sends its public key, name, and an HMAC-SHA-256, keyed
   with the secret, over both public keys.
3. The host verifies it. Both devices show six digits made from both public keys, and
   the person at the host confirms that they match and chooses permissions. A second
   device using the same link cancels the pairing. No session may run meanwhile, since a
   viewer could read the QR code.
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
| video | RTP | H.264 |
| `control` | reliable, ordered | Greeting, ping, displays, management |
| `input` | reliable, ordered | Keys, buttons, scroll, text |
| `pointer` | unordered, no retransmit | Pointer movement |
| `clipboard` | reliable, ordered | Text up to 48 KiB, both ways |

The controller creates the channels. It greets first with `hello`, and the host ignores
everything else until then. Before closing, the host sends `goodbye {reason}`.

Planned: Opus audio, `term` for the terminal, and `file` on a second connection.

## Input rules

- Keys are sent as physical USB HID codes with press or release. The host's own layout
  decides the character. Phone keyboards send `text` instead.
- Shortcut mapping (such as Cmd to Ctrl) happens in the controller and can be disabled.
- Positions run from 0 to 65535 across the selected display, so resolution changes do not
  matter.
- Pointer moves have a sequence number; older ones are dropped. Button messages include
  the position, so a lost move cannot misplace a click.
- On disconnect, or after 3 seconds without a ping, the host releases all held keys and
  buttons. After 20 seconds it ends the session.

## Management

A `request` has an `id`; its `response` repeats it.

| Action | Permission |
| --- | --- |
| `stats`, `processes` | view |
| `kill {pid, start_time}` | control |
| `power {lock, sleep, restart, shut_down}` | power |

`start_time` prevents killing a different process that reused the PID. A session without a
video track starts no capture, so management alone costs almost nothing.

Planned: Wake-on-LAN, launching apps from a list the host supplies, and volume.

## Files (planned)

`file.open {path, size, sha256}` → `file.accept {offset}` → chunks → `file.done`.

A non-zero `offset` resumes a transfer. Data goes to a temporary file, is checked
against the hash, then renamed into place. Existing files are never overwritten without
confirmation.

## Reconnect

After a network change, the controller tries an ICE restart. If that fails within 3
seconds, it starts a new signed session. The host checks permissions again each time.
