// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Emits of values that can be awaited, and the bodies they stand in: each value's type says whether its emit waits, and
//! a body none of whose emits waits runs at once (spec §3.1, §3.6). A body's code is one async block either way, polled
//! once where nothing in it waits.

use std::future::{Future, IntoFuture};
use std::marker::PhantomData;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use crate::api::handle::{DerivedHandle, NodeHandle, SourceHandle};
use crate::api::options::{KeyOption, Options};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::node::{BodyCode, BoxFut, NodeRef};
use crate::engine::graph::outputs::{OutputCell, OutputCells};
use crate::engine::graph::parts::{BodyAndValue, NamedOutputs, NoOutputs, chroma};
use crate::engine::graph::visible_state::phase;
use crate::engine::run::emit::{self as run_emits, EmitCollector, RunOfBody, run_of_this_body};
use crate::expand::capture::Captured;
use crate::expand::create::{source, source_node};
use crate::expand::emitting::{
    LastItem, OwnValueStart, ReturnedValueTarget, derived_emitting, giving_last_item, source_host_emitting,
};
use crate::expand::hosts::source_host_node;
use crate::expand::made::{InitFor, NoInit};
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::{Emitted, OutputDecl, OutputIndex, emit_all, emitted, outputs_of};
use crate::expand::traits::OutputDefault;
use crate::{NodeValue, Site};

/// The chroma of an emit, or of a body: whether anything in it waits.
#[doc(hidden)]
pub trait BodyChroma: Copy + 'static {
    /// Whether it waits.
    const WAITS: bool;
    /// This chroma beside another's: waiting where either waits.
    type Beside<Other: BodyChroma>: BodyChroma;
    /// The one value of the type.
    const CHROMA: Self;
}

/// Nothing waits: the body ends in the call that starts it, so it may borrow and need not be `Send`.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct RunsAtOnce;

/// Something waits: the body goes on in a task of its node's, so it is `Send + 'static`.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct WaitsInATask;

impl BodyChroma for RunsAtOnce {
    const WAITS: bool = false;
    type Beside<Other: BodyChroma> = Other;
    const CHROMA: RunsAtOnce = RunsAtOnce;
}

impl BodyChroma for WaitsInATask {
    const WAITS: bool = true;
    type Beside<Other: BodyChroma> = WaitsInATask;
    const CHROMA: WaitsInATask = WaitsInATask;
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

impl EmitsValue {
    /// `value` for `out`, there at once.
    pub fn __lithia_value<T: NodeValue>(self, out: OutputIndex<T>, value: T) -> ValueAtOnce {
        ValueAtOnce(Some(emitted(out, value)))
    }
}

impl EmitsCallResult {
    /// What `call` gives, for `out`, there at once.
    pub fn __lithia_value<T: NodeValue, F: FnOnce() -> T>(self, out: OutputIndex<T>, call: F) -> ValueAtOnce {
        ValueAtOnce(Some(emitted(out, call())))
    }
}

impl EmitsAwaited {
    /// What `future` gives, for `out`, there once it has.
    pub fn __lithia_value<F: IntoFuture>(
        self,
        out: OutputIndex<F::Output>,
        future: F,
    ) -> ValueOnceAwaited<F::IntoFuture>
    where
        F::Output: NodeValue,
    {
        ValueOnceAwaited { future: future.into_future(), out, value: None }
    }
}

impl EmitsAwaitedCall {
    /// What the future `call` returns gives, for `out`, there once it has.
    pub fn __lithia_value<C, F>(self, out: OutputIndex<F::Output>, call: C) -> ValueOnceAwaited<F::IntoFuture>
    where
        C: FnOnce() -> F,
        F: IntoFuture,
        F::Output: NodeValue,
    {
        ValueOnceAwaited { future: call().into_future(), out, value: None }
    }
}

/// The values one emit names, or one of them, there at once or once awaited.
#[doc(hidden)]
pub trait EmittedValues {
    /// Whether any of them is awaited.
    type Chroma: BodyChroma;
    /// Polls those still awaited, all of them together (spec §3.6).
    fn poll_values(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()>;
    /// Moves them out, in the order written, once all are there.
    fn take_values(self: Pin<&mut Self>, into: &mut Vec<Emitted>);
}

/// A value there at once.
#[doc(hidden)]
pub struct ValueAtOnce(Option<Emitted>);

impl EmittedValues for ValueAtOnce {
    type Chroma = RunsAtOnce;

    fn poll_values(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        Poll::Ready(())
    }

    fn take_values(self: Pin<&mut Self>, into: &mut Vec<Emitted>) {
        into.extend(self.get_mut().0.take());
    }
}

pin_project_lite::pin_project! {
    /// A value there once its future has given it.
    #[doc(hidden)]
    pub struct ValueOnceAwaited<F: Future> {
        #[pin]
        future: F,
        out: OutputIndex<F::Output>,
        value: Option<Emitted>,
    }
}

impl<F: Future> EmittedValues for ValueOnceAwaited<F>
where
    F::Output: NodeValue,
{
    type Chroma = WaitsInATask;

    fn poll_values(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let awaited = self.project();
        if awaited.value.is_some() {
            return Poll::Ready(());
        }
        awaited.future.poll(cx).map(|value: F::Output| *awaited.value = Some(emitted(*awaited.out, value)))
    }

    fn take_values(self: Pin<&mut Self>, into: &mut Vec<Emitted>) {
        into.extend(self.project().value.take());
    }
}

/// No further value.
#[doc(hidden)]
pub struct NoMoreValues;

impl EmittedValues for NoMoreValues {
    type Chroma = RunsAtOnce;

    fn poll_values(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        Poll::Ready(())
    }

    fn take_values(self: Pin<&mut Self>, _: &mut Vec<Emitted>) {}
}

pin_project_lite::pin_project! {
    /// A value and those named after it.
    #[doc(hidden)]
    pub struct ValueAndMore<V, More> {
        #[pin]
        value: V,
        #[pin]
        more: More,
    }
}

impl<V, More> ValueAndMore<V, More> {
    /// `value`, before `more`.
    pub fn new(value: V, more: More) -> ValueAndMore<V, More> {
        ValueAndMore { value, more }
    }
}

impl<V: EmittedValues, More: EmittedValues> EmittedValues for ValueAndMore<V, More> {
    type Chroma = <V::Chroma as BodyChroma>::Beside<More::Chroma>;

    fn poll_values(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let both = self.project();
        let (value, more): (Poll<()>, Poll<()>) = (both.value.poll_values(cx), both.more.poll_values(cx));
        if value.is_ready() && more.is_ready() { Poll::Ready(()) } else { Poll::Pending }
    }

    fn take_values(self: Pin<&mut Self>, into: &mut Vec<Emitted>) {
        let both = self.project();
        both.value.take_values(into);
        both.more.take_values(into);
    }
}

pin_project_lite::pin_project! {
    /// One emit: made already where it waits for nothing, else made once the values it awaits are there.
    #[doc(hidden)]
    #[must_use = "an emit that waits is awaited where it is written"]
    pub struct Emitting<Values> {
        written_in: RunOfBody,
        #[pin]
        values: Option<Values>,
    }
}

/// Emits `values` for the run `written_in`: now, or, where any of them is awaited, once the future returned has them all
/// (spec §3.6). `emit_values(run, values).await`
#[doc(hidden)]
#[track_caller]
pub fn emit_values<Values: EmittedValues>(written_in: RunOfBody, values: Values) -> Emitting<Values> {
    if Values::Chroma::WAITS {
        return Emitting { written_in, values: Some(values) };
    }
    let mut now: Vec<Emitted> = Vec::new();
    pin!(values).take_values(&mut now);
    emit_all(written_in, now);
    Emitting { written_in, values: None }
}

impl<Values: EmittedValues> Future for Emitting<Values> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut emitting = self.project();
        let Some(mut values) = emitting.values.as_mut().as_pin_mut() else { return Poll::Ready(()) };
        // A source node's block runs in the call that makes the node until it first waits, and waits in the node's task.
        if run_emits::in_a_creation_run() || values.as_mut().poll_values(cx).is_pending() {
            return Poll::Pending;
        }
        let mut now: Vec<Emitted> = Vec::new();
        values.take_values(&mut now);
        emitting.values.set(None);
        emit_all(*emitting.written_in, now);
        Poll::Ready(())
    }
}

/// An emit in a closure the body holds, which cannot await.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "this `emit` names a value that is awaited, inside a closure, which cannot await",
    label = "emitted in a closure",
    note = "await the value in the body and emit it there, or put it in parentheses to emit the future itself"
)]
pub trait EmitsAtOnceInAClosure {}

#[diagnostic::do_not_recommend]
impl EmitsAtOnceInAClosure for RunsAtOnce {}

/// Emits `values` for the run `written_in`, in a closure of its body.
#[doc(hidden)]
#[track_caller]
pub fn emit_in_a_closure<Values: EmittedValues<Chroma: EmitsAtOnceInAClosure>>(written_in: RunOfBody, values: Values) {
    let _made: Emitting<Values> = emit_values(written_in, values);
}

/// Whether one emit of a body waits, which its values say as the body is read; lent for good, so a block that names it
/// borrows nothing of the function around it. `let waits = EmitWaits::open();`
#[doc(hidden)]
pub struct EmitWaits<Chroma>(PhantomData<fn() -> Chroma>);

impl<Chroma: 'static> EmitWaits<Chroma> {
    /// Not said yet.
    pub fn open() -> &'static EmitWaits<Chroma> {
        const { &EmitWaits(PhantomData) }
    }

    /// Said by the emit's `_values`.
    pub fn __lithia_said_by<Values: EmittedValues<Chroma = Chroma>>(&self, _values: &Values) {}
}

/// The chroma of a body with these emits: `(waits, (waits, returned))`.
#[doc(hidden)]
pub trait ChromaOfEmits {
    type Chroma: BodyChroma;
}

impl<First: BodyChroma, More: ChromaOfEmits> ChromaOfEmits for (&'static EmitWaits<First>, More) {
    type Chroma = First::Beside<More::Chroma>;
}

/// The chroma `_emits` give the body.
#[doc(hidden)]
pub fn chroma_of<Emits: ChromaOfEmits>(_emits: Emits) -> Emits::Chroma {
    Emits::Chroma::CHROMA
}

/// A body made by a closure as its future, for the probes below, beside the type its node holds where that is known.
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

impl<Body, F, T> ReturnedViaSameType for &&ReturnedCandidate<'_, Body, HoldsType<T>>
where
    Body: FnOnce() -> F,
    F: Future<Output = T>,
{
}

/// Second choice: a future.
#[doc(hidden)]
pub trait ReturnedViaAwait {
    fn __lithia_returned_kind(&self) -> ReturnsAwaited {
        ReturnsAwaited
    }
}

impl<Body, F, Held> ReturnedViaAwait for &ReturnedCandidate<'_, Body, Held>
where
    Body: FnOnce() -> F,
    F: Future<Output: IntoFuture>,
{
}

/// Last choice: any other value.
#[doc(hidden)]
pub trait ReturnedViaValue {
    fn __lithia_returned_kind(&self) -> ReturnsValue {
        ReturnsValue
    }
}

impl<Body, Held> ReturnedViaValue for ReturnedCandidate<'_, Body, Held> {}

impl ChromaOfEmits for ReturnsValue {
    type Chroma = RunsAtOnce;
}

impl ChromaOfEmits for ReturnsAwaited {
    type Chroma = WaitsInATask;
}

impl ReturnsValue {
    /// The body as it is.
    pub fn __lithia_body<Body>(self, body: Body) -> Body {
        body
    }

    /// The same for one that runs once.
    pub fn __lithia_block<Body>(self, body: Body) -> Body {
        body
    }
}

impl ReturnsAwaited {
    /// The body, going on to await the future it returns.
    pub fn __lithia_body<Body, F>(
        self,
        body: Body,
    ) -> impl Fn() -> AwaitsWhatItReturns<F> + use<Body, F>
    where
        Body: Fn() -> F,
        F: Future<Output: IntoFuture>,
    {
        move || AwaitsWhatItReturns::Body { body: body() }
    }

    /// The same for one that runs once.
    pub fn __lithia_block<Body, F>(self, body: Body) -> impl FnOnce() -> AwaitsWhatItReturns<F> + use<Body, F>
    where
        Body: FnOnce() -> F,
        F: Future<Output: IntoFuture>,
    {
        move || AwaitsWhatItReturns::Body { body: body() }
    }
}

pin_project_lite::pin_project! {
    /// A body's future, then the future it returned.
    #[doc(hidden)]
    #[project = AwaitsWhatItReturnsProjected]
    pub enum AwaitsWhatItReturns<F: Future>
    where
        F::Output: IntoFuture,
    {
        Body { #[pin] body: F },
        Returned { #[pin] returned: <F::Output as IntoFuture>::IntoFuture },
    }
}

impl<F: Future<Output: IntoFuture>> Future for AwaitsWhatItReturns<F> {
    type Output = <F::Output as IntoFuture>::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        loop {
            let returned: F::Output = match self.as_mut().project() {
                AwaitsWhatItReturnsProjected::Body { body } => std::task::ready!(body.poll(cx)),
                AwaitsWhatItReturnsProjected::Returned { .. } if run_emits::in_a_creation_run() => {
                    return Poll::Pending;
                }
                AwaitsWhatItReturnsProjected::Returned { returned } => return returned.poll(cx),
            };
            self.set(AwaitsWhatItReturns::Returned { returned: returned.into_future() });
        }
    }
}

/// What the future `_body` makes gives, beside the type of its node's own value, `out`.
#[doc(hidden)]
pub fn body_returned<Body, F, K>(_body: &Body, _out: OutputIndex<K>) -> ReturnedValueTarget<F::Output, K>
where
    Body: FnOnce() -> F,
    F: Future,
{
    ReturnedValueTarget::of()
}

/// What `body` ends with, polled once, as nothing in it waits.
#[inline]
#[track_caller]
fn at_once<F: Future>(body: F) -> F::Output {
    match pin!(body).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!(
            "lithia: this body awaits in a macro lithia cannot read, so it was taken for one that never waits; write it \
             `async`"
        ),
    }
}

impl RunsAtOnce {
    /// Whether the body ends in the call that starts it.
    pub fn __lithia_at_once(self) -> bool {
        true
    }

    /// The first value of an output given no `init`, which the body emits on every path: none.
    pub fn __lithia_output_init<T>(self, _out: OutputIndex<T>) -> Option<T> {
        None
    }

    /// What the node's own value starts with, given no `init`: what `start` says.
    pub fn __lithia_start<K>(
        self,
        _out: OutputIndex<K>,
        start: impl FnOnce() -> OwnValueStart<K>,
    ) -> OwnValueStart<K> {
        start()
    }

    /// The source node of a block that ran, whole, in this call, a host-node where it has outputs.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn __lithia_source_block<K, Block, F, E, O>(
        self,
        site: &'static Site,
        start: OwnValueStart<K>,
        out: OutputIndex<K>,
        (block, end): (Block, E),
        options: Options<K>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> SourceHandle<K>
    where
        K: NodeValue,
        Block: FnOnce() -> F,
        F: Future,
        E: LastItem<F::Output, K>,
        O: FnOnce() -> Vec<OutputDecl>,
    {
        source_host_emitting(site, start, out, (|| at_once(block()), end), options, default_comparator, outputs)
    }

    /// The derived node of a synchronous body, a host-node where it has outputs.
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn __lithia_derived_body<K, Body, F, E, O, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        _out: OutputIndex<K>,
        (body, end): (Body, E),
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        Body: Fn() -> F + Send + Sync + 'static,
        F: Future,
        E: LastItem<F::Output, K>,
        O: FnOnce(bool) -> Vec<OutputDecl>,
    {
        let call = move || -> Option<K> { end.last_item(at_once(body())) };
        let code: BodyCode<K> = BodyCode::Sync { call: Arc::new(call), emits_node: true };
        let outputs: OutputCells = outputs_of(outputs(true));
        derived_emitting::<K, chroma::Sync, Key>(site, deps, captured, init, code, options, default_comparator, outputs)
    }
}

impl WaitsInATask {
    /// Whether the body ends in the call that starts it.
    pub fn __lithia_at_once(self) -> bool {
        false
    }

    /// The first value of an output given no `init`, which may be read before the body emits it: its type's default.
    pub fn __lithia_output_init<T: OutputDefault>(self, _out: OutputIndex<T>) -> Option<T> {
        Some(T::__lithia_output_init())
    }

    /// What the node's own value starts with, given no `init`: its type's default (spec §4.4).
    pub fn __lithia_start<K>(
        self,
        _out: OutputIndex<K>,
        _start: impl FnOnce() -> OwnValueStart<K>,
    ) -> OwnValueStart<K>
    where
        NoInit: InitFor<K>,
    {
        OwnValueStart::Given(NoInit.__lithia_init())
    }

    /// The source node of a block that ran in this call until it first waited, and goes on in the node's task; `Pending`
    /// unless it emitted the node's value before (spec §3.1, §8).
    #[allow(clippy::too_many_arguments)]
    pub fn __lithia_source_block<K, Block, OwnsWhatItUses, E, O>(
        self,
        site: &'static Site,
        start: OwnValueStart<K>,
        _out: OutputIndex<K>,
        (block, end): (Block, E),
        options: Options<K>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> SourceHandle<K>
    where
        K: NodeValue,
        Block: FnOnce() -> OwnsWhatItUses,
        // The rest runs in a task that may outlive the function around `node!`: written `async { … }`, it owns clones.
        OwnsWhatItUses: Future + Send + 'static,
        E: LastItem<OwnsWhatItUses::Output, K>,
        O: FnOnce() -> Vec<OutputDecl>,
    {
        let options: Options<K> = options.or_implicit(default_comparator);
        let (start, always_emitted): (Option<K>, bool) = match start {
            OwnValueStart::EmittedOnEveryPath => (None, true),
            OwnValueStart::Given(value) => (Some(value), false),
        };
        let own: Arc<OutputCell<K>> = Arc::new(OutputCell::new(0, start, always_emitted, options.equals.clone()));
        let outputs: OutputCells = outputs_of(outputs());
        let sink: EmitCollector = EmitCollector::creation(site, outputs.clone(), Some(own.clone()));
        let run: RunOfBody = run_of_this_body();
        let mut block: BoxFut<Option<K>> = Box::pin(giving_last_item(block(), end));
        let polled: Poll<Option<K>> = block.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        let ended: bool = polled.is_ready();
        if let Poll::Ready(Some(last)) = polled {
            run_emits::emit(run, Some(Arc::new(last)), Vec::new());
        }
        let emitted: bool = sink.emitted();
        drop(sink);
        let Some(own) = own.take_value() else {
            unreachable!("lithia: a source node's block waits, and its node was given no value to start with")
        };
        if ended {
            return if outputs.is_empty() {
                source(site, own, options, default_comparator)
            } else {
                source_host_node(site, own, outputs, options, default_comparator)
            };
        }
        let rest: BoxFut<Option<K>> = Box::pin(RestOfBlock { block, run, emitted });
        let code: BodyCode<K> = BodyCode::Once { block: rest, emits_node: true };
        let captured: Captured = Captured::default();
        let node: SourceHandle<K> = if outputs.is_empty() {
            source_node::<K, chroma::Async, NoOutputs, BodyAndValue<K>, _>(
                site,
                &captured,
                own,
                Some(code),
                options,
                default_comparator,
                outputs,
            )
        } else {
            source_node::<K, chroma::Async, NamedOutputs, BodyAndValue<K>, _>(
                site,
                &captured,
                own,
                Some(code),
                options,
                default_comparator,
                outputs,
            )
        };
        if emitted {
            // No reader sees the node before this call returns it, so the state is set without a run's steps.
            let node: NodeRef = node.place().erased();
            node.visible_state().succeed(phase::PENDING);
            let _: Stamp = node.stabilize();
        }
        node
    }

    /// The derived node of a body that waits: each run a task of its own (spec §8).
    #[allow(clippy::too_many_arguments)]
    #[inline]
    pub fn __lithia_derived_body<K, Body, F, E, O, Key>(
        self,
        site: &'static Site,
        deps: &[NodeHandle],
        captured: &Captured,
        init: K,
        _out: OutputIndex<K>,
        (body, end): (Body, E),
        options: Options<K, Key>,
        default_comparator: PickDefaultComparator<K>,
        outputs: O,
    ) -> DerivedHandle<K>
    where
        K: NodeValue,
        Key: KeyOption,
        Body: Fn() -> F + Send + Sync + 'static,
        F: Future + Send + 'static,
        E: LastItem<F::Output, K>,
        O: FnOnce(bool) -> Vec<OutputDecl>,
    {
        let future = move || -> BoxFut<Option<K>> { Box::pin(giving_last_item(body(), end)) };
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

/// A source node's block from its first wait on, polled in the node's task; its emits name the run it started in.
struct RestOfBlock<K> {
    block: BoxFut<Option<K>>,
    run: RunOfBody,
    /// Whether it emitted before it waited, and the node's run has not shown it yet.
    emitted: bool,
}

impl<K> Future for RestOfBlock<K> {
    type Output = Option<K>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<K>> {
        run_emits::polled_as(self.run);
        if std::mem::take(&mut self.emitted) {
            // What it emitted in the call that made the node is an item of this run, so the node stays `Ready`.
            run_emits::emit(self.run, None, Vec::new());
        }
        self.block.as_mut().poll(cx)
    }
}
