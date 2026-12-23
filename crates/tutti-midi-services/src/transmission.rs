//! The split of a series of messages into the calls that carry them.

use core::ops::Range;

use tutti_ump::Ump;

/// The word ranges, in the order the messages' words run, of the calls that carry `umps` when
/// one call carries at most `max_words` words. A call holds whole messages only and as many
/// as fit, so no message is spread over two calls. `None` when one message is longer than
/// `max_words`, which no call can carry.
pub(crate) fn transmissions(umps: &[Ump], max_words: usize) -> Option<Vec<Range<usize>>> {
    let mut calls = Vec::new();
    let (mut start, mut end) = (0, 0);
    for ump in umps {
        let len = ump.words().len();
        if len > max_words {
            return None;
        }
        if end - start + len > max_words {
            calls.push(start..end);
            start = end;
        }
        end += len;
    }
    if end > start {
        calls.push(start..end);
    }
    Some(calls)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 32-bit, a 64-bit and a 128-bit message, as `Ump`s of one, two and four words.
    fn one_word_ump() -> Ump {
        Ump::masked([0x10F8_0000, 0, 0, 0])
    }
    fn two_word_ump() -> Ump {
        Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])
    }
    fn four() -> Ump {
        Ump::masked([0xD010_0000, 0x02FA_F080, 0, 0])
    }

    /// **A call holds whole messages and as many as fit**: with a limit of 4 words, 1 + 2
    /// words fill a call and the 4-word message that follows starts the next.
    #[test]
    fn a_call_is_filled_with_whole_messages() {
        let umps = [one_word_ump(), two_word_ump(), four(), one_word_ump()];
        assert_eq!(transmissions(&umps, 4), Some(vec![0..3, 3..7, 7..8]));
    }

    /// **The calls cover every word once, in order, and none passes the limit.**
    #[test]
    fn the_calls_cover_every_word_once_and_stay_within_the_limit() {
        let umps: Vec<Ump> = (0..40)
            .map(|i| match i % 3 {
                0 => one_word_ump(),
                1 => two_word_ump(),
                _ => four(),
            })
            .collect();
        let total: usize = umps.iter().map(|u| u.words().len()).sum();
        for max in [4, 5, 7, 16, 100] {
            let calls = transmissions(&umps, max).expect("every message fits");
            assert!(calls.iter().all(|c| !c.is_empty() && c.len() <= max));
            assert_eq!(calls.first().map(|c| c.start), Some(0));
            assert_eq!(calls.last().map(|c| c.end), Some(total));
            assert!(calls.windows(2).all(|w| w[0].end == w[1].start));
        }
    }

    /// **A message longer than the limit has no call.**
    #[test]
    fn a_message_longer_than_the_limit_is_refused() {
        assert_eq!(transmissions(&[one_word_ump(), four()], 3), None);
    }

    /// **No message is no call.**
    #[test]
    fn no_message_is_no_call() {
        assert_eq!(transmissions(&[], 4), Some(Vec::new()));
    }
}
