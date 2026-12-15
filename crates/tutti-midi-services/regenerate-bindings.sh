#!/bin/sh
# Regenerates src/sys.rs from the Windows MIDI Services API's metadata (Preview 15,
# `0.99.107-preview.15`, from microsoft/MIDI's `inbox-preview-15` release; not on
# nuget.org). The package is checked against its SHA-256 before anything in it is read,
# only the winmd is unpacked, and nothing is kept in the repository.
#
#     crates/tutti-midi-services/regenerate-bindings.sh
#
# Needs curl, unzip, sha256sum (or shasum), cargo and network access. The metadata is
# read on any host; the generator is `regen/`, outside the workspace, pinned to
# windows-bindgen 0.104.0.
set -eu
url=https://github.com/microsoft/MIDI/releases/download/inbox-preview-15/Windows.Devices.Midi2.0.99.107-preview.15.nupkg
sha256=267a321f3d07ab4c6702684c674cf001f4198a91cc73d5d061dd03f160ff5c3f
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
cargo run --locked --manifest-path "$here/regen/Cargo.toml" -- "$work/x/$winmd" "$here/src/sys.rs"
rustfmt --edition 2024 "$here/src/sys.rs"
