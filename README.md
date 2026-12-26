# tutti-midi-platform

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![rust 1.100+](https://img.shields.io/badge/rust-1.100%2B-orange.svg)](Cargo.toml)

Send and receive MIDI from Rust through each operating system's own interface: Linux, macOS and Windows.

Most programs want [tutti-midi-os](https://github.com/tutti-audio/tutti-midi/tree/main/crates/tutti-midi-os) instead: one API on every system, built on these crates. Take one of them when you write for one system and want what only it has.

- Safe wrappers that keep each system's own names, clocks and reports.
- Errors that name the system call that failed.
- MIDI 1.0 and MIDI 2.0 messages as the types of [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec).

## Example

On Linux, this lists the programs and devices that speak MIDI:

```toml
[dependencies]
tutti-alsa = { git = "https://github.com/tutti-audio/tutti-midi-platform" }
```

```rust,no_run
use tutti_alsa::{Client, MidiVersion};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::open("example", MidiVersion::Midi2)?;
    for info in client.clients()? {
        let info = info?;
        println!("{}: {}", info.id, info.name);
    }
    Ok(())
}
```

Each crate's README has a fuller example for its system.

## The crates

| Looking for | Use |
|---|---|
| MIDI on Linux, through the ALSA sequencer | [`tutti-alsa`](crates/tutti-alsa) |
| MIDI on macOS, through Core MIDI, virtual MIDI 2.0 devices included | [`tutti-core-midi`](crates/tutti-core-midi) |
| MIDI 1.0 on Windows, through winmm | [`tutti-winmm`](crates/tutti-winmm) |
| MIDI 2.0 on Windows, through Windows MIDI Services | [`tutti-midi-services`](crates/tutti-midi-services) |

A crate is empty on the systems it is not for, so a program for several systems can depend on all of them.

## Platform support

| Crate | Needs |
|---|---|
| `tutti-alsa` | Linux with alsa-lib 1.2.10 or newer; `libasound2-dev` and `pkg-config` to build |
| `tutti-core-midi` | macOS 15 or newer |
| `tutti-winmm` | Windows |
| `tutti-midi-services` | Windows with Windows MIDI Services |

All need Rust 1.100 or newer. The crates are not on crates.io yet. `cargo doc --open -p <crate>`, in a clone of this repository, shows a crate's documentation.

To work on the repository, see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
