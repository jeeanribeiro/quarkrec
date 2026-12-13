# QuarkRec alpha validation

These are engineering checks on an early build. Only complete fragments can be recovered. Keep independent copies of important recordings.

## Alpha.2 interface and package checks

The same Windows machine and virtual Linux setup described below were used for the dark interface. The desktop renders static gradients, translucent fills and highlights locally. It does not sample the desktop for a blur effect.

| Check | Observation |
| --- | --- |
| Windows portable, NSIS installer | 13,864,960 bytes and 4,936,829 bytes. The installer was built but not installed |
| Windows launch to detected window | 536, 116 and 147 ms. The two warm runs met the 200 ms goal for this proxy |
| Mean idle working set per launch | 38.79, 34.14 and 34.15 MB. Above the 30 MB goal |
| Application capture | 402 × 490, 125 frames, 4.17 s. Software region capture at 240 × 240, 124 frames, 4.13 s. Both H.264 files decoded |
| Sequential native encoder sessions | All 100 one-second files decoded. 50 included silent AAC |
| Interrupted recordings | Recovered 0.60 and 2.40 seconds after forced termination at 1.9 and 3.7 seconds. Complete fragments only |
| Linux package | 7,245,516 bytes. Extracted and launched under Xvfb, system dependencies excluded |
| Linux X11 capture | 640 × 360, 4.10 seconds, five fragments. Paused, resumed and decoded |
| Workspace tests | 12 passed on Windows and 11 on Linux. The 100-session check ran separately |
| Interface | Mouse and keyboard selection, tab navigation and cancellation of an edited region tested in both native builds. Checked default dark mode and saved light preference |

## Alpha.1 measurements

Windows 11 Pro x64, Intel Core i7-8565U, Intel UHD Graphics 620 and NVIDIA GeForce MX110. Linux tests used an isolated Ubuntu 24.04 amd64 environment under WSL, with a virtual X11 screen. The test app recorded only its own window or synthetic sources. Hardware encoder selection has not been verified. MB uses 1,000,000 bytes.

| Check | Observation | Interpretation |
| --- | --- | --- |
| Windows portable release | 13,275,648 bytes | Above the 10 MB target |
| Windows NSIS installer | 4,793,893 bytes | Built, install and uninstall pending |
| Windows idle process working set | 38.47, 33.48, 33.50 MB mean over three launches | Warm runs above 30 MB |
| Windows process launch to detected window | 833, 226, 343 ms | Two warm runs above 200 ms. A window handle is only a proxy for readiness |
| Idle CPU, normalized to machine | 0.082%, 0.000%, 0.000% | Short samples, below timer precision on two runs |
| Windows app capture | 396 × 476 H.264 at 30 fps, 4.13 s | D3D11 conversion path and half-second pause exercised |
| Windows software crop | 240 × 240 H.264, approximately 4.2 s | Region and pause exercised |
| Sequential encoder sessions | 100/100 one-second 320 × 180 H.264 files decoded, 50 with silent AAC | Synthetic, no capture or memory-leak claim |
| Flash and tone fixture | 150 frames, 5 s, 48 kHz AAC, four 0.06 ms offsets | Encoder and container only. Real device drift still unknown |
| Truncated copy | 11 complete fragments, 3.43 s of video and 3.52 s of audio | Playable result, different stream endings after truncation |
| Windows hard termination | Two recovered MP4s, 0.30 and 2.10 s of video | Killed 1.9 and 3.7 s after opening a file. Startup, pause and buffering affect available duration |
| Linux Debian package | 7,162,028 bytes | Extracted and launched under Xvfb. System dependencies excluded |
| Linux X11 | 640 × 360 H.264, 5 fragments, 4.10 and 4.17 s | GStreamer software path, pause, flat MP4 and full decode |
| UI | Light, dark, Brazilian Portuguese settings and region views checked on Windows and X11 | Linux virtual display had no tray service |

Measurements were taken on a development machine with other builds running. No game or cross-product comparisons have been measured. The macOS adapter has only undergone a syntax parse. There is no verified macOS binary. The Flatpak and Wayland paths still require a complete desktop and codec checks. The Windows portable executable uses system media components. The Linux package uses separately installed GStreamer plugins.

## Repeatable checks

Use stable Rust and the platform dependencies in the [README](../README.md#build). Python 3, FFmpeg and FFprobe are needed for the independent checks. Do not run capture tests against a personal desktop. The Windows self-test verifies the process ID of its own window. Start it with other copies of QuarkRec closed.

```sh
cargo fmt --all --check
cargo test --locked --workspace
cargo build --locked -p quarkrec
cargo build --locked -p qr-muxer --example inspect
```

### Windows

```powershell
cargo test -p qr-windows sink::synthetic -- --nocapture
$fixture = Get-ChildItem -LiteralPath $env:TEMP -File | Where-Object Name -Match '^qr-synthetic-test-\d+\.mp4$' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
python benchmarks/check_media.py $fixture.FullName --pulses
cargo test -p qr-windows hundred_takes -- --ignored --nocapture
$batch = Get-ChildItem -LiteralPath $env:TEMP -Directory -Filter 'quarkrec-repeats-*' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
Get-ChildItem -LiteralPath $batch.FullName -Filter '*.mp4' | ForEach-Object {
  python benchmarks/check_media.py $_.FullName --seconds 1
  if ($LASTEXITCODE) { throw "Decode failed" }
}
python tests/interrupt.py
$env:QUARKREC_WGC_TEST = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP (New-Guid).Guid)).FullName
try { & ./target/debug/quarkrec.exe } finally { Remove-Item Env:QUARKREC_WGC_TEST }
cargo build --release --locked -p quarkrec
1..3 | ForEach-Object { ./benchmarks/idle.ps1 }
```

The flash test produces white frames and simultaneous 1 kHz audio at one-second intervals. The checker decodes gray frames and PCM and compares the onset times. Do not use its pulse mode on a long recording. The interrupt test terminates only its own debug child and verifies by SHA-256 that recovery leaves the original alone.

### Linux

```sh
env -u WAYLAND_DISPLAY QR_ISOLATED_XVFB=1 xvfb-run -a cargo run --locked -p qr-linux --example x11_check
mkdir -p /tmp/quarkrec-shots
env -u WAYLAND_DISPLAY QUARKREC_SNAPSHOT=/tmp/quarkrec-shots xvfb-run -a ./target/debug/quarkrec
```

The X11 example uses a fresh virtual server and a cropped reference frame. Timing starts when the pipeline is running. A result outside 3.6–4.6 seconds fails. Snapshot files include their width and height in the filename and are raw RGBA.

### Remaining beta gates

- [ ] Test Windows 10 22H2 and Windows 11, macOS 13+ on Intel and Apple silicon, Linux X11 and Wayland on integrated and discrete GPUs. Confirm the selected hardware encoder with OS tools.
- [ ] Run continuous 1, 4, 8 and 24 hour sessions with motion, a visible timecode, periodic flashes and line-in pulses. Test silent, microphone, system audio and both sources. Compare onset drift at the start, midpoint and end. Aim for less than 50 ms.
- [ ] For each session, sample the running process with `python benchmarks/monitor.py PID sample.csv --seconds 3600` (optional dependency `psutil`). Adjust duration to the run. Check RSS, CPU, handle growth and memory at finalization. Use `python benchmarks/check_media.py FILE --seconds 3600` and independent players. Retain source timing to count repeated or missing frames separately from output FPS.
- [ ] Validate multiple displays and mixed DPI, resize, window close, sleep, permission denial, shortcut conflict, audio unplug, GPU reset, interrupted finalization and storage failure on a small disposable volume. The free-space policy has a unit test. Actual volume exhaustion is untested.
- [ ] Check 100 full capture sessions on each native backend for memory and handle leaks. Verify absence of controls in the captured image and correct behavior on desktops without shortcuts or a tray.
- [ ] Compare OBS and wcap on Windows, OBS and QuickRecorder on macOS, OBS, Kooha and GPU Screen Recorder on Linux. Use the same workload and scene, H.264 settings, visible cursor state, 1080p60, matched bitrate, three warm runs and an unrecorded baseline. Report hardware, driver, codec, median and range. Targets are below 150 MB RSS, 3% CPU, 3% game FPS loss, 0.1% missing frames and one second to finalize.
- [ ] Verify installers, fresh dependency setup, parallel v1 installation, migration and recovery. Run the native CI matrix, check Flatpak codecs, sign the distribution builds and review all release assets together.
