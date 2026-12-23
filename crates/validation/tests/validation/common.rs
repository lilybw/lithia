// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What several validation cases share.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::DerivedHandle;

/// The warning for a node freed before its first run got under way.
pub const FIRST_RUN: &str = "freed before its first run";

/// One more than `n`, for `update`.
pub fn bump(n: &u32) -> u32 {
    n + 1
}

/// A row of the keyed cases' lists.
#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub id: u32,
    pub title: String,
}

/// A row with `id` and `title`.
pub fn row(id: u32, title: &str) -> Row {
    Row { id, title: title.to_string() }
}

/// The values of the nodes in `list`, in order.
pub fn texts(list: &DerivedHandle<Vec<DerivedHandle<String>>>) -> Vec<String> {
    list.get().iter().map(|node: &DerivedHandle<String>| (*node.get()).clone()).collect()
}

/// Counts the runs of a body.
pub fn counter() -> Arc<AtomicU32> {
    Arc::new(AtomicU32::new(0))
}

/// The runs `counter` has counted.
pub fn runs(counter: &Arc<AtomicU32>) -> u32 {
    counter.load(Ordering::SeqCst)
}
