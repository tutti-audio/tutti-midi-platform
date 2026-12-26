# tutti-alsa

tutti-alsa lets your Rust program send and receive MIDI on Linux, through ALSA's sequencer.

Most programs want
[tutti-midi-os](https://github.com/tutti-audio/tutti-midi/tree/main/crates/tutti-midi-os)
instead: one API on every system. Use this crate when you write for Linux only, or need
something that is ALSA's own.

* List the programs and devices on the sequencer, and connect to them.
* Send and receive MIDI 1.0 and MIDI 2.0 messages, now or at a set time.
* Learn when a device is plugged in or leaves.
* Appear to other programs as a MIDI 2.0 device.

## Example

The crate is not on crates.io yet:

```toml
[dependencies]
tutti-alsa = { git = "https://github.com/tutti-audio/tutti-midi-platform" }
# To wait for events.
rustix = { version = "1", features = ["event"] }
```

This lists what is on the sequencer, opens a port and prints what is sent to it
until you stop it:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use rustix::event::{PollFd, PollFlags, poll};
    use tutti_alsa::{Client, Event, MidiVersion, PortCaps, PortType};

    let client = Client::open("example", MidiVersion::Midi2)?;
    for info in client.clients()? {
        let info = info?;
        println!("{} {}", info.id.get(), info.name);
    }

    // A port that others may write to, and subscribe to for that purpose.
    let port = client.open_port(
        "in",
        PortCaps::WRITE | PortCaps::SUBS_WRITE,
        PortType::MIDI_UMP | PortType::APPLICATION,
    )?;
    // Connect a keyboard to it with `aconnect`.
    println!("listening on {}:{}", client.id(), port);

    let descriptors = client.input_descriptors()?;
    let mut polls: Vec<_> = descriptors
        .iter()
        .map(|fd| PollFd::new(fd, PollFlags::IN))
        .collect();
    loop {
        // Sleep until something arrives, then read all of it.
        poll(&mut polls, None)?;
        while let Some(event) = client.read_event()? {
            if let Event::Ump { ump, source, .. } = event {
                println!("{source} {ump:?}");
            }
        }
    }
}
```

## More

* `cargo doc --open -p tutti-alsa` shows the documentation of every type.
* Needs Linux, alsa-lib 1.2.10 or newer (1.2.13 to publish a UMP Endpoint), and to build,
  `libasound2-dev pkg-config`. It is empty on other systems.
* Needs Rust 1.100 or newer.
* Part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform).

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
