# tutti-winmm

Safe Rust bindings to the Windows Multimedia MIDI functions (`midiIn*` and `midiOut*`): listing MIDI ports and reading and writing MIDI 1.0 bytes through them.

It is empty off Windows.

This crate is part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), the bindings to the operating systems' MIDI APIs.

## Example

Read the first input port for ten seconds:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use tutti_winmm::{Event, Input, InputPort, ports};

    let ports: Vec<InputPort> = ports();
    let Some(port) = ports.first() else {
        return Ok(());
    };
    println!("opening {}", port.name());
    let mut input = Input::open(port, |event: Event<'_>| println!("{event:?}"))?;
    input.start()?;
    std::thread::sleep(std::time::Duration::from_secs(10));
    input.close(std::time::Duration::from_secs(2))?;
    Ok(())
}
```

Send a Note On to the first output port:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use tutti_midi1::channel_voice::{Message, NoteNumber};
    use tutti_midi1::{MidiChannel, U7};
    use tutti_winmm::{Output, OutputPort, ports};

    let ports: Vec<OutputPort> = ports();
    let Some(port) = ports.first() else {
        return Ok(());
    };
    let mut output = Output::open(port)?;
    let channel = MidiChannel::new(1).unwrap();
    let note = NoteNumber::new(60).unwrap();
    output.send_channel_voice(channel, &Message::note_on(note, U7::new(100).unwrap()))?;
    output.close()?;
    Ok(())
}
```

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
