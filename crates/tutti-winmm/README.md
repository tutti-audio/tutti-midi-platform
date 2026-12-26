# tutti-winmm

tutti-winmm lets your Rust program send and receive MIDI on Windows, through winmm, the Windows
Multimedia functions.

Most programs want
[tutti-midi-os](https://github.com/tutti-audio/tutti-midi/tree/main/crates/tutti-midi-os)
instead: one API on every system. Use this crate when you write for Windows only and MIDI 1.0
is enough.

* List the MIDI ports, with their names.
* Read what a keyboard or controller sends.
* Send notes, controllers, clock and System Exclusive messages.

## Example

The crate is not on crates.io yet. Keep the `rev` as written: it is the revision the crate is
built with, and with another one the types do not match.

```toml
[dependencies]
tutti-winmm = { git = "https://github.com/tutti-audio/tutti-midi-platform" }
tutti-midi1 = { git = "https://github.com/tutti-audio/tutti-midi-spec", rev = "d361eac8f261bba60dfaf7f31cbbe60b7934d824" }
```

This prints what the first input port receives for ten seconds:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{thread, time::Duration};
    use tutti_winmm::{Event, Input, InputPort, ports};

    let ports: Vec<InputPort> = ports();
    let Some(port) = ports.first() else {
        return Ok(());
    };
    println!("opening {}", port.name());

    // The closure runs on winmm's thread, once per message.
    let mut input = Input::open(port, |event: Event<'_>| println!("{event:?}"))?;
    input.start()?;
    thread::sleep(Duration::from_secs(10));
    // Waits up to two seconds for the driver to let go.
    input.close(Duration::from_secs(2))?;
    Ok(())
}
```

This sends a note to the first output port:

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
    // Middle C, velocity 100, on the first channel.
    let channel = MidiChannel::new(0).unwrap();
    let note = NoteNumber::new(60).unwrap();
    output.send_channel_voice(channel, &Message::note_on(note, U7::new(100).unwrap()))?;
    output.close()?;
    Ok(())
}
```

## More

* `cargo doc --open -p tutti-winmm` shows the documentation of every type.
* Needs Windows. The crate is empty on other systems.
* Needs Rust 1.100 or newer.
* Part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform).

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
