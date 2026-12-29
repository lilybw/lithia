// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Emits of values that can be awaited (spec §3.1, §3.6): such a value is handed to the output it is for, or to the
//! node's own, and the body goes on. Each value's type says which, and so whether the node awaits anything once its body
//! has run: the body itself is a plain closure either way.

use std::future::{Future, IntoFuture, Ready, ready};
use std::marker::PhantomData;
use std::sync::Arc;

use crate::NodeValue;
use crate::engine::graph::keyed::CapturedComparisonInputs;
use crate::engine::graph::load::once_there;
use crate::engine::graph::outputs::AnyValue;
use crate::engine::run::emit::{self as run_emits, RunOfBody, run_of_this_body};
use crate::expand::emitting::{EndsWithAnotherType, EndsWithNothing, LastItem, ReturnedValueTarget};
use crate::expand::outputs::{Emitted, OutputIndex, emitted};
use crate::expand::traits::{InitDefault, OutputDefault};

/// A value awaited where it is emitted, returned or given as it is: whatever `.await` takes. This alone says which are
/// (spec §3.1, §3.6).
#[doc(hidden)]
pub trait ValueToAwait: IntoFuture {}

impl<F: IntoFuture> ValueToAwait for F {}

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

/// A value an emit names, for the probes below: how it is written, and what it is emitted to, an [`OutputIndex`] where
/// its type is known. `(&&&&&EmittedCandidate(&v, WrittenAsName, TypeStillOpen)).__lithia_kind()`
#[doc(hidden)]
pub struct EmittedCandidate<'a, V, Written, Held>(pub &'a V, pub Written, pub Held);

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

impl<T, Written> EmittedViaSameType for &&&&EmittedCandidate<'_, T, Written, OutputIndex<T>> {}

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
    O: ValueToAwait,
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

impl<F: ValueToAwait, Written, Held> EmittedViaAwait for &EmittedCandidate<'_, F, Written, Held> {}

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
    /// Emits it for the run `written_in`: writes it, or hands it over, `made_of` what a keyed node compares it by.
    fn emit(self, written_in: RunOfBody, made_of: Option<CapturedComparisonInputs>);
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
    fn emit(self, written_in: RunOfBody, _: Option<CapturedComparisonInputs>) {
        let ValueThere(Emitted(output, value)): ValueThere = self;
        run_emits::emit(written_in, output, value);
    }
}

impl<F: Future<Output: NodeValue> + Send + 'static> EmittedValue for ValueAwaited<F> {
    type Chroma = SomeAwaited;

    #[track_caller]
    fn emit(self, written_in: RunOfBody, made_of: Option<CapturedComparisonInputs>) {
        let ValueAwaited(future, out): ValueAwaited<F> = self;
        run_emits::hand(written_in, out.index(), once_there(future), made_of);
    }
}

impl EmitsValue {
    /// `value` for `out`.
    pub fn __lithia_value<T: NodeValue>(self, out: OutputIndex<T>, value: T) -> ValueThere {
        ValueThere(emitted(out, value))
    }

    /// `value` as a synchronous body returns it, of the type `T` written for it.
    pub fn __lithia_handed_over<T>(self, _: OutputIndex<T>, value: T) -> T {
        value
    }

    /// `value` as an async body returns it: there at once.
    pub fn __lithia_awaited<T>(self, _: OutputIndex<T>, value: T) -> Ready<T> {
        ready(value)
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

    /// `future` as a synchronous body returns it, for its run to await.
    pub fn __lithia_handed_over<F: IntoFuture>(self, _: OutputIndex<F::Output>, future: F) -> F::IntoFuture {
        future.into_future()
    }

    /// `future` as an async body returns it, which awaits it.
    pub fn __lithia_awaited<F: IntoFuture>(self, _: OutputIndex<F::Output>, future: F) -> F::IntoFuture {
        future.into_future()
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
    value.emit(written_in, None);
}

/// `emit_value`, in a block that runs each time its keyed node's maker does: a load goes on where the expression that
/// gives it is `made_of` what it was before (spec §4.7).
#[doc(hidden)]
#[track_caller]
#[inline]
pub fn emit_value_made_of<V: EmittedValue>(written_in: RunOfBody, value: V, made_of: CapturedComparisonInputs) {
    value.emit(written_in, Some(made_of));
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

/// What the emits of an async block name, which the block takes by value though it is no `move` block: not `Copy`, so
/// that taking it captures it.
/// `let needed = NeededByEmits((run, out)); async { let (run, out) = needed.__lithia_take(); … }`
#[doc(hidden)]
pub struct NeededByEmits<Names>(pub Names);

impl<Names> NeededByEmits<Names> {
    pub fn __lithia_take(self) -> Names {
        self.0
    }
}

/// The chroma of a body with these emits, paired by halves, so any number of them nests a few types deep:
/// `((awaits, awaits), (awaits, returned))`.
#[doc(hidden)]
pub trait ChromaOfEmits {
    type Chroma: EmitChroma;
}

impl<Chroma: EmitChroma> ChromaOfEmits for EmitAwaits<Chroma> {
    type Chroma = Chroma;
}

impl<First: ChromaOfEmits, Second: ChromaOfEmits> ChromaOfEmits for (First, Second) {
    type Chroma = <First::Chroma as EmitChroma>::Beside<Second::Chroma>;
}

/// Ends the emits whose chroma is asked where no returned value does: `(awaits, NothingMore)`.
#[doc(hidden)]
pub struct NothingMore;

impl ChromaOfEmits for NothingMore {
    type Chroma = AllThere;
}

/// The chroma `_emits` give the body.
#[doc(hidden)]
pub fn chroma_of<Emits: ChromaOfEmits>(_emits: Emits) -> Emits::Chroma {
    Emits::Chroma::CHROMA
}

/// A body, for the probes below, beside its node's own [`OutputIndex`] where its type is known.
/// `(&&&ReturnedCandidate(&body, TypeStillOpen)).__lithia_returned_kind()`
#[doc(hidden)]
pub struct ReturnedCandidate<'a, Body, Held>(pub &'a Body, pub Held);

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

impl<Body: FnOnce() -> T, T> ReturnedViaSameType for &&ReturnedCandidate<'_, Body, OutputIndex<T>> {}

/// Second choice: a future.
#[doc(hidden)]
pub trait ReturnedViaAwait {
    fn __lithia_returned_kind(&self) -> ReturnsAwaited {
        ReturnsAwaited
    }
}

impl<Body: FnOnce() -> F, F: ValueToAwait, Held> ReturnedViaAwait for &ReturnedCandidate<'_, Body, Held> {}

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

    /// `body`, which runs once, giving its run's last item as `end` says.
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
pub(super) fn hand_returned<F, E, K>(returned: F, end: E) -> Option<K>
where
    K: NodeValue,
    F: IntoFuture<IntoFuture: Send + 'static>,
    E: LastItem<F::Output, K>,
{
    let returned: F::IntoFuture = returned.into_future();
    let value = async move { end.last_item(returned.await).map(|last: K| Arc::new(last) as AnyValue) };
    run_emits::hand(run_of_this_body(), None, Box::pin(value), run_emits::take_returned_made_of());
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

    /// `body`, which runs once, handing over the future it returns.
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

    /// What the node's own value starts with, given no `init`: what `start` says.
    pub fn __lithia_start<K>(self, _out: OutputIndex<K>, start: impl FnOnce() -> Option<K>) -> Option<K> {
        start()
    }
}

impl SomeAwaited {
    /// The first value of an output given no `init`, which may be read before what it awaits arrives: its type's default.
    pub fn __lithia_output_init<T: OutputDefault>(self, _out: OutputIndex<T>) -> Option<T> {
        Some(T::__lithia_output_init())
    }

    /// What the node's own value starts with, given no `init`: its type's default (spec §4.4).
    pub fn __lithia_start<K: InitDefault>(self, _: OutputIndex<K>, _start: impl FnOnce() -> Option<K>) -> Option<K> {
        Some(K::__lithia_init())
    }
}

/// Whether a source node or an output takes `init`, its value of this chroma as the block runs and ending as `End` says:
/// not where it is surely there at once, as `init` could never be shown (spec §3.2, §3.7 rule 5).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`init` applies to nodes and outputs that may be pending; this one has its value when it is created",
    label = "the block emits this value at once on every path",
    note = "a value is pending where the block awaits it, as in `emit {{ node: load() }}`, or may leave it unemitted"
)]
pub trait TakesInitBefore<End> {}

impl<End> TakesInitBefore<End> for SomeAwaited {}

impl TakesInitBefore<EndsWithNothing> for AllThere {}

// Refused already, for what it returns.
impl TakesInitBefore<EndsWithAnotherType> for AllThere {}

/// What a source node or output whose block emits it starts with, given `init`, until its first value.
#[doc(hidden)]
pub fn given_init<K, Chroma: TakesInitBefore<End>, End>(_emitted: Chroma, _end: End, init: K) -> K {
    init
}
