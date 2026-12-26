//! alsa-lib's opaque records (`snd_seq_port_info_t` and the like): one owned handle over
//! every record that `snd_*_malloc` allocates and `snd_*_free` frees.

use std::os::raw::c_int;
use std::ptr::NonNull;

use crate::error::{Error, Operation, check};
use crate::sys;

/// A record type alsa-lib allocates with `snd_*_malloc` and frees with `snd_*_free`.
pub(crate) trait Malloc {
    /// The `snd_*_malloc` that allocates one.
    const MALLOC: Operation;

    /// `snd_*_malloc`: writes a new record's address to `ptr`.
    ///
    /// # Safety
    ///
    /// `ptr` must be valid for a write of one pointer.
    unsafe fn malloc(ptr: *mut *mut Self) -> c_int;

    /// `snd_*_free`.
    ///
    /// # Safety
    ///
    /// - `ptr` must have come from [`malloc`](Self::malloc).
    /// - It must not have been freed before, and must not be used afterwards: either is
    ///   undefined behavior.
    unsafe fn free(ptr: *mut Self);
}

/// An owned `T` record, freed on drop.
pub(crate) struct Record<T: Malloc>(NonNull<T>);

// SAFETY: the record is plain memory alsa-lib fills on a call; it is owned by this
// value alone and used through `&mut self` or `&self` of its one owner.
unsafe impl<T: Malloc> Send for Record<T> {}

impl<T: Malloc> Record<T> {
    /// A new zeroed record.
    ///
    /// # Errors
    ///
    /// `snd_*_malloc`'s code (`-ENOMEM`).
    pub(crate) fn new() -> Result<Self, Error> {
        let mut ptr: *mut T = std::ptr::null_mut();
        // SAFETY: `ptr` is a valid out-pointer.
        let rc = unsafe { T::malloc(&mut ptr) };
        check(rc, T::MALLOC)?;
        // alsa-lib's `snd_*_malloc` is `calloc`: it returns `-ENOMEM` and not a null
        // pointer, so a zero code leaves a record.
        Ok(Self(
            NonNull::new(ptr).expect("a zero snd_*_malloc code writes a record"),
        ))
    }

    pub(crate) fn as_ptr(&self) -> *mut T {
        self.0.as_ptr()
    }
}

impl<T: Malloc> Drop for Record<T> {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and freed here, once.
        unsafe { T::free(self.0.as_ptr()) };
    }
}

impl<T: Malloc> std::fmt::Debug for Record<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Record").field(&self.0).finish()
    }
}

/// Implements [`Malloc`] for a record type from its two alsa-lib functions.
macro_rules! malloc_record {
    ($($record:ident, $operation:ident, $malloc:ident, $free:ident;)*) => {$(
        impl Malloc for sys::$record {
            const MALLOC: Operation = Operation::$operation;

            unsafe fn malloc(ptr: *mut *mut Self) -> c_int {
                // SAFETY: the caller's contract is the function's.
                unsafe { sys::$malloc(ptr) }
            }

            unsafe fn free(ptr: *mut Self) {
                // SAFETY: the caller's contract is the function's.
                unsafe { sys::$free(ptr) }
            }
        }
    )*};
}

malloc_record! {
    snd_seq_port_info_t, PortInfoMalloc, snd_seq_port_info_malloc, snd_seq_port_info_free;
    snd_seq_client_info_t, ClientInfoMalloc, snd_seq_client_info_malloc, snd_seq_client_info_free;
    snd_seq_client_pool_t, ClientPoolMalloc, snd_seq_client_pool_malloc, snd_seq_client_pool_free;
    snd_seq_queue_status_t, QueueStatusMalloc, snd_seq_queue_status_malloc, snd_seq_queue_status_free;
    snd_ump_block_info_t, UmpBlockInfoMalloc, snd_ump_block_info_malloc, snd_ump_block_info_free;
    snd_ump_endpoint_info_t, UmpEndpointInfoMalloc, snd_ump_endpoint_info_malloc, snd_ump_endpoint_info_free;
}
