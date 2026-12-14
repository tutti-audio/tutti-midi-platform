//! The decisions of making a UMP Endpoint that declares Function Blocks, which need
//! no OS call: how a registration that reports failure without an error is read,
//! and an object that is taken down unless it was released.

/// How `registerFunctionBlocks:markAsStatic:error:` failed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RegisterFailure<E> {
    /// CoreMIDI returned an `NSError`.
    Refused(E),
    /// It returned `NO` with no `NSError`.
    Unreported,
}

/// The outcome of a registration that reported a failure.
///
/// A refusal is its error. A `NO` without an error is accepted when the endpoint
/// holds `count` blocks, which `held` reads, and is `unreported` otherwise: a
/// count that differs means the blocks were not registered.
pub(crate) fn settle_register<E>(
    result: Result<(), RegisterFailure<E>>,
    count: usize,
    held: impl FnOnce() -> usize,
    unreported: E,
) -> Result<(), E> {
    match result {
        Ok(()) => Ok(()),
        Err(RegisterFailure::Refused(error)) => Err(error),
        Err(RegisterFailure::Unreported) if held() == count => Ok(()),
        Err(RegisterFailure::Unreported) => Err(unreported),
    }
}

/// An object that is taken down when dropped unless it was released first.
///
/// An endpoint that is enabled must be disabled before it is released, so an
/// unfinished creation that is dropped, or fails, takes it down.
pub(crate) struct TakeDown<T> {
    held: Option<T>,
    dispose: fn(T),
}

impl<T> TakeDown<T> {
    /// Holds `held`; `dispose` takes it down.
    pub(crate) fn new(held: T, dispose: fn(T)) -> Self {
        Self {
            held: Some(held),
            dispose,
        }
    }

    /// The held object, until it is taken down or released.
    pub(crate) fn get(&self) -> Option<&T> {
        self.held.as_ref()
    }

    /// Takes the object down now.
    pub(crate) fn dispose(&mut self) {
        if let Some(held) = self.held.take() {
            (self.dispose)(held);
        }
    }

    /// The object, no longer taken down on drop: the creation finished.
    pub(crate) fn release(&mut self) -> Option<T> {
        self.held.take()
    }
}

impl<T> Drop for TakeDown<T> {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn an_unreported_registration_is_accepted_only_when_the_held_count_matches() {
        let unreported = || Err(RegisterFailure::<&str>::Unreported);
        assert_eq!(settle_register(unreported(), 2, || 2, "none"), Ok(()));
        assert_eq!(settle_register(unreported(), 2, || 1, "none"), Err("none"));
        assert_eq!(settle_register(unreported(), 2, || 3, "none"), Err("none"));
        assert_eq!(
            settle_register(Err(RegisterFailure::Refused("no")), 2, || 2, "none"),
            Err("no"),
            "a refusal is never accepted"
        );
    }

    #[test]
    fn an_unfinished_object_is_taken_down_on_drop_and_a_released_one_is_not() {
        thread_local!(static DOWN: Cell<u32> = const { Cell::new(0) });
        fn down(_: u8) {
            DOWN.with(|d| d.set(d.get() + 1));
        }
        drop(TakeDown::new(1, down));
        assert_eq!(DOWN.with(Cell::get), 1);
        let mut finished = TakeDown::new(2, down);
        assert_eq!(finished.release(), Some(2));
        drop(finished);
        assert_eq!(DOWN.with(Cell::get), 1);
        let mut failed = TakeDown::new(3, down);
        failed.dispose();
        drop(failed);
        assert_eq!(
            DOWN.with(Cell::get),
            2,
            "a disposed object is taken down once"
        );
    }
}
