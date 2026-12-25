// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a named sub-graph's expansion calls: its captures' clones, the checks of its fields and its body's value, and
//! what its views' `values()` and `set_values()` reach (spec §4.2, §4.3).

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use crate::engine::context::{self, BatchTarget, Frame};
use crate::engine::graph::scope;
use crate::engine::protocol::batch::Batch;

/// Clones `value` for a body, recorded as a capture its body only reads (spec §4.2).
#[doc(hidden)]
pub fn read_only_clone<T: Clone>(value: &T) -> T {
    crate::expand::capture::read_only(|| value.clone())
}

/// Stands for a sub-node's type a named site does not write, which `node!` reports at the sub-node.
#[doc(hidden)]
pub enum Untyped {}

/// A function pointer's output, through which stable Rust names `!`, the type of what never completes.
pub(super) trait TypeofNever {
    /// The function's output.
    type Output;
}

impl<T> TypeofNever for fn() -> T {
    type Output = T;
}

/// `!`, the value of a body that never completes, such as one ending in `loop {}` or `panic!()`.
pub(super) type Never = <fn() -> ! as TypeofNever>::Output;

/// The value a named sub-graph's body ends with where its host-node holds `()`: `()`, or none (spec §4.3).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "a named sub-graph's host-node holds `()` unless its type is written: `|n|: T (…)`",
    label = "this value is not `()`",
    note = "write the host-node's type after its parameters, as `|n|: u32 (a, b) {{ … }}`, or end the body with `;`"
)]
pub trait HasUnitHost {}

#[diagnostic::do_not_recommend]
impl HasUnitHost for () {}

#[diagnostic::do_not_recommend]
impl HasUnitHost for Never {}

/// Checks the value a named sub-graph's body ends with, where its host-node holds `()` (spec §4.3).
#[doc(hidden)]
pub fn unit_host<T: HasUnitHost>(_: T) {}

/// A named type's view that reads, whose `pub` sub-nodes' values, cloned, fill its values' view; `types!()`
/// implements it where each value is `Clone`, for `values()` of it and of the types that hold it (spec §4.3).
#[doc(hidden)]
pub trait Values: crate::Views {
    /// Each `pub` sub-node's value, cloned, as its values' view, `PosDto`.
    fn __lithia_values(&self) -> Self::Dto;
}

/// A named type's set-only view, which writes its `pub` source sub-nodes from its values' view; `types!()`
/// implements it, for `set_values()` of it and of the types that hold it (spec §4.3).
#[doc(hidden)]
pub trait SetValues: crate::Views {
    /// Writes each `pub` source sub-node's value from `values`, leaving the others' out.
    fn __lithia_set_values(&self, values: Self::Dto);
}

/// Runs `f`, whose writes form one batch: the current one in a lithia task or body, else one delivered when `f`
/// returns or unwinds, as `spawn_blocking`'s outside a body (spec §4.3, §6.2).
#[doc(hidden)]
pub fn one_batch(f: impl FnOnce()) {
    if context::with_frame(|frame: Option<&Frame>| frame.is_some()) {
        return f();
    }
    let target: BatchTarget = BatchTarget::Scope(scope::foreign_task_scope());
    let frame: Frame = Frame::new(target.clone());
    let result: std::thread::Result<()> = context::entered(&frame, || catch_unwind(AssertUnwindSafe(f)));
    let batch: Batch = frame.take_batch();
    drop(frame);
    crate::engine::protocol::deliver::deliver(&target, batch);
    if let Err(panic) = result {
        resume_unwind(panic);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::options::{Options, Policies};
    use crate::api::site::SupportHeldCounter;
    use crate::expand::options::DefaultComparator;
    use crate::{Site, SourceHandle};

    fn here() -> &'static str {
        "tests"
    }

    static HELD: SupportHeldCounter = SupportHeldCounter::new();
    static SITE: Site = Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

    #[test]
    fn one_batch_collects_the_writes_made_outside_a_task_into_one_batch() {
        let n: SourceHandle<u32> =
            crate::expand::create::source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None);
        let pending = || -> Option<usize> {
            context::with_frame(|frame: Option<&Frame>| frame.map(|frame: &Frame| frame.batch_mut().writes.len()))
        };
        assert_eq!(pending(), None, "no frame outside a task");
        let mut seen: Option<usize> = None;
        one_batch(|| {
            n.set(1);
            n.set(2);
            seen = pending();
        });
        // Both writes waited in one batch, delivered when the closure returned.
        assert_eq!((seen, pending(), *crate::Readable::get(&n)), (Some(2), None, 2));
    }
}
