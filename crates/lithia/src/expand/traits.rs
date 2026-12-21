// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The hidden traits `node!`'s expansions dispatch on: initial values, captures and moves (spec §4.2).

/// Supplies the initial value of a node without `init`, through `Default`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no `Default`, so this node needs an initial value",
    label = "add `init: …` to the node! options",
    note = "derived nodes and async source nodes start with `init`, or `K::default()` when it is left out"
)]
pub trait InitDefault: Sized {
    /// The value a node starts with when `init` is left out (spec §4.4).
    fn __lithia_init() -> Self;
}

impl<T: Default> InitDefault for T {
    fn __lithia_init() -> Self {
        T::default()
    }
}

/// Supplies the first value of an output without `init`, through `Default` (spec §3.7 rule 5).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this output may be read before it is emitted, and `{Self}` has no `Default`",
    label = "add `init: …` to its options",
    note = "an output is pending with `init`, or its type's default, until its body first emits it"
)]
pub trait OutputDefault: Sized {
    /// The value an output starts with when `init` is left out.
    fn __lithia_output_init() -> Self;
}

impl<T: Default> OutputDefault for T {
    fn __lithia_output_init() -> Self {
        T::default()
    }
}

/// Bound on values a `node!` body captures by cloning (spec §4.2).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is captured by a node! body but is not `Clone`",
    label = "captured here",
    note = "wrap the part that is not `Clone` in `Arc` and capture node handles beside it, or write `move` and manage the capture yourself"
)]
pub trait IsCapturable: Clone {}

#[diagnostic::do_not_recommend]
impl<T: Clone> IsCapturable for T {}

/// Bound on values a `node!` body captures: a body runs on any worker thread (spec §4.2).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`{Self}` is captured by a node! body but is not `Send + Sync + 'static`",
    label = "captured here",
    note = "a body runs on any worker thread: replace `Rc` with `Arc`, and `RefCell` or `Cell` with `Mutex`, `RwLock` or an atomic"
)]
pub trait IsCapturableSend: Send + Sync + 'static {}

#[diagnostic::do_not_recommend]
impl<T: Send + Sync + 'static> IsCapturableSend for T {}

/// Clones a captured value; method syntax looks through one reference, so a capture of a
/// capture clones the value rather than the reference.
#[doc(hidden)]
pub trait MethodResolutionCapture {
    /// Clones the value for the body; requires `IsCapturable` and `IsCapturableSend`.
    fn __lithia_capture(&self) -> Self
    where
        Self: IsCapturable + IsCapturableSend;

    /// Like `__lithia_capture`; handle types shadow it to record a read-only capture.
    fn __lithia_capture_ro(&self) -> Self
    where
        Self: IsCapturable + IsCapturableSend;

    /// The value a capture would clone, borrowed, for a keyed node's change detection.
    #[inline]
    fn __lithia_capture_ref(&self) -> &Self {
        self
    }
}

impl<T> MethodResolutionCapture for T {
    #[inline]
    fn __lithia_capture(&self) -> Self
    where
        Self: IsCapturable + IsCapturableSend,
    {
        self.clone()
    }

    #[inline]
    fn __lithia_capture_ro(&self) -> Self
    where
        Self: IsCapturable + IsCapturableSend,
    {
        self.clone()
    }
}

/// Marks a value a `move` body is about to take; handle types shadow it to flag the handle
/// internal. Called as `(&name).__lithia_move()`, so a reference to a handle is left alone.
#[doc(hidden)]
pub trait MethodResolutionMove {
    /// Does nothing.
    #[inline]
    fn __lithia_move(&self) {}

    /// Like `__lithia_move`; handle types shadow it to record a read-only capture.
    #[inline]
    fn __lithia_move_ro(&self) {}
}

impl<T: ?Sized> MethodResolutionMove for T {}

/// Classifies a field path of a captured value; handle types shadow both methods.
#[doc(hidden)]
pub trait MethodResolutionField {
    /// Whether the path's value is a handle.
    fn __lithia_is_handle(&self) -> bool {
        false
    }

    /// Records the path's node as one the body may write.
    fn __lithia_field(&self) {}
}

impl<T: ?Sized> MethodResolutionField for T {}
