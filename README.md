# tutti-midi-platform

[![CI](https://github.com/tutti-audio/tutti-midi-platform/actions/workflows/ci.yml/badge.svg)](https://github.com/tutti-audio/tutti-midi-platform/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

Safe Rust bindings to the operating systems' MIDI APIs: ALSA's sequencer on Linux, CoreMIDI on macOS, and WinMM and Windows MIDI Services on Windows. They are the layer `tutti-midi-os` is built on. Each crate wraps one API, names the OS call that failed in its errors, and hands back what the OS gives (its own clock ticks and stamps, its own reports) for the caller to interpret. Messages are the types of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec).

## Scope

This repository holds one safe binding per operating system's MIDI API, in that system's own words: its names, its clock ticks and stamps, its reports. It makes no choices: it does not pick a port, route, merge, translate a stamp to the program clock or hide a difference between systems.

That policy, and the one handle that works on every platform, are in [tutti-midi](https://github.com/tutti-audio/tutti-midi) (`tutti-midi-os`). The messages are the types of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec).

These crates depend on tutti-midi-spec (`tutti-ump`, `tutti-midi1`), on [tutti-rt](https://github.com/tutti-audio/tutti-rt) (panic guards, locks, readings and the main-thread marker) and on [tutti-units](https://github.com/tutti-audio/tutti-units); tutti-midi is built on them.

## Crates

| Crate | The API | Platform |
|---|---|---|
| `tutti-alsa` | the ALSA sequencer and its UMP interface | Linux (needs `libasound2-dev` and `pkg-config` to build) |
| `tutti-core-midi` | CoreMIDI, with MIDI 2.0 virtual endpoints and device endpoints | macOS 15 or later |
| `tutti-winmm` | the Windows Multimedia MIDI API (MIDI 1.0 bytes) | Windows |
| `tutti-midi-services` | Windows MIDI Services (`Windows.Devices.Midi2`) | Windows |

A crate is empty on the platforms it does not target, so the workspace builds everywhere.

## Dependencies

The crates use the specification crates of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) (`tutti-ump`, `tutti-midi1`) and the runtime crates of [tutti-rt](https://github.com/tutti-audio/tutti-rt) (`tutti-rt-panic`, `tutti-rt-lock`, `tutti-rt-metrics`, `tutti-rt-main-thread`) and the quantity types of [tutti-units](https://github.com/tutti-audio/tutti-units) (`tutti-units`). Their types appear in these crates' signatures, so use the same versions. All are git dependencies pinned by revision until they are on crates.io.

## Testing

CI runs every suite that a hosted runner can run: Linux, macOS (the CoreMIDI suites beside a client kept alive while they run)
Windows Server (everything in `tutti-winmm` and `tutti-midi-services` that needs no MIDI service) and Windows 11 on arm64
(`tutti-midi-services` against the MIDI service). Three suites need a machine a hosted runner is not.

The ALSA `sequencer` suite (`tutti-alsa`'s `tests/sequencer.rs`) sends through the kernel's sequencer, and a hosted Linux
runner has no `snd-seq` module, so CI lints it and does not run it. Run it locally, on Linux with `snd-seq` loaded
(`sudo modprobe snd-seq`), `/dev/snd/seq` open to your user, and kernel 6.5 or newer with `snd-ump` for the UMP client,
before changing `tutti-alsa`; the feature `sequencer-tests` builds it, and testing the whole
workspace with every feature includes it:

```text
cargo nextest run -p tutti-alsa --features sequencer-tests
cargo nextest run --workspace --all-features --locked
```

Three Windows suites need Windows 11, because Windows Server has neither the Windows MIDI Services service nor the
built-in GS synth. CI runs the first of them:

```text
cargo nextest run -p tutti-midi-services --features services-tests   # the service's diagnostic loopback endpoints
cargo nextest run -p tutti-winmm --features synth-tests               # the Microsoft GS Wavetable Synth
cargo nextest run -p tutti-winmm --features loopback-tests            # a loopback pair of the MIDI Services service
```

The first needs the Windows MIDI Services SDK Runtime and Tools and its Transports installed, with the service started once
before they run (open and close one session) rather than restarted.

## Minimum Rust version

Rust 1.100, the toolchain `rust-toolchain.toml` pins. Raising it is a minor release.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
