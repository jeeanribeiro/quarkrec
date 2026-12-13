# Contributing to QuarkRec

Start with the [native build instructions](README.md#build). Keep changes for the historical Electron app separate from Rust work. Never upload recordings or logs containing private window titles, voices or files.

## Workspace

| Crate | Responsibility |
| --- | --- |
| app | Event loop, commands, tray, library, shortcuts, capture worker and file lifecycle |
| core | Preferences, source and region types, shared monotonic clock, phase and stop controls |
| ui | Slint windows, controls, translations and SVG icons |
| capture-windows | Windows Graphics Capture, GPU conversion, WASAPI and Media Foundation |
| capture-macos | C ABI boundary and Swift bridge to ScreenCaptureKit and AVFoundation |
| capture-linux | Portal authorization, X11 enumeration and GStreamer pipelines |
| audio | Bounded device buffers, gain and mixing for the Windows backend |
| encoder | Resolution, bitrate and encoder selection policy |
| muxer | ISO BMFF box scanning, recovery and conventional indexing |
| storage | Settings, file reservation, disk checks, journaling and legacy metadata |

Keep capture and finalization off the UI thread. The Windows queue holds at most two incoming pictures. Audio queues hold up to 250 ms per source. Native encoder queues are system-managed. Platform-specific FFI needs an ownership and thread-safety explanation. Never borrow a capture surface beyond the callback without retaining or copying it.

The MP4 index follows only complete boxes and never reads video payloads during the scan. On stop, supported layouts receive appended sample tables. The finalizer syncs these before replacing the old initialization header with an extended media box. Unsupported layouts retain their native structure. Sample tables consume memory during finalization, with a 12 million sample limit for conversion. Recovery scans media again because a system writer may lock the file during checkpoints. An independent fragment boundary is not guaranteed to be an independently decodable keyframe on every encoder.

Run `cargo fmt --all --check`, `cargo test --locked --workspace`, and a native capture check from [validation](docs/validation.md). Include the test environment and whether hardware encoding was verified. Keep performance and reliability claims tied to repeatable measurements.
