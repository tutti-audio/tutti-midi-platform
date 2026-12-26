use std::os::windows::io::AsRawHandle;

use tutti_midi1::data_format::parse_exact;
use tutti_midi1::{Message, U7};
use tutti_ump::sysex7::Payload;
use tutti_winmm::{Output, OutputPort, ports};
use windows_sys::Win32::System::Threading::WaitForSingleObject;

/// Part of the name the Windows built-in synth is listed under.
const GS_WAVETABLE: &str = "GS Wavetable";

/// The payload of the Roland GS reset (between `F0` and `F7`): Data Set 1 to device
/// 0x10, address 40 00 7F, data 00, and its checksum. The built-in synth takes it.
const GS_RESET: [u8; 9] = [0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41];

/// [`GS_RESET`] as the data bytes [`Output::send_sysex`] takes.
fn gs_reset() -> [U7; 9] {
    GS_RESET.map(|b| U7::new(b).expect("a 7-bit byte"))
}

/// The built-in synth, or a failure that lists what is there.
fn synth() -> OutputPort {
    let ports = ports::<Output>();
    let names: Vec<String> = ports.iter().map(|p| p.caps().name.clone()).collect();
    let Some(port) = ports
        .into_iter()
        .find(|p| p.caps().name.contains(GS_WAVETABLE))
    else {
        panic!("the built-in GS Wavetable Synth output is missing; outputs: {names:?}");
    };
    port
}

#[test]
fn the_synth_takes_short_messages_and_a_sysex_and_opens_again_after_a_close() {
    let port = synth();
    for round in 0..2 {
        let mut out = Output::open(&port)
            .unwrap_or_else(|e| panic!("the synth opens in round {round}: {e:?}"));
        let Some(Message::ChannelVoice(channel, note_on)) = parse_exact(&[0x90, 0x3C, 0x64]) else {
            panic!("a Note On");
        };
        let Some(Message::ChannelVoice(_, note_off)) = parse_exact(&[0x80, 0x3C, 0x00]) else {
            panic!("a Note Off");
        };
        out.send_channel_voice(channel, &note_on).expect("note on");
        out.send_channel_voice(channel, &note_off)
            .expect("note off");
        out.send_sysex(Payload::from(&gs_reset()[..]))
            .expect("the GS reset is queued whole");
        // The driver gives the message back once it has played it; the event
        // it sets as each buffer finishes ends each wait. The wait is a guard
        // against a hang, not a speed: it asserts completion only.
        let event = out.done_event().as_raw_handle();
        let mut returned = false;
        for _ in 0..30 {
            if out
                .free_long()
                .expect("the header is released or still playing")
            {
                returned = true;
                break;
            }
            // SAFETY: `event` is the output's open event, kept open by `out`.
            unsafe { WaitForSingleObject(event, 1000) };
        }
        assert!(returned, "the driver gave the GS reset back");
        // Dropping resets and closes the port, so the next open is not refused
        // as allocated.
    }
}

/// `close` resets and closes the port and says `Ok`; the port is then free to
/// open again (an open port is refused with `MMSYSERR_ALLOCATED`), including with
/// a System Exclusive message still queued, which the reset returns.
#[test]
fn close_returns_ok_with_a_sysex_queued_and_the_port_opens_again() {
    let port = synth();
    for round in 0..2 {
        let mut out = Output::open(&port)
            .unwrap_or_else(|e| panic!("the synth opens in round {round}: {e:?}"));
        out.send_sysex(Payload::from(&gs_reset()[..]))
            .expect("the GS reset is queued whole");
        out.close()
            .unwrap_or_else(|e| panic!("close in round {round}: {e:?}"));
    }
}
