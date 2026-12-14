#!/bin/sh
# Regenerates src/bindings.rs from the Windows MIDI Services API's metadata (Preview 11,
# `0.99.92-preview.11`, from microsoft/MIDI's `inbox-preview-11` release; not on
# nuget.org). The package is checked against its SHA-256 before anything in it is read,
# only the winmd is unpacked, and nothing is kept in the repository.
#
#     crates/tutti-midi-services/regenerate-bindings.sh
#
# Needs curl, unzip, sha256sum (or shasum), cargo and network access. The metadata is
# read on any host; the generator is `regen/`, outside the workspace, pinned to
# windows-bindgen 0.65.0.
set -eu
url=https://github.com/microsoft/MIDI/releases/download/inbox-preview-11/Windows.Devices.Midi2.0.99.92-preview.11.nupkg
sha256=13afc6e6da2adac309ab8c174352f46f1c0ebe2d79e65475bd6274defb73df74
winmd=ref/native/Windows.Devices.Midi2.winmd

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

curl --fail --silent --show-error --location --output "$work/package.nupkg" "$url"
if command -v sha256sum >/dev/null; then
    echo "$sha256  $work/package.nupkg" | sha256sum --check --strict
else
    echo "$sha256  $work/package.nupkg" | shasum -a 256 --check
fi
unzip -o -q "$work/package.nupkg" "$winmd" -d "$work/x"
cargo run --locked --manifest-path "$here/regen/Cargo.toml" -- "$work/x/$winmd" "$here/src/bindings.rs"
rustfmt --edition 2024 "$here/src/bindings.rs"
