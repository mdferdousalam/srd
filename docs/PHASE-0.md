# Phase 0 results

Measured 2027-01-01 on an Apple M1 Pro, macOS 27.3, with Chrome 159 headless as the
viewer **on the same Mac**. The source was a synthetic moving pattern at 1920x1080.

| Run | Frame rate | Median delay | 95th percentile | Lost packets |
| --- | --- | --- | --- | --- |
| Direct, 60 fps | 60 | 30 ms | 33 ms | 0 |
| Direct, 30 fps | 30 | 47 ms | 51 ms | 0 |
| Through coturn, 60 fps | 60 | 39 ms | 41 ms | 0 |

A later direct 60 fps run over loopback measured 10 ms median and 12 ms at the 95th
percentile. Encoding and sending were unchanged; only the viewer's display time differed,
so treat 10 to 30 ms as the range for this setup.

Each row is from the last 2-second window of a run of about 15 seconds. The host used
about 9% of one CPU core at 60 fps.

Delay runs from the moment a frame is ready on the host to when the viewer expects to
display it. At 60 fps direct, encoding took about 8 ms, sending 1 ms, and the viewer's
decoding and display about 22 ms.

## Not measured yet

- **Real screen capture.** macOS had not granted permission, so only the synthetic
  source has run. The capture code compiles but is untested.
- **A second device, or a real network.** There is no Wi-Fi delay or loss in these
  numbers.
- **Input delay.** Control arrives in Phase 2.
- **High bitrates.** The pattern compresses well, to under 2 Mbit/s.

The Phase 0 target (under 80 ms on LAN) is therefore **promising but not proven**.

## Decisions

- **Keep str0m.** It worked with Chrome directly and through a relay.
- **The host needs no TURN client.** Only the controller has to use the relay; the host
  just sends to the relay's address. The limit: a host network that blocks all outgoing
  UDP will not work.

## Found along the way

- **The macOS firewall slows or blocks unsigned builds.** It asks about every new binary
  that listens on the network. Before it was allowed, the first packet took 0.25 to 5.6
  seconds to arrive; over loopback it took 3 ms. The firewall also blocked UDP from a
  Docker container to a test program until that program was allowed. Signed builds are
  normally allowed automatically, so release builds need signing, and onboarding should
  mention the prompt.
- Local runs therefore use loopback only.
