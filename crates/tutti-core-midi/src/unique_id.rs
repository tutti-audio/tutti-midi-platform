//! [`UniqueId`]: the number CoreMIDI names an object by.

use std::fmt;

/// A CoreMIDI object's `kMIDIPropertyUniqueID`: an `SInt32` that persists across
/// restarts and device list refreshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UniqueId(i32);

impl UniqueId {
    /// The id with value `raw`.
    #[must_use]
    pub const fn new(raw: i32) -> Self {
        Self(raw)
    }

    /// The value.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }
}

impl From<i32> for UniqueId {
    fn from(raw: i32) -> Self {
        Self::new(raw)
    }
}

impl From<UniqueId> for i32 {
    fn from(id: UniqueId) -> Self {
        id.get()
    }
}

impl fmt::Display for UniqueId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An id prints as its number, which is what Audio MIDI Setup and `MIDIObjectFindByUniqueID`
    /// callers write.
    #[test]
    fn a_unique_id_prints_as_its_number() {
        assert_eq!(UniqueId::new(1234).to_string(), "1234");
        assert_eq!(UniqueId::new(-77).to_string(), "-77");
        assert_eq!(UniqueId::new(i32::MIN).to_string(), "-2147483648");
    }

    #[test]
    fn a_unique_id_converts_from_and_to_its_number_and_orders_by_it() {
        assert_eq!(UniqueId::from(-77), UniqueId::new(-77));
        assert_eq!(i32::from(UniqueId::new(-77)), -77);
        assert!(UniqueId::new(-1) < UniqueId::new(1));
    }
}
