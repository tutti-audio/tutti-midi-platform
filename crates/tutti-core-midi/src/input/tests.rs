use super::*;

fn items(words: &[u32]) -> Vec<Result<Ump, Losses>> {
    let mut items = Vec::new();
    split_packet(words, |item| items.push(item));
    items
}

/// A 64-bit MIDI 2.0 Note On followed by a 32-bit MIDI 1.0 Channel Voice message in one packet
/// are two messages (M2-104 Table 4: type 0x4 is two words, type 0x2 one).
#[test]
fn a_packet_of_a_64_bit_and_a_32_bit_message_is_two_messages() {
    assert_eq!(
        items(&[0x4090_3C00, 0x8000_0000, 0x2090_3C64]),
        [
            Ok(Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])),
            Ok(Ump::masked([0x2090_3C64, 0, 0, 0])),
        ]
    );
}

/// A packet that ends inside a 64-bit message gives the whole message before the tail, then one
/// loss for the tail.
#[test]
fn a_truncated_tail_is_one_loss_after_the_messages_before_it() {
    assert_eq!(
        items(&[0x2090_3C64, 0x4090_3C00]),
        [
            Ok(Ump::masked([0x2090_3C64, 0, 0, 0])),
            Err(Losses::lost(1)),
        ]
    );
}
