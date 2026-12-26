# tutti-core-midi

tutti-core-midi lets your Rust program send and receive MIDI on macOS, through Core MIDI.

Most programs want
[tutti-midi-os](https://github.com/tutti-audio/tutti-midi/tree/main/crates/tutti-midi-os)
instead: one API on every system. Use this crate when you write for macOS only, or need
something that is Core MIDI's own.

* List the MIDI devices, and learn when one comes or goes.
* Send and receive MIDI 1.0 and MIDI 2.0 messages, now or at a set time.
* Appear to other apps as a MIDI device, with MIDI 2.0 Function Blocks.

## Example

The crate is not on crates.io yet. Keep the `rev` as written: it is the revision the crate is
built with, and with another one the types do not match.

```toml
[dependencies]
tutti-core-midi = { git = "https://github.com/tutti-audio/tutti-midi-platform" }
tutti-ump = { git = "https://github.com/tutti-audio/tutti-midi-spec", rev = "d361eac8f261bba60dfaf7f31cbbe60b7934d824" }
```

This prints what the first source sends for ten seconds, and sends a note to the first
destination:

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{thread, time::Duration};
    use tutti_core_midi::{Client, Input, Output, destinations, sources};
    use tutti_ump::Ump;
    use tutti_ump::stream::Protocol;

    let client = Client::new("example", |notification| println!("{notification:?}"))?;

    // A source is something you read from. The input stops when it is dropped.
    let _input = match sources().first() {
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

    // A destination is something you send to.
    if let Some(destination) = destinations().first() {
        let mut output = Output::new(client, "out")?;
        // A MIDI 2.0 Note On for middle C.
        let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
        output.send(destination, Protocol::Midi2, &[note_on])?;
    }
    thread::sleep(Duration::from_secs(10));
    Ok(())
}
```

## More

* `cargo doc --open -p tutti-core-midi` shows the documentation of every type.
* Needs macOS 15 or later: a program that uses the crate does not start on an older one. The
  crate is empty on other systems.
* Needs Rust 1.100 or newer.
* Part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform).

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
this crate by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
