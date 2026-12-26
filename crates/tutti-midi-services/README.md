# tutti-midi-services

Safe Rust bindings to Windows MIDI Services (the `Windows.Devices.Midi2` API): listing MIDI endpoints with their properties and Function Blocks, sending and receiving MIDI 2.0 Universal MIDI Packets through them, and creating virtual devices that other apps connect to.

It is empty off Windows.

This crate is part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), the bindings to the operating systems' MIDI APIs.

## Example

Connect to the first endpoint, print what it sends and send it a Note On:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use tutti_midi_services::{
        MidiEndpointDeviceInformationFilters, Session, endpoints, ensure_service_available,
    };
    use tutti_ump::Ump;

    ensure_service_available()?;
    let session = Session::create("example")?;
    let filters = MidiEndpointDeviceInformationFilters::AllStandardEndpoints;
    let Some(endpoint) = endpoints(filters)?.into_iter().next() else {
        return Ok(());
    };
    let connection = session.connect(&endpoint.id, |message| println!("{message:?}"))?;
    connection.send(&Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]))?;
    connection.close()?;
    session.close()?;
    Ok(())
}
```

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
