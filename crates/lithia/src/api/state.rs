// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! States, failures and the ghost error (spec §3.3, §3.4).

use std::fmt;
use std::sync::Arc;

use crate::Site;

/// A node's state, as its readers and children see it; its failure is its `node.error()`.
/// `if parent.node.state().get() == State::Failed { eprintln!("{:?}", parent.node.error().get()); }`
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum State {
    /// The node holds its latest item and no run is pending, or it was disposed under `disposed: MASK`.
    Ready,
    /// A run is in flight and has not produced an item yet, or the node was disposed under `disposed: PEND`.
    Pending,
    /// The last run panicked, the node failed through its parents, or its runtime shut down.
    Failed,
    /// The node was freed by `lithia::dispose` under `disposed: FAIL`, the default.
    Ghost,
}

/// Why a node failed: its own panic, or its parents' failures under `resilience`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Failure {
    /// The panic message, or why its parents failed it.
    pub message: String,
    /// Where the failed node was created.
    pub site: Site,
    /// The failures of the parents that caused this one, then the node's own while it has failed by itself as well.
    pub causes: Vec<Arc<Failure>>,
}

impl Failure {
    /// A failure with no causes.
    pub(crate) fn new(message: impl Into<String>, site: Site) -> Failure {
        Failure { message: message.into(), site, causes: Vec::new() }
    }

    /// Whether both are one failure: the same one, or two put together from the same causes (spec §9.2).
    pub(crate) fn is_the_same_as(&self, other: &Failure) -> bool {
        let of_the_same_causes = || -> bool {
            !self.causes.is_empty()
                && self.causes.len() == other.causes.len()
                && self
                    .causes
                    .iter()
                    .zip(&other.causes)
                    .all(|(one, two): (&Arc<Failure>, &Arc<Failure>)| Arc::ptr_eq(one, two))
                && self.message == other.message
                && self.site == other.site
        };
        std::ptr::eq(self, other) || of_the_same_causes()
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.site)
    }
}

/// The first cause is the source; the others are in `causes`.
impl std::error::Error for Failure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.causes.first().map(|cause: &Arc<Failure>| &**cause as &(dyn std::error::Error + 'static))
    }
}

/// Error returned by `try_get` on a node that was disposed, and by the `try_` writes on one that has ended too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisposedError;

impl fmt::Display for DisposedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the node was disposed or has ended")
    }
}

impl std::error::Error for DisposedError {}

/// Error returned by `try_set` on a node that was disposed or has ended, holding the value it was not given.
/// `if let Err(lithia::SetError(order)) = queue.try_set(order) { retry.push(order); }`
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SetError<K>(pub K);

impl<K> SetError<K> {
    /// The value that was not written.
    /// `if let Err(order) = queue.try_set(order).map_err(SetError::into_inner) { retry.push(order); }`
    pub fn into_inner(self) -> K {
        self.0
    }
}

impl<K> fmt::Debug for SetError<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SetError { .. }")
    }
}

impl<K> fmt::Display for SetError<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the node was disposed or has ended, so the value was not written")
    }
}

impl<K> std::error::Error for SetError<K> {}

impl<K> From<SetError<K>> for DisposedError {
    fn from(_: SetError<K>) -> DisposedError {
        DisposedError
    }
}
