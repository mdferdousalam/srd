# SRD

Self-hosted remote desktop. View and control your own computers from another
computer or your phone, and manage them (stats, power, processes, files) without
opening the screen.

> **Status: design stage.** There is no working software here yet. The documents
> below describe what will be built.

| | Hosts (controlled) | Controllers |
| --- | --- | --- |
| Platforms | macOS, Linux, Windows | macOS, Linux, Windows, Android, iOS |

Phones are controllers only.

## Principles

- **Self-hosted.** One small server handles connection setup and relay.
- **End-to-end authenticated.** Paired devices verify each other's keys, so the
  server cannot read or join a session.
- **Never hidden.** A host always shows when a session is active and can end it.
- **Deny by default.** The host enforces every permission, per device.

## Documents

- [Architecture](docs/ARCHITECTURE.md)
- [Protocol](docs/PROTOCOL.md)
- [Threat model](docs/THREAT_MODEL.md)
- [Plan](docs/PLAN.md)

## Licence

Source-available, not open source. Copyright (c) 2026 Md Ferdous Alam.

- **Personal and other noncommercial use:** free, under the
  [PolyForm Noncommercial License 1.0.0](LICENSE).
- **Commercial and enterprise use:** needs a [paid licence](COMMERCIAL.md).
