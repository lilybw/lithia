// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What an output, or a node's own value in a run, still awaits: its latest write, and the value handed to it that has
//! not arrived (spec §3.6, §3.7).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::Failure;
use crate::engine::sync::{AtomicU64, Mutex};

/// The write a value handed to a slot was, by the slot's count of writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WriteCount(u64);

/// The writes one output, or one run's own value, has taken, and what the latest of them still awaits or failed with. A
/// later write, from the body or from outside, makes both the earlier write's, which no longer counts.
pub(crate) struct LatestWrite {
    writes: AtomicU64,
    /// The write whose value is awaited; none, 0, or an earlier one where nothing is.
    awaited: AtomicU64,
    /// The write whose value failed to arrive, with why.
    failed: Mutex<Option<(WriteCount, Arc<Failure>)>>,
}

impl Default for LatestWrite {
    fn default() -> LatestWrite {
        LatestWrite { writes: AtomicU64::new(0), awaited: AtomicU64::new(0), failed: Mutex::new(None) }
    }
}

impl LatestWrite {
    /// Counts a write whose value is there.
    pub(crate) fn written(&self) {
        self.writes.fetch_add(1, Ordering::SeqCst);
    }

    /// Counts a write whose value is awaited.
    pub(crate) fn awaits(&self) -> WriteCount {
        let count: u64 = self.writes.fetch_add(1, Ordering::SeqCst) + 1;
        self.awaited.store(count, Ordering::SeqCst);
        WriteCount(count)
    }

    /// Whether `write` is still the latest.
    pub(crate) fn is_latest(&self, write: WriteCount) -> bool {
        self.writes.load(Ordering::SeqCst) == write.0
    }

    /// Whether the latest write's value is still awaited.
    pub(crate) fn is_awaiting(&self) -> bool {
        self.awaited.load(Ordering::SeqCst) == self.writes.load(Ordering::SeqCst).max(1)
    }

    /// Ends the wait of `write`, whose value arrived, failed or was dropped.
    pub(crate) fn arrived(&self, write: WriteCount) {
        let _ = self.awaited.compare_exchange(write.0, 0, Ordering::SeqCst, Ordering::SeqCst);
    }

    /// Ends the wait of `write` with `failure`.
    pub(crate) fn fail(&self, write: WriteCount, failure: Failure) {
        *self.failed.lock() = Some((write, Arc::new(failure)));
        self.arrived(write);
    }

    /// Why the latest write's value never arrived, if it did not.
    pub(crate) fn failure(&self) -> Option<Arc<Failure>> {
        let failed = self.failed.lock();
        failed.as_ref().filter(|(write, _)| self.is_latest(*write)).map(|(_, failure)| failure.clone())
    }
}
