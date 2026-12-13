# Packaging QuarkRec

Build with `cargo build --locked --release -p quarkrec`. Outputs go to `packaging/out`. The manual package workflow builds artifacts with read-only permissions. It does not create tags or publish releases.

| Target | Command |
| --- | --- |
| Windows x64 | `./packaging/windows.ps1` with NSIS installed |
| Ubuntu 24.04 x64 | `bash packaging/linux.sh` |
| Flatpak | Install the Freedesktop 25.08 SDK, Platform and rust-stable SDK extension, then run `bash packaging/flatpak.sh` |
| Universal macOS | Build on Apple silicon. Add the x86_64-apple-darwin Rust target, build the same release with `--target x86_64-apple-darwin`, then run `bash packaging/macos.sh` |

The Flatpak manifest uses the runtime's media plugins. Verify availability of PipeWire, H.264 and AAC in a clean installation before offering it. Test sandbox access to the video directory, clipboard, trash and file manager. Native Linux packages declare external GStreamer plugins. Additional installed size depends on the host. The macOS script uses ad hoc signing. Distribution certificates and notarization are separate work.

## Release gate

1. Verify the native jobs, the [hardware matrix and soak checks](docs/validation.md). Retest older operating systems and fresh installations. Confirm coexistence with v1.
2. Review licensing and package dependencies, sign where applicable and validate the resulting packages. Update Cargo, installer and platform version fields together. Test recovery after forced termination on each platform.
3. Build a source archive from the exact release commit. Regenerate SHA-256 manifests after signing. Keep the v1 release intact.
4. Stage `v2.0.0-beta.1` as one prerelease after every platform passes. Verify assets and download links before publishing the product page. Promote to `v2.0.0` only after investigating beta regressions.

The alpha is unsigned and has no published v2 downloads.
