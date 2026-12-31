# Phase 0 spike

Streams this Mac's screen to a browser and measures the delay of every frame.
Throwaway code: it exists to test the design, not to be used.

```sh
cd spike
cargo run --release                    # real screen, this Mac only
cargo run --release -- --lan           # allow another device on the network
cargo run --release -- --source test   # moving pattern, no permission needed
```

Open the printed link. macOS must allow your terminal under Privacy & Security >
Screen & System Audio Recording.

**With `--lan`, the page, link token and connection setup use plain HTTP.** Someone
watching the network could copy the link and see the screen. Use it only on a network
you trust, and stop it afterwards. Real pairing replaces this in Phase 1.

Results: [docs/PHASE-0.md](../docs/PHASE-0.md)
