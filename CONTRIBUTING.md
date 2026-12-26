# Contributing to tutti-midi-platform

## What belongs here

One safe binding per operating system's MIDI interface, in that system's own words: its names,
its clock ticks and stamps, its reports.

These crates make no choices. They do not pick a port, route, merge, translate a stamp to the
program clock or hide a difference between systems. That policy, and the one handle that works
on every system, are in [tutti-midi](https://github.com/tutti-audio/tutti-midi)
(`tutti-midi-os`).

## Checks

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo nextest run --workspace --all-features --locked
cargo test --workspace --all-features --doc --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features --locked
cargo deny check
ci/check-revisions.sh Cargo.lock
ci/check-revisions-test.sh
```

`.github/workflows/ci.yml` also lints the macOS and Windows crates for their own targets from
Linux, and runs a loom model of `tutti-winmm`'s callback teardown.

Examples in the documentation that need a device or a MIDI service are `no_run`, so they are
compiled and not started. The crate pages of `tutti-core-midi` and `tutti-winmm` name their
items in plain code, not as links: the documentation is also built on Linux, where those items
do not exist.

## Testing

CI runs every suite that a hosted runner can run: Linux, macOS (the Core MIDI suites beside a
client kept alive while they run) and Windows (everything in `tutti-winmm` and
`tutti-midi-services` that needs no MIDI service). Four suites need a machine that a hosted
runner is not.

The ALSA `sequencer` suite (`crates/tutti-alsa/tests/sequencer.rs`) sends through the kernel's
sequencer. A hosted Linux runner has no `snd-seq` module, so CI lints it and does not run it.
Run it before you change `tutti-alsa`, on Linux with:

- `snd-seq` loaded (`sudo modprobe snd-seq`);
- `/dev/snd/seq` open to your user;
- kernel 6.5 or newer with `snd-ump`, for the UMP client.

The feature `sequencer-tests` builds it, and testing the whole workspace with every feature
includes it:

```text
cargo nextest run -p tutti-alsa --features sequencer-tests
cargo nextest run --workspace --all-features --locked
```

Three Windows suites need a Windows 11 machine. A hosted runner is Windows Server, which has
neither the Windows MIDI Services service nor the built-in GS synth.

```text
cargo nextest run -p tutti-midi-services --features services-tests   # the service's diagnostic loopback endpoints
cargo nextest run -p tutti-winmm --features synth-tests               # the Microsoft GS Wavetable Synth
cargo nextest run -p tutti-winmm --features loopback-tests            # a loopback pair of the MIDI Services service
```

The first needs the Windows MIDI Services SDK Runtime and Tools and its Transports installed.
Start the service once before the run (open and close one session) rather than restarting it.

## Dependencies

The crates use the specification crates of
[tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) (`tutti-ump`, `tutti-midi1`),
the runtime crates of [tutti-rt](https://github.com/tutti-audio/tutti-rt) (`tutti-rt-panic`,
`tutti-rt-lock`, `tutti-rt-metrics`, `tutti-rt-main-thread`) and the quantity types of
[tutti-units](https://github.com/tutti-audio/tutti-units). tutti-midi is built on these crates.

Their types appear in the signatures here, so every crate of a build must use the same
revision. All are git dependencies pinned by revision until they are on crates.io.

The READMEs' `[dependencies]` blocks name the revision of tutti-midi-spec. Move it together
with the one in `Cargo.toml`. CI does not check those blocks.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## Releasing

crates.io refuses a crate with a git dependency, so the crates of tutti-midi-spec, tutti-rt and
tutti-units are published first. See `release-plz.toml`.
