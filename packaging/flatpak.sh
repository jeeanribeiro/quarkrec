#!/usr/bin/env bash
# The build sandbox receives only vendored sources, never host Cargo credentials.
set -euo pipefail
tmp=$(mktemp -d)
mkdir -p "$tmp/source/.cargo" packaging/out
cp -r crates Cargo.toml Cargo.lock packaging "$tmp/source/"
cp packaging/dev.jeanribeiro.QuarkRec.yml "$tmp/"
export CARGO_TARGET_DIR="$tmp/output"
(
 cd "$tmp/source"
 cargo vendor --locked vendor > "$tmp/config.toml"
 cp "$tmp/config.toml" .cargo/config.toml
)
flatpak-builder --user --install-deps-from=flathub --repo="$tmp/repo" "$tmp/build" "$tmp/dev.jeanribeiro.QuarkRec.yml"
flatpak build-bundle "$tmp/repo" packaging/out/QuarkRec.flatpak dev.jeanribeiro.QuarkRec
(cd packaging/out && sha256sum *.flatpak > SHA256SUMS.txt)
