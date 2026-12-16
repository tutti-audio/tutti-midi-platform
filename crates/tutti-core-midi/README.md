# tutti-core-midi

Safe Rust bindings to Apple's CoreMIDI and the host clock: MIDI 2.0 virtual ports and device endpoints.

It is empty off macOS. macOS 15 is the minimum: the crate links the UMP classes and
notification constants directly, and the build targets macOS 15.0.

This crate is part of [tutti-midi-platform](https://github.com/tutti-audio/tutti-midi-platform), the bindings to the operating systems' MIDI APIs.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/tutti-audio/tutti-midi-platform/blob/main/LICENSE-MIT) at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in these crates by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
