// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Emits of values that can be awaited (spec §3.1, §3.6): such a value is handed to the output it is for, or to the
//! node's own, and the body goes on. Each value's type says which, and so whether the node awaits anything once its body
//! has run: the body itself is a plain closure either way.

use std::future::{Future, IntoFuture};
use std::marker::PhantomData;
use std::sync::Arc;

use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{KeyOption, Options};
use crate::engine::graph::async_block::{AsyncBlock, BlockCode, CurrentBlock};
use crate::engine::graph::load::once_there;
use crate::engine::graph::node::BodyCode;
use crate::engine::graph::outputs::{AnyOutput, AnyValue, OutputCell, OutputCells};
use crate::engine::graph::parts::{NamedOutputs, NoOutputs, chroma};
use crate::engine::run::emit::{self as run_emits, EmitCollector, PolledEmits, RunOfBody, run_of_this_body};
use crate::engine::run::load::UnstartedLoad;
use crate::expand::capture::Captured;
use crate::expand::create::{source, source_node};
use crate::expand::emitting::{LastItem, OwnValueStart, ReturnedValueTarget, derived_emitting};
use crate::expand::hosts::source_host_node;
use crate::expand::made::{InitFor, NoInit};
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::{Emitted, OutputDecl, OutputIndex, emitted, outputs_of};
use crate::expand::traits::OutputDefault;
use crate::{NodeValue, Site};

/// Whether a value emitted, or anything a body emits, is awaited.
#[doc(hidden)]
pub trait EmitChroma: Copy + 'static {
    /// This chroma beside another's: awaited where either is.
    type Beside<Other: EmitChroma>: EmitChroma;
    /// The one value of the type.
    const CHROMA: Self;
}

/// Nothing is awaited: the values are there.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct AllThere;

/// Some value is awaited: a load of the node's run, which goes on after its body.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct SomeAwaited;

impl EmitChroma for AllThere {
    type Beside<Other: EmitChroma> = Other;
    const CHROMA: AllThere = AllThere;
}

impl EmitChroma for SomeAwaited {
    type Beside<Other: EmitChroma> = SomeAwaited;
    const CHROMA: SomeAwaited = SomeAwaited;
}

/// A value written as a bare name, which may name a function to call.
#[doc(hidden)]
pub struct WrittenAsName;

/// Any other value.
#[doc(hidden)]
pub struct WrittenAsExpression;

/// What a value is emitted to has a type still open, which the value fixes.
#[doc(hidden)]
pub struct TypeStillOpen;

/// What a value is emitted to holds a `T`, which a value whose own type is open takes.
#[doc(hidden)]
pub struct HoldsType<T>(PhantomData<fn() -> T>);

/// A value an emit names, for the probes below: its type, how it is written and what it is emitted to.
/// `(&&&&&EmittedCandidate::expression(&v)).__lithia_kind()`
#[doc(hidden)]
#[allow(dead_code)] // the probes read its types alone
pub struct EmittedCandidate<'a, V, Written, Held>(&'a V, PhantomData<(Written, Held)>);

impl<'a, V> EmittedCandidate<'a, V, WrittenAsName, TypeStillOpen> {
    /// A bare name, emitted where the type is still open.
    pub fn name(value: &'a V) -> EmittedCandidate<'a, V, WrittenAsName, TypeStillOpen> {
        EmittedCandidate(value, PhantomData)
    }
}

impl<'a, V> EmittedCandidate<'a, V, WrittenAsExpression, TypeStillOpen> {
    /// Any other value, emitted where the type is still open.
    pub fn expression(value: &'a V) -> EmittedCandidate<'a, V, WrittenAsExpression, TypeStillOpen> {
        EmittedCandidate(value, PhantomData)
    }
}

impl<'a, V, T> EmittedCandidate<'a, V, WrittenAsName, HoldsType<T>> {
    /// A bare name, emitted to `_out`, whose type is known.
    pub fn name_to(value: &'a V, _out: OutputIndex<T>) -> EmittedCandidate<'a, V, WrittenAsName, HoldsType<T>> {
        EmittedCandidate(value, PhantomData)
    }
}

impl<'a, V, T> EmittedCandidate<'a, V, WrittenAsExpression, HoldsType<T>> {
    /// Any other value, emitted to `_out`, whose type is known.
    pub fn expression_to(
        value: &'a V,
        _out: OutputIndex<T>,
    ) -> EmittedCandidate<'a, V, WrittenAsExpression, HoldsType<T>> {
        EmittedCandidate(value, PhantomData)
    }
}

/// The kind of a value emitted as it is.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct EmitsValue;

/// The kind of a function without parameters: its result is emitted.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct EmitsCallResult;

/// The kind of a future: its output is emitted, once it is there.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct EmitsAwaited;

/// The kind of a function without parameters that returns a future: it is called, and the future awaited.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct EmitsAwaitedCall;

/// First choice: a value of the type known already, or one that may be, which takes it.
#[doc(hidden)]
pub trait EmittedViaSameType {
    fn __lithia_kind(&self) -> EmitsValue {
        EmitsValue
    }
}

impl<T, Written> EmittedViaSameType for &&&&EmittedCandidate<'_, T, Written, HoldsType<T>> {}

/// Second choice, for a name: a function without parameters returning a future.
#[doc(hidden)]
pub trait EmittedViaCallAwait {
    fn __lithia_kind(&self) -> EmitsAwaitedCall {
        EmitsAwaitedCall
    }
}

impl<F, O, Held> EmittedViaCallAwait for &&&EmittedCandidate<'_, F, WrittenAsName, Held>
where
    F: FnOnce() -> O,
    O: IntoFuture,
{
}

/// Third choice, for a name: a function without parameters.
#[doc(hidden)]
pub trait EmittedViaCall {
    fn __lithia_kind(&self) -> EmitsCallResult {
        EmitsCallResult
    }
}

impl<F: FnOnce() -> R, R, Held> EmittedViaCall for &&EmittedCandidate<'_, F, WrittenAsName, Held> {}

/// Fourth choice: a future, named or not.
#[doc(hidden)]
pub trait EmittedViaAwait {
    fn __lithia_kind(&self) -> EmitsAwaited {
        EmitsAwaited
    }
}

impl<F: IntoFuture, Written, Held> EmittedViaAwait for &EmittedCandidate<'_, F, Written, Held> {}

/// Last choice: the value itself.
#[doc(hidden)]
pub trait EmittedViaValue {
    fn __lithia_kind(&self) -> EmitsValue {
        EmitsValue
    }
}

impl<V, Written, Held> EmittedViaValue for EmittedCandidate<'_, V, Written, Held> {}

/// A value as its emit takes it: there, or awaited.
#[doc(hidden)]
pub trait EmittedValue {
    /// Whether it is awaited.
    type Chroma: EmitChroma;
    /// Emits it for the run `written_in`: writes it, or hands it over.
    fn emit(self, written_in: RunOfBody);
}

/// A value that is there.
#[doc(hidden)]
pub struct ValueThere(Emitted);

/// A value awaited, for an output or its node's own value.
#[doc(hidden)]
pub struct ValueAwaited<F: Future>(F, OutputIndex<F::Output>);

impl EmittedValue for ValueThere {
    type Chroma = AllThere;

    #[track_caller]
    fn emit(self, written_in: RunOfBody) {
        let ValueThere(Emitted(output, value)): ValueThere = self;
        run_emits::emit(written_in, output, value);
    }
}

impl<F: Future<Output: NodeValue> + Send + 'static> EmittedValue for ValueAwaited<F> {
    type Chroma = SomeAwaited;

    #[track_caller]
    fn emit(self, written_in: RunOfBody) {
        let ValueAwaited(future, out): ValueAwaited<F> = self;
        run_emits::hand(written_in, out.index(), once_there(future));
    }
}

impl EmitsValue {
    /// `value` for `out`.
    pub fn __lithia_value<T: NodeValue>(self, out: OutputIndex<T>, value: T) -> ValueThere {
        ValueThere(emitted(out, value))
    }
}

impl EmitsCallResult {
    /// What `call` gives, for `out`.
    pub fn __lithia_value<T: NodeValue, F: FnOnce() -> T>(self, out: OutputIndex<T>, call: F) -> ValueThere {
        ValueThere(emitted(out, call()))
    }
}

impl EmitsAwaited {
    /// What `future` gives, for `out`; it outlives the body, so it owns what it uses.
    pub fn __lithia_value<F>(self, out: OutputIndex<F::Output>, future: F) -> ValueAwaited<F::IntoFuture>
    where
        F: IntoFuture<Output: NodeValue, IntoFuture: Send + 'static>,
    {
        ValueAwaited(future.into_future(), out)
    }
}

impl EmitsAwaitedCall {
    /// What the future `call` returns gives, for `out`.
    pub fn __lithia_value<C, F>(self, out: OutputIndex<F::Output>, call: C) -> ValueAwaited<F::IntoFuture>
    where
        C: FnOnce() -> F,
        F: IntoFuture<Output: NodeValue, IntoFuture: Send + 'static>,
    {
        ValueAwaited(call().into_future(), out)
    }
}

/// Emits `value` for the run `written_in` (spec §3.6).
#[doc(hidden)]
#[track_caller]
#[inline]
pub fn emit_value<V: EmittedValue>(written_in: RunOfBody, value: V) {
    value.emit(written_in);
}

/// Whether one emit of a body hands its value over, which the value says as the body is read.
/// `let awaits = EmitAwaits::open();`
#[doc(hidden)]
pub struct EmitAwaits<Chroma>(PhantomData<fn() -> Chroma>);

impl<Chroma> EmitAwaits<Chroma> {
    /// Not said yet.
    pub fn open() -> EmitAwaits<Chroma> {
        EmitAwaits(PhantomData)
    }

    /// Said by the emit's `_value`.
    pub fn __lithia_said_by<V: EmittedValue<Chroma = Chroma>>(self, _value: &V) {}
}

impl<Chroma> Clone for EmitAwaits<Chroma> {
    fn clone(&self) -> EmitAwaits<Chroma> {
        *self
    }
}

impl<Chroma> Copy for EmitAwaits<Chroma> {}

/// The chroma of a body with these emits: `(awaits, (awaits, returned))`.
#[doc(hidden)]
pub trait ChromaOfEmits {
    type Chroma: EmitChroma;
}

impl<First: EmitChroma, More: ChromaOfEmits> ChromaOfEmits for (EmitAwaits<First>, More) {
    type Chroma = First::Beside<More::Chroma>;
}

/// The chroma `_emits` give the body.
#[doc(hidden)]
pub fn chroma_of<Emits: ChromaOfEmits>(_emits: Emits) -> Emits::Chroma {
    Emits::Chroma::CHROMA
}

/// A body, for the probes below, beside the type its node holds where that is known.
/// `(&&&ReturnedCandidate::open(&body)).__lithia_returned_kind()`
#[doc(hidden)]
#[allow(dead_code)] // the probes read its types alone
pub struct ReturnedCandidate<'a, Body, Held>(&'a Body, PhantomData<Held>);

impl<'a, Body> ReturnedCandidate<'a, Body, TypeStillOpen> {
    /// The body of a node whose type is still open.
    pub fn open(body: &'a Body) -> ReturnedCandidate<'a, Body, TypeStillOpen> {
        ReturnedCandidate(body, PhantomData)
    }
}

impl<'a, Body, T> ReturnedCandidate<'a, Body, HoldsType<T>> {
    /// The body of a node of `T`s.
    pub fn of(body: &'a Body, _out: OutputIndex<T>) -> ReturnedCandidate<'a, Body, HoldsType<T>> {
        ReturnedCandidate(body, PhantomData)
    }
}

/// The kind of a body that returns no future.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct ReturnsValue;

/// The kind of a body that returns a future, which is awaited: a returned value is an emit (spec §3.6).
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct ReturnsAwaited;

/// First choice: a value of the type known already, or one that may be, which takes it.
#[doc(hidden)]
pub trait ReturnedViaSameType {
    fn __lithia_returned_kind(&self) -> ReturnsValue {
        ReturnsValue
    }
}

impl<Body: FnOnce() -> T, T> ReturnedViaSameType for &&ReturnedCandidate<'_, Body, HoldsType<T>> {}

/// Second choice: a future.
#[doc(hidden)]
pub trait ReturnedViaAwait {
    fn __lithia_returned_kind(&self) -> ReturnsAwaited {
        ReturnsAwaited
    }
}

impl<Body: FnOnce() -> F, F: IntoFuture, Held> ReturnedViaAwait for &ReturnedCandidate<'_, Body, Held> {}

/// Last choice: any other value.
#[doc(hidden)]
pub trait ReturnedViaValue {
    fn __lithia_returned_kind(&self) -> ReturnsValue {
        ReturnsValue
    }
}

impl<Body, Held> ReturnedViaValue for ReturnedCandidate<'_, Body, Held> {}

impl ChromaOfEmits for ReturnsValue {
    type Chroma = AllThere;
}

impl ChromaOfEmits for ReturnsAwaited {
    type Chroma = SomeAwaited;
}

impl ReturnsValue {
    /// What `_body` returns, beside the type of its node's own value, `_out`.
    pub fn __lithia_target<Body: FnOnce() -> R, R, K>(
        self,
        _body: &Body,
        _out: OutputIndex<K>,
    ) -> ReturnedValueTarget<R, K> {
        ReturnedValueTarget::of()
    }

    /// `body`, giving its run's last item as `end` says.
    pub fn __lithia_ending<Body, R, E, K>(
        self,
        body: Body,
        end: E,
        _out: OutputIndex<K>,
    ) -> impl Fn() -> Option<K> + use<Body, R, E, K>
    where
        Body: Fn() -> R,
        E: LastItem<R, K>,
    {
        move || end.last_item(body())
    }

    /// The same for one that runs once.
    pub fn __lithia_ending_once<Body, R, E, K>(
        self,
        body: Body,
        end: E,
        _out: OutputIndex<K>,
    ) -> impl FnOnce() -> Option<K> + use<Body, R, E, K>
    where
        Body: FnOnce() -> R,
        E: LastItem<R, K>,
    {
        move || end.last_item(body())
    }
}

/// Hands the future a body returned over as the node's own value, or as nothing where it gives none.
fn hand_returned<F, E, K>(returned: F, end: E) -> Option<K>
where
    K: NodeValue,
    F: IntoFuture<IntoFuture: Send + 'static>,
    E: LastItem<F::Output, K>,
{
    let returned: F::IntoFuture = returned.into_future();
    let value = async move { end.last_item(returned.await).map(|last: K| Arc::new(last) as AnyValue) };
    run_emits::hand(run_of_this_body(), None, Box::pin(value));
    None
}

impl ReturnsAwaited {
    /// What the future `_body` returns gives, beside the type of its node's own value, `_out`.
    pub fn __lithia_target<Body: FnOnce() -> F, F: IntoFuture, K>(
        self,
        _body: &Body,
        _out: OutputIndex<K>,
    ) -> ReturnedValueTarget<F::Output, K> {
        ReturnedValueTarget::of()
    }

    /// `body`, handing over the future it returns.
    pub fn __lithia_ending<Body, F, E, K>(
        self,
        body: Body,
        end: E,
        _out: OutputIndex<K>,
    ) -> impl Fn() -> Option<K> + use<Body, F, E, K>
    where
        K: NodeValue,
        Body: Fn() -> F,
        F: IntoFuture<IntoFuture: Send + 'static>,
        E: LastItem<F::Output, K>,
    {
        move || hand_returned(body(), end)
    }

    /// The same for one that runs once.
    pub fn __lithia_ending_once<Body, F, E, K>(
        self,
        body: Body,
        end: E,
        _out: OutputIndex<K>,
    ) -> impl FnOnce() -> Option<K> + use<Body, F, E, K>
    where
        K: NodeValue,
        Body: FnOnce() -> F,
        F: IntoFuture<IntoFuture: Send + 'static>,
        E: LastItem<F::Output, K>,
    {
        move || hand_returned(body(), end)
    }
}

impl AllThere {
    /// The first value of an output given no `init`, which the body emits on every path: none.
    pub fn __lithia_output_init<T>(self, _out: OutputIndex<T>) -> Option<T> {
        None
    }

    /// Whether an output the body emits on every path is there once the body has run.
    pub fn __lithia_all_there(self) -> bool {
        true
    }

    /// What the node's own value starts with, given no `init`: what `start` says.
    pub fn __lithia_start<K>(self, _out: OutputIndex<K>, start: impl FnOnce() -> OwnValueStart<K>) -> OwnValueStart<K> {
        start()
    }
}

impl SomeAwaited {
    /// The first value of an output given no `init`, which may be read before what it awaits arrives: its type's default.
    pub fn __lithia_output_init<T: OutputDefault>(self, _out: OutputIndex<T>) -> Option<T> {
        Some(T::__lithia_output_init())
    }

    /// Whether an output the body emits on every path is there once the body has run.
    pub fn __lithia_all_there(self) -> bool {
        false
    }

    /// What the node's own value starts with, given no `init`: its type's default (spec §4.4).
    pub fn __lithia_start<K>(self, _out: OutputIndex<K>, _start: impl FnOnce() -> OwnValueStart<K>) -> OwnValueStart<K>
    where
        NoInit: InitFor<K>,
    {
        OwnValueStart::Given(NoInit.__lithia_init())
    }
}

/// The derived node of a plain body that emits, a host-node where it has outputs: what it hands over is a load of its
/// run, each in a task of its own once the body has returned; `all_there` where it hands nothing over (spec §3.6, §8).
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
#[inline]
pub fn derived_body<K, Body, O, Key>(
    all_there: bool,
    site: &'static Site,
    deps: &[NodeHandle],
    captured: &Captured,
    init: K,
    body: Body,
    options: Options<K, Key>,
    default_comparator: PickDefaultComparator<K>,
    outputs: O,
) -> DerivedHandle<K>
where
    K: NodeValue,
    Key: KeyOption,
    Body: Fn() -> Option<K> + Send + Sync + 'static,
    O: FnOnce(bool) -> Vec<OutputDecl>,
{
    let code: BodyCode<K> = BodyCode::Sync { call: Arc::new(body), emits_node: true };
    let outputs: OutputCells = outputs_of(outputs(all_there));
    derived_emitting::<K, chroma::Sync, Key>(site, deps, captured, init, code, options, default_comparator, outputs)
}

/// What a source node's block left as it ran, in the call that makes the node.
struct BlockThatRan<K: NodeValue> {
    /// The node's own value, or what it starts with.
    own: K,
    outputs: OutputCells,
    options: Options<K>,
    /// Those of the loads it handed over that nothing was written over since.
    loads: Vec<UnstartedLoad>,
}

/// Runs a source node's block, whose emits compare and land in cells until the node exists (spec §3.6, §3.7 rule 4).
fn run_block<K: NodeValue>(
    site: &'static Site,
    start: OwnValueStart<K>,
    block: impl FnOnce() -> Option<K>,
    options: Options<K>,
    default_comparator: PickDefaultComparator<K>,
    outputs: impl FnOnce() -> Vec<OutputDecl>,
) -> BlockThatRan<K> {
    let options: Options<K> = options.or_implicit(default_comparator);
    let (start, always_emitted): (Option<K>, bool) = match start {
        OwnValueStart::EmittedOnEveryPath => (None, true),
        OwnValueStart::Given(value) => (Some(value), false),
    };
    let own: Arc<OutputCell<K>> = Arc::new(OutputCell::new(0, start, always_emitted, options.equals.clone()));
    let outputs: OutputCells = outputs_of(outputs());
    let emits: PolledEmits = {
        let sink: EmitCollector = EmitCollector::creation(site, outputs.clone(), Some(own.clone()));
        if let Some(last) = block() {
            run_emits::emit(run_of_this_body(), None, Arc::new(last));
        }
        sink.finish()
    };
    // A load is still awaited where the cell it is for awaits it.
    let awaited = |load: &UnstartedLoad| -> bool {
        let cell: &dyn AnyOutput = load.load.output.map_or(&*own, |index: u32| &*outputs[index as usize]);
        cell.visible_state().awaits(&load.load)
    };
    let loads: Vec<UnstartedLoad> = emits.loads.into_iter().filter(awaited).collect();
    let Some(own) = own.take_value() else {
        unreachable!("lithia: a source node's block emitted no value for it, and it was given none")
    };
    BlockThatRan { own, outputs, options, loads }
}

impl AllThere {
    /// Creates a source node of a block that emits and hands nothing over, running it now, a host-node where it
    /// `HAS_OUTPUTS`: all is there as this returns (spec §3.1, §3.6).
    #[inline]
    pub fn __lithia_source_block<const HAS_OUTPUTS: bool, K: NodeValue>(
        self,
        site: &'static Site,
        start: OwnValueStart<K>,
        block: impl FnOnce() -> Option<K>,
        options: Options<K>,
        default_comparator: PickDefaultComparator<K>,
        outputs: impl FnOnce() -> Vec<OutputDecl>,
    ) -> SourceHandle<K> {
        let BlockThatRan { own, outputs, options, .. }: BlockThatRan<K> =
            run_block(site, start, block, options, default_comparator, outputs);
        // Known as the code is compiled, so only one of the two is.
        if const { HAS_OUTPUTS } {
            source_host_node(site, own, outputs, options, default_comparator)
        } else {
            source(site, own, options, default_comparator)
        }
    }
}

impl SomeAwaited {
    /// Creates a source node of a block that emits, running it now, a host-node where it `HAS_OUTPUTS`. What the block
    /// hands over is a load of the node's run, and what it hands it to is `Pending` until it arrives; all else is there
    /// as this returns (spec §3.1, §3.6, §3.7 rule 4).
    #[inline]
    pub fn __lithia_source_block<const HAS_OUTPUTS: bool, K: NodeValue>(
        self,
        site: &'static Site,
        start: OwnValueStart<K>,
        block: impl FnOnce() -> Option<K>,
        options: Options<K>,
        default_comparator: PickDefaultComparator<K>,
        outputs: impl FnOnce() -> Vec<OutputDecl>,
    ) -> SourceHandle<K> {
        let ran: BlockThatRan<K> = run_block(site, start, block, options, default_comparator, outputs);
        source_of_block_that_awaits::<HAS_OUTPUTS, K>(site, ran, default_comparator)
    }
}

/// The source node of a block that ran and may have handed values over, which its run awaits.
fn source_of_block_that_awaits<const HAS_OUTPUTS: bool, K: NodeValue>(
    site: &'static Site,
    BlockThatRan { own, outputs, options, loads }: BlockThatRan<K>,
    default_comparator: PickDefaultComparator<K>,
) -> SourceHandle<K> {
    crate::engine::graph::outputs::settle_at_creation(&outputs);
    let code: CurrentBlock<K> = CurrentBlock::brought(BlockCode::Ran(loads), None);
    let captured: Captured = Captured::default();
    if const { HAS_OUTPUTS } {
        source_node::<K, chroma::Async, NamedOutputs, AsyncBlock<K>, _>(
            site,
            &captured,
            own,
            code,
            options,
            default_comparator,
            outputs,
        )
    } else {
        source_node::<K, chroma::Async, NoOutputs, AsyncBlock<K>, _>(
            site,
            &captured,
            own,
            code,
            options,
            default_comparator,
            outputs,
        )
    }
}
