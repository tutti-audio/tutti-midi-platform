//! winmm's time unit: the timestamp an input callback is given.

use std::time::Duration;

/// Widens winmm's timestamp, milliseconds since the input started in a `u32` that
/// wraps after 49.7 days, to the time since it started.
///
/// The first timestamp is the time since the start. Each later one is read as the
/// signed difference from the one before it, which is what survives a wrap. A
/// negative difference is a timestamp out of order (a SysEx buffer that completes
/// after a short message that came later): it leaves the time where it is, so
/// the time never runs backward and never jumps by a wrap.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Timestamps {
    /// The latest in-order timestamp; none before the first.
    last: Option<u32>,
    elapsed: u64,
}

impl Timestamps {
    /// The time since the input started at the timestamp `millis`.
    pub(crate) fn since_start(&mut self, millis: u32) -> Duration {
        let Some(last) = self.last else {
            // The first timestamp is the time since the start, as it is.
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
mod tests {
    use std::time::Duration;

    use super::Timestamps;

    /// Timestamps `u32::MAX - 5` ms and then `3` ms are 9 ms apart: the second is
    /// after the wrap.
    #[test]
    fn a_timestamp_after_the_wrap_is_later_by_the_wrapped_difference() {
        let mut timestamps = Timestamps::default();
        let before = timestamps.since_start(u32::MAX - 5);
        let after = timestamps.since_start(3);
        assert_eq!(before, Duration::from_millis(u64::from(u32::MAX) - 5));
        assert_eq!(after - before, Duration::from_millis(9));
    }

    /// Three timestamps across two wraps: each step is the difference modulo 2^32.
    #[test]
    fn timestamps_across_two_wraps_accumulate() {
        let mut timestamps = Timestamps::default();
        let step = 0x7FFF_FFFF_u32;
        let times: Vec<u64> = [step, step.wrapping_mul(2), step.wrapping_mul(3)]
            .map(|m| timestamps.since_start(m).as_millis() as u64)
            .into();
        assert_eq!(
            times,
            [u64::from(step), 2 * u64::from(step), 3 * u64::from(step)]
        );
        // The third timestamp is past 2^32 ms in total: the wraps are counted.
        assert!(times[2] > u64::from(u32::MAX));
    }

    /// A timestamp 3 ms before the last holds the time, and the next in-order timestamp
    /// continues from it.
    #[test]
    fn an_out_of_order_timestamp_holds_the_time() {
        let mut timestamps = Timestamps::default();
        assert_eq!(timestamps.since_start(100), Duration::from_millis(100));
        assert_eq!(timestamps.since_start(97), Duration::from_millis(100));
        assert_eq!(timestamps.since_start(105), Duration::from_millis(105));
    }
}
