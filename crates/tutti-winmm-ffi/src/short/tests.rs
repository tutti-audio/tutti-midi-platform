use std::time::Duration;

use tutti_midi1::Message;
use tutti_midi1::data_format::parse_exact;

use super::{Short, Stamps, pack_channel_voice, pack_system, unpack};

/// The short message of MIDI 1.0 `bytes`, which the tests state as the wire gives them.
fn short(bytes: &[u8]) -> Short {
    match parse_exact(bytes).expect("a whole MIDI 1.0 message") {
        Message::ChannelVoice(channel, message) => Short::ChannelVoice(channel, message),
        Message::System(message) => Short::System(message),
        Message::SysEx(_) => panic!("a short message"),
    }
}

/// The packed word of `short`, by the method that sends its kind.
fn pack(short: &Short) -> u32 {
    match short {
        Short::ChannelVoice(channel, message) => pack_channel_voice(*channel, message),
        Short::System(message) => pack_system(message),
    }
}

/// `0x90 0x3C 0x64` is a Note On; winmm packs it low byte first.
#[test]
fn a_note_on_packs_to_status_low() {
    let note_on = short(&[0x90, 0x3C, 0x64]);
    assert_eq!(pack(&note_on), 0x0064_3C90);
    assert_eq!(unpack(0x0064_3C90), Some(note_on));
}

/// A Program Change has one data byte: the packed `DWORD`'s last byte is zero,
/// and a nonzero padding byte in the `DWORD` is ignored.
#[test]
fn a_program_change_has_one_data_byte() {
    let change = short(&[0xC3, 0x0A]);
    assert_eq!(pack(&change), 0x0000_0AC3);
    assert_eq!(unpack(0x7F00_0AC3), Some(change));
}

/// System Real Time is the status byte alone.
#[test]
fn a_timing_clock_is_a_one_byte_system_message() {
    let clock = short(&[0xF8]);
    assert_eq!(pack(&clock), 0xF8);
    assert_eq!(unpack(0xF8), Some(clock));
}

/// A Song Position Pointer is two data bytes, least significant first.
#[test]
fn a_song_position_has_two_data_bytes() {
    let position = short(&[0xF2, 0x01, 0x02]);
    assert_eq!(pack(&position), 0x0002_01F2);
    assert_eq!(unpack(0x0002_01F2), Some(position));
}

#[test]
fn a_data_byte_with_no_status_is_not_a_message() {
    assert_eq!(unpack(0x0000_0040), None);
}

/// A System Exclusive status is sent as a buffer, so it is not a short message.
#[test]
fn a_sysex_status_is_not_a_short_message() {
    assert_eq!(unpack(0x0000_00F0), None);
}

/// Stamps `u32::MAX - 5` ms and then `3` ms are 9 ms apart: the second is
/// after the wrap.
#[test]
fn a_stamp_after_the_wrap_is_later_by_the_wrapped_difference() {
    let mut stamps = Stamps::default();
    let before = stamps.since_start(u32::MAX - 5);
    let after = stamps.since_start(3);
    assert_eq!(before, Duration::from_millis(u64::from(u32::MAX) - 5));
    assert_eq!(after - before, Duration::from_millis(9));
}

/// Three stamps across two wraps: each step is the difference modulo 2^32.
#[test]
fn stamps_across_two_wraps_accumulate() {
    let mut stamps = Stamps::default();
    let step = 0x7FFF_FFFF_u32;
    let times: Vec<u64> = [step, step.wrapping_mul(2), step.wrapping_mul(3)]
        .map(|m| stamps.since_start(m).as_millis() as u64)
        .into();
    assert_eq!(
        times,
        [u64::from(step), 2 * u64::from(step), 3 * u64::from(step)]
    );
    // The third stamp is past 2^32 ms in total: the wraps are counted.
    assert!(times[2] > u64::from(u32::MAX));
}

/// A stamp 3 ms before the last holds the time, and the next in-order stamp
/// continues from it.
#[test]
fn an_out_of_order_stamp_holds_the_time() {
    let mut stamps = Stamps::default();
    assert_eq!(stamps.since_start(100), Duration::from_millis(100));
    assert_eq!(stamps.since_start(97), Duration::from_millis(100));
    assert_eq!(stamps.since_start(105), Duration::from_millis(105));
}

/// The packed word holds a message's own bytes only: the unused bytes are zero.
#[test]
fn bytes_a_message_does_not_use_pack_as_zero() {
    assert_eq!(pack(&short(&[0xC3, 0x0A, 0x7F])), 0x0000_0AC3);
    assert_eq!(pack(&short(&[0xF8, 0xFF, 0xFF])), 0xF8);
}
