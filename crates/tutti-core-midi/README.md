# tutti-core-midi

Safe Rust bindings to Apple's CoreMIDI and the host clock: MIDI 2.0 virtual ports and device endpoints.

It is empty off macOS. macOS 15 is the minimum: the crate links the UMP classes and
notification constants directly, and the build targets macOS 15.0.

This crate is part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), the bindings to the operating systems' MIDI APIs.

## Example

Listen to the first source and send a Note On to the first destination:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use tutti_core_midi::{Client, Input, Output, destinations, sources};
    use tutti_ump::Ump;
    use tutti_ump::stream::Protocol;

    let client = Client::new("example", |notification| println!("{notification:?}"))?;

    let sources = sources();
    let _input = match sources.first() {
        Some(source) => Some(Input::connect(
            client,
            "in",
            Protocol::Midi2,
            source,
            || (),
            |(), message| println!("{message:?}"),
        )?),
        None => None,
    };

    if let Some(destination) = destinations().first() {
        let mut output = Output::new(client, "out")?;
        let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
        output.send(destination, Protocol::Midi2, &[note_on])?;
    }
    Ok(())
}
```

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
