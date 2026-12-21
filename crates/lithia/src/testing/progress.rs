// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Progress signalling for `lithia::testing::settled` (spec §11.3); without `test-util`, nothing.

#![cfg_attr(feature = "test-util", allow(clippy::disallowed_types))] // test support, which models do not run

#[cfg(feature = "test-util")]
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

#[cfg(feature = "test-util")]
use tokio::sync::Notify;

/// Read by every step on every core, so kept apart from what steps write.
#[cfg(feature = "test-util")]
static WAITERS: crate::engine::sync::Padded<AtomicUsize> = crate::engine::sync::Padded(AtomicUsize::new(0));
#[cfg(feature = "test-util")]
static SEQ: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "test-util")]
static NOTIFY: Notify = Notify::const_new();

/// Signals a change of scheduler state; free unless something waits on `settled`, and nothing without `test-util`.
#[inline]
pub(crate) fn bump() {
    #[cfg(feature = "test-util")]
    if WAITERS.load(Ordering::SeqCst) > 0 {
        SEQ.fetch_add(1, Ordering::SeqCst);
        NOTIFY.notify_waiters();
    }
}

/// Counts progress events; a waiter compares readings taken before and after it checks.
#[cfg(feature = "test-util")]
pub(crate) type SettleSeq = u64;

/// Registers a waiter until dropped.
#[cfg(feature = "test-util")]
pub(crate) struct Waiter(());

#[cfg(feature = "test-util")]
impl Waiter {
    pub(crate) fn new() -> Waiter {
        WAITERS.fetch_add(1, Ordering::SeqCst);
        Waiter(())
    }

    /// Current progress sequence number.
    pub(crate) fn seq(&self) -> SettleSeq {
        SEQ.load(Ordering::SeqCst)
    }

    /// The notifier signalled by every bump.
    pub(crate) fn notify(&self) -> &'static Notify {
        &NOTIFY
    }
}

#[cfg(feature = "test-util")]
impl Drop for Waiter {
    fn drop(&mut self) {
        let before: usize = WAITERS.fetch_sub(1, Ordering::SeqCst);
        debug_assert!(before > 0, "lithia: more settle waiters left than registered");
    }
}
