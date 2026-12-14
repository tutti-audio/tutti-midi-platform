//! A short message's `dwParam` and a stamp's width, with no OS call.
//!
//! winmm packs a short message into a `DWORD`: the status byte, then its data
//! bytes, low byte first, the unused bytes zero (Microsoft's `midiOutShortMsg`
//! page). Here that is a [`tutti_midi1::Message`] and back.

use std::time::Duration;

use tutti_midi1::Message;
use tutti_midi1::data_format::parse_exact;

/// The message of a packed short message. `None` for a status that is not a
/// message (a stray data byte, or a SysEx status, which winmm sends as a buffer).
pub(crate) fn unpack(packed: u32) -> Option<Message> {
    let [status, d1, d2, _] = packed.to_le_bytes();
    parse_exact(&[status, d1, d2])
}

/// The packed short message of `message`: its MIDI 1.0 bytes, low byte first, the
/// rest of the word zero. `None` for a System Exclusive byte, which is not a short
/// message.
pub(crate) fn pack(message: &Message) -> Option<u32> {
    let bytes = match *message {
        Message::ChannelVoice(channel, voice) => voice.to_bytes(channel),
        Message::System(system) => system.to_bytes(),
        Message::SysEx(_) => return None,
    };
    let mut word = [0; 4];
    word[..3].copy_from_slice(&bytes.padded());
    Some(u32::from_le_bytes(word))
}

/// Widens winmm's stamp, milliseconds since the input started in a `u32` that
/// wraps after 49.7 days, to the time since it started.
///
/// The first stamp is the time since the start. Each later one is read as the
/// signed difference from the one before it, which is what survives a wrap. A
/// negative difference is a stamp out of order (a SysEx buffer that completes
/// after a short message that came later): it leaves the time where it is, so
/// the time never runs backward and never jumps by a wrap.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stamps {
    /// The latest in-order stamp; none before the first.
    last: Option<u32>,
    elapsed: u64,
}

impl Stamps {
    /// The time since the input started at the stamp `millis`.
    pub(crate) fn since_start(&mut self, millis: u32) -> Duration {
        let Some(last) = self.last else {
            // The first stamp is the time since the start, as it is.
            self.last = Some(millis);
            self.elapsed = u64::from(millis);
            return Duration::from_millis(self.elapsed);
        };
        let step = millis.wrapping_sub(last) as i32;
        if let Ok(step) = u64::try_from(step) {
            self.elapsed += step;
            self.last = Some(millis);
        }
        Duration::from_millis(self.elapsed)
    }
}

#[cfg(test)]
mod tests;
