// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! How a run ends: with the value its body returns as its last item, or, for a body that emits its node's value
//! itself, with that or nothing, as the returned type says; and the creation of such bodies' nodes (spec §3.6).

use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{KeyOption, Options};
use crate::engine::graph::node::{BodyCode, BoxFut};
use crate::engine::graph::outputs::{OutputCell, OutputCells};
use crate::engine::graph::parts::{BodyAndValue, ChromaPart, NamedOutputs, NoOutputs, chroma};
use crate::engine::run::emit::{EmitCollector, emit, run_of_this_body};
use crate::expand::awaited::awaiting_handed;
use crate::expand::capture::Captured;
use crate::expand::create::{derived_node, leased, source, source_node};
use crate::expand::hosts::source_host_node;
use crate::expand::inferred::{AwaitsReturnedFuture, KeepsReturnedValue};
use crate::expand::named::Never;
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::{OutputDecl, OutputIndex, outputs_of};
use crate::expand::traits::InitDefault;
use crate::{NodeValue, Site};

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

impl KeepsReturnedValue {
    /// What `body` returns, beside the type of its node's own value, `out`.
    pub fn __lithia_returned<B: FnOnce() -> R, R, K>(
        self,
        _body: &B,
        _out: OutputIndex<K>,
    ) -> ReturnedValueTarget<R, K> {
        ReturnedValueTarget::of()
    }

    /// The derived node of a synchronous body that emits its node's value itself, whose runs end as `end` says.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn __lithia_derived_emitting<K, B, R, E, O, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        _out: OutputIndex<K>,
        (body, end): (B, E),
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        B: Fn() -> R + Send + Sync + 'static,
        E: LastItem<R, K>,
        O: FnOnce(bool) -> Vec<OutputDecl>,
    {
        let code: BodyCode<K> =
            BodyCode::Sync { call: Arc::new(move || -> Option<K> { end.last_item(body()) }), emits_node: true };
        let outputs: OutputCells = outputs_of(outputs(true));
        derived_emitting::<K, chroma::Sync, Key>(site, deps, captured, init, code, options, default_comparator, outputs)
    }
}

impl AwaitsReturnedFuture {
    /// What the future `body` returns gives, beside the type of its node's own value, `out`.
    pub fn __lithia_returned<B, F, K>(self, _body: &B, _out: OutputIndex<K>) -> ReturnedValueTarget<F::Output, K>
    where
        B: FnOnce() -> F,
        F: Future,
    {
        ReturnedValueTarget::of()
    }

    /// The derived node of an async body that emits its node's value itself, whose runs end as `end` says.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn __lithia_derived_emitting<K, B, F, E, O, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        _out: OutputIndex<K>,
        (body, end): (B, E),
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        B: Fn() -> F + Send + Sync + 'static,
        F: Future + Send + 'static,
        E: LastItem<F::Output, K>,
        O: FnOnce(bool) -> Vec<OutputDecl>,
    {
        // The body runs in the run's first poll, as an async body's code before its first `.await` does (spec §8).
        let body: Arc<B> = Arc::new(body);
        let future = move || -> BoxFut<Option<K>> {
            let body: Arc<B> = Arc::clone(&body);
            Box::pin(awaiting_handed(giving_last_item(async move { body().await }, end)))
        };
        let code: BodyCode<K> = BodyCode::Async { future: Arc::new(future), emits_node: true };
        let outputs: OutputCells = outputs_of(outputs(false));
        derived_emitting::<K, chroma::Async, Key>(
            site,
            deps,
            captured,
            init,
            code,
            options,
            default_comparator,
            outputs,
        )
    }
}

/// The derived node of a body that emits its node's value itself, a host-node where it has outputs.
#[allow(clippy::too_many_arguments)]
pub(super) fn derived_emitting<K: NodeValue, Chroma: ChromaPart, Key: KeyOption>(
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    code: BodyCode<K>,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: OutputCells,
) -> DerivedHandle<K> {
    if outputs.is_empty() {
        derived_node::<K, Chroma, NoOutputs, Key>(
            site,
            deps,
            captured,
            init,
            code,
            options,
            default_comparator,
            outputs,
        )
    } else {
        derived_node::<K, Chroma, NamedOutputs, Key>(
            site,
            deps,
            captured,
            init,
            code,
            options,
            default_comparator,
            outputs,
        )
    }
}

/// What the async block `block` gives, beside the type of its node's own value, `out`.
#[doc(hidden)]
pub fn block_returned<F: Future, K>(_block: &F, _out: OutputIndex<K>) -> ReturnedValueTarget<F::Output, K> {
    ReturnedValueTarget::of()
}

/// Creates a source node fed by an async block that emits its node's value itself, as a stream's loop does, a
/// host-node where it has outputs; pending with `init` until its first item (spec §3.6, §8).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn source_async_emitting<K, F, E, O, Key>(
    site: &'static Site,
    captured: &Captured,
    init: K,
    _out: OutputIndex<K>,
    (block, end): (F, E),
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: O,
) -> SourceHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    F: Future + Send + 'static,
    E: LastItem<F::Output, K>,
    O: FnOnce(bool) -> Vec<OutputDecl>,
{
    let code: BodyCode<K> = BodyCode::Once { block: leased(captured, awaiting_handed(giving_last_item(block, end))), emits_node: true };
    let outputs: OutputCells = outputs_of(outputs(false));
    if outputs.is_empty() {
        source_node::<K, chroma::Async, NoOutputs, BodyAndValue<K>, Key>(
            site,
            captured,
            init,
            Some(code),
            options,
            default_comparator,
            outputs,
        )
    } else {
        source_node::<K, chroma::Async, NamedOutputs, BodyAndValue<K>, Key>(
            site,
            captured,
            init,
            Some(code),
            options,
            default_comparator,
            outputs,
        )
    }
}

/// What a source host-node's own value is until its body first emits it (spec §3.7 rules 4, 5).
#[doc(hidden)]
pub enum OwnValueStart<K> {
    /// Nothing: its body emits it on every path, or returns it, so its creation run always gives it.
    EmittedOnEveryPath,
    /// Its `init`, or its type's default.
    Given(K),
}

/// Creates a source node whose body emits its value itself, running it now, a host-node where it has outputs: its own
/// value starts as an output does, with what the body emits, or `start` until then (spec §3.6, §3.7 rules 4, 5).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn source_host_emitting<K, B, R, E, O>(
    site: &'static Site,
    start: OwnValueStart<K>,
    _out: OutputIndex<K>,
    (body, end): (B, E),
    options: Options<K>,
    default_comparator: PickDefaultComparator<K>,
    outputs: O,
) -> SourceHandle<K>
where
    K: NodeValue,
    B: FnOnce() -> R,
    E: LastItem<R, K>,
    O: FnOnce() -> Vec<OutputDecl>,
{
    let options: Options<K> = options.or_implicit(default_comparator);
    // An output's cell until the node exists: the emits compare and land there as an output's do.
    let (start, always_emitted): (Option<K>, bool) = match start {
        OwnValueStart::EmittedOnEveryPath => (None, true),
        OwnValueStart::Given(value) => (Some(value), false),
    };
    let own: Arc<OutputCell<K>> = Arc::new(OutputCell::new(0, start, always_emitted, options.equals.clone()));
    let outputs: OutputCells = outputs_of(outputs());
    {
        let _sink: EmitCollector = EmitCollector::creation(site, outputs.clone(), Some(own.clone()));
        if let Some(last) = end.last_item(body()) {
            emit(run_of_this_body(), Some(Arc::new(last)), Vec::new());
        }
    }
    let Some(own) = own.take_value() else {
        unreachable!("lithia: a source host-node's body emitted no value for it, and it was given none")
    };
    if outputs.is_empty() {
        return source(site, own, options, default_comparator);
    }
    source_host_node(site, own, outputs, options, default_comparator)
}

impl EndsWithItem {
    /// What a source host-node starts with until its body returns its value: nothing, as it always does.
    pub fn __lithia_start<K>(self, _out: OutputIndex<K>) -> OwnValueStart<K> {
        OwnValueStart::EmittedOnEveryPath
    }
}

impl EndsWithNothing {
    /// What a source host-node starts with where its body may emit it no value: its type's default (spec §4.4).
    pub fn __lithia_start<K: InitDefault>(self, _out: OutputIndex<K>) -> OwnValueStart<K> {
        OwnValueStart::Given(K::__lithia_init())
    }
}

impl EndsWithAnotherType {
    /// Nothing: its body does not compile.
    pub fn __lithia_start<K>(self, _out: OutputIndex<K>) -> OwnValueStart<K> {
        OwnValueStart::EmittedOnEveryPath
    }
}

/// `body` ending with the value it gives as its run's last item: what a body that emits nothing of its node's own
/// value itself is short for (spec §3.6).
pub(super) fn returned_last<F: Future>(body: F) -> BodyGivingLastItem<F, EndsWithItem, F::Output> {
    giving_last_item(body, EndsWithItem)
}

/// `body` ending as `end` says.
fn giving_last_item<F: Future, E: LastItem<F::Output, K>, K>(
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
