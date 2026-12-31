// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! How a run ends: with the value its body returns as its last item, or, for a body that emits its node's value
//! itself, with that or nothing, as the returned type says (spec §3.6).

use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};

use crate::expand::named::Never;
use crate::expand::outputs::OutputIndex;
use crate::expand::traits::InitDefault;

/// The last item of a run whose body returned an `R`, for a node of value type `K`.
/// `let last: Option<u32> = EndsWithItem.last_item(3u32);`
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this body emits its node's value as `{K}`, and returns `{R}`",
    label = "a body that emits `node` returns `{K}` or nothing"
)]
pub trait LastItem<R, K>: Copy + Send + Sync + 'static {
    /// The item, or none where the body returned nothing.
    fn last_item(self, returned: R) -> Option<K>;
}

/// The end of a body that returns a value of its node's type: `emit { node: value }` as its last act.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct EndsWithItem;

/// The end of a body that emits its node's value itself and returns `()`: nothing more.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct EndsWithNothing;

/// The end of a body that emits its node's value itself and returns another type, which does not compile.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct EndsWithAnotherType;

impl<K> LastItem<K, K> for EndsWithItem {
    #[inline(always)]
    fn last_item(self, returned: K) -> Option<K> {
        Some(returned)
    }
}

impl<R: ReturnsNothing, K> LastItem<R, K> for EndsWithNothing {
    #[inline(always)]
    fn last_item(self, _: R) -> Option<K> {
        None
    }
}

impl<R, K> LastItem<R, K> for EndsWithAnotherType {
    fn last_item(self, _: R) -> Option<K> {
        None
    }
}

/// The type of a body that returns nothing: `()`, or `!` where it never returns. A type still open is neither, so it
/// is rustc's "type annotations needed" rather than taken for `()`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this body emits its node's value and ends in none, and returns `{Self}` from within",
    label = "a `return` in this body gives `{Self}`",
    note = "end the body with a value of the node's type too, or write `emit {{ node: value }}; return;` in place of `return value`"
)]
pub trait ReturnsNothing {}

#[diagnostic::do_not_recommend]
impl ReturnsNothing for () {}

#[diagnostic::do_not_recommend]
impl ReturnsNothing for Never {}

/// What a body that emits its node's value itself returns, `R`, beside the node's value type `K`, for the probes
/// below. `(&&&ReturnedValueTarget::<(), u32>::of()).__lithia_end()`
#[doc(hidden)]
pub struct ReturnedValueTarget<R, K>(PhantomData<fn() -> (R, K)>);

impl<R, K> ReturnedValueTarget<R, K> {
    /// The target of these two types.
    pub fn of() -> ReturnedValueTarget<R, K> {
        ReturnedValueTarget(PhantomData)
    }
}

/// First choice: a body that returns nothing, whatever the node's type, which it may leave open; an effect that emits
/// its `()` itself emits no second one.
#[doc(hidden)]
pub trait ReturnedValueViaNothing {
    fn __lithia_end(&self) -> EndsWithNothing {
        EndsWithNothing
    }
}

impl<R: ReturnsNothing, K> ReturnedValueViaNothing for &&ReturnedValueTarget<R, K> {}

/// Second choice: a body that returns a value of the node's type.
#[doc(hidden)]
pub trait ReturnedValueViaItem {
    fn __lithia_end(&self) -> EndsWithItem {
        EndsWithItem
    }
}

impl<K> ReturnedValueViaItem for &ReturnedValueTarget<K, K> {}

/// Last choice: a body that returns another type, which `IsNodesValue` refuses.
#[doc(hidden)]
pub trait ReturnedValueViaAnotherType<R, K> {
    fn __lithia_end(&self) -> EndsWithAnotherType
    where
        R: IsNodesValue<K>,
    {
        EndsWithAnotherType
    }
}

impl<R, K> ReturnedValueViaAnotherType<R, K> for ReturnedValueTarget<R, K> {}

/// What a body that emits its node's value itself may return: a value of the node's type `K`, or `()`.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this body emits its node's value as `{K}`, and returns `{Self}`",
    label = "expected `{K}` or `()`, found `{Self}`",
    note = "a body that emits `node` ends with a last value of the node's type, as `emit {{ node: value }}` does, or returns nothing"
)]
pub trait IsNodesValue<K> {}

#[diagnostic::do_not_recommend]
impl<K> IsNodesValue<K> for K {}

/// What the async block `block` gives, beside the type of its node's own value, `out`.
#[doc(hidden)]
pub fn block_returned<F: Future, K>(_block: &F, _out: OutputIndex<K>) -> ReturnedValueTarget<F::Output, K> {
    ReturnedValueTarget::of()
}

impl EndsWithItem {
    /// What a source node of a block that emits starts with, given no `init`, until its body returns its value: none.
    pub fn __lithia_start<K>(self, _out: OutputIndex<K>) -> Option<K> {
        None
    }
}

impl EndsWithNothing {
    /// What it starts with where its body may emit it no value: its type's default (spec §4.4).
    pub fn __lithia_start<K: InitDefault>(self, _out: OutputIndex<K>) -> Option<K> {
        Some(K::__lithia_init())
    }
}

impl EndsWithAnotherType {
    /// None: its body does not compile.
    pub fn __lithia_start<K>(self, _out: OutputIndex<K>) -> Option<K> {
        None
    }
}

/// `body` ending as `end` says.
pub(super) fn giving_last_item<F: Future, E: LastItem<F::Output, K>, K>(
    body: F,
    end: E,
) -> BodyGivingLastItem<F, E, K> {
    BodyGivingLastItem { body, end, item: PhantomData }
}

pin_project_lite::pin_project! {
    /// A body's future, whose output is its run's last item, or none.
    pub(super) struct BodyGivingLastItem<F, E, K> {
        #[pin]
        body: F,
        end: E,
        item: PhantomData<fn() -> K>,
    }
}

impl<F: Future, E: LastItem<F::Output, K>, K> Future for BodyGivingLastItem<F, E, K> {
    type Output = Option<K>;

    #[inline]
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<K>> {
        let ending = self.project();
        let end: E = *ending.end;
        ending.body.poll(cx).map(|returned: F::Output| -> Option<K> { end.last_item(returned) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::needless_borrow)] // the probes' layers, as `node!` writes them
    fn a_run_ends_with_a_value_of_its_nodes_type_and_with_nothing_for_unit() {
        assert_eq!((&&&ReturnedValueTarget::<u32, u32>::of()).__lithia_end().last_item(3u32), Some(3u32));
        assert_eq!(LastItem::<(), u32>::last_item((&&&ReturnedValueTarget::<(), u32>::of()).__lithia_end(), ()), None);
        // An effect that emits its `()` itself returns nothing more.
        assert_eq!(LastItem::<(), ()>::last_item((&&&ReturnedValueTarget::<(), ()>::of()).__lithia_end(), ()), None);
    }
}
