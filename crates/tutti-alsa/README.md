# tutti-alsa

Safe Rust bindings to the Linux ALSA sequencer and its MIDI 2.0 (UMP) interface.

It needs ALSA 1.2.10 or newer (1.2.13 to create its own UMP Endpoint) and is empty on other systems.

This crate is part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), the bindings to the operating systems' MIDI APIs.

## Example

List the sequencer's clients, open a port and read the events sent to it:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use tutti_alsa::{Client, Event, MidiVersion, PortCaps, PortType};

    let client = Client::open("example", MidiVersion::Midi2)?;
    for info in client.clients()? {
        let info = info?;
        println!("{} {}", info.id.get(), info.name);
    }

    let port = client.open_port(
        "in",
        PortCaps::WRITE | PortCaps::SUBS_WRITE,
        PortType::MIDI_UMP | PortType::APPLICATION,
    )?;
    println!("listening on port {}", port.get());
    while let Some(event) = client.read_event()? {
        if let Event::Ump { ump, timestamp, source, .. } = event {
            println!("{source} {timestamp:?} {ump:?}");
        }
    }
    Ok(())
}
```

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
