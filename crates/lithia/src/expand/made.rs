// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a source node's value becomes: itself, the result of the function it names, or the output of
//! its future (spec §3.1). The value's type decides, through the layered probes below.

use std::future::IntoFuture;
use std::marker::PhantomData;

use crate::api::handle::{Readable, SourceHandle};
use crate::api::options::Options;
use crate::expand::awaited::ValueToAwait;
use crate::expand::capture::Captured;
use crate::expand::create::source;
use crate::expand::fields::{FieldValue, field_value};
use crate::expand::options::PickDefaultComparator;
use crate::expand::source_block::{AwaitedValue, SourceBlock};
use crate::expand::traits::InitDefault;
use crate::{NodeValue, Site};

/// What a source node starts with, and what feeds it: nothing, or the future it awaits.
#[doc(hidden)]
pub struct SourceStart<K, Block> {
    start: K,
    block: Block,
}

/// A value written as a bare name, which may name a function to call. `(&&&&&BareNameCandidate(&f)).__lithia_kind()`
#[doc(hidden)]
pub struct BareNameCandidate<'a, T>(pub &'a T);

/// Any other value, which may be a future to await. `(&&&&&LiteralCandidate(&v)).__lithia_kind()`
#[doc(hidden)]
pub struct LiteralCandidate<'a, T>(pub &'a T);

/// The kind of a node's handle or sub-graph: that node itself (spec §3.1).
#[doc(hidden)]
pub struct RetrieveAsNode;

/// The kind of a function without parameters that returns a future: call it, then await.
#[doc(hidden)]
pub struct RetrieveByCallAwait;

/// The kind of a function without parameters: call it.
#[doc(hidden)]
pub struct RetrieveByCall;

/// The kind of a future: await it.
#[doc(hidden)]
pub struct RetrieveByAwait;

/// The kind of any other value: keep it.
#[doc(hidden)]
pub struct Value;

/// First choice: a node, given as the value, is that node (spec §3.1).
#[doc(hidden)]
pub trait SourceValueRetrieverViaNode {
    fn __lithia_kind(&self) -> RetrieveAsNode {
        RetrieveAsNode
    }
}

impl<N: Readable + Clone> SourceValueRetrieverViaNode for &&&&BareNameCandidate<'_, N> {}
impl<N: Readable + Clone> SourceValueRetrieverViaNode for &&&&LiteralCandidate<'_, N> {}

/// Second choice, for a name: a function without parameters returning a future.
#[doc(hidden)]
pub trait SourceValueRetrieverViaCallAwait {
    fn __lithia_kind(&self) -> RetrieveByCallAwait {
        RetrieveByCallAwait
    }
}

impl<F, O> SourceValueRetrieverViaCallAwait for &&&BareNameCandidate<'_, F>
where
    F: FnOnce() -> O,
    O: ValueToAwait,
{
}

/// Third choice, for a name: a function without parameters.
#[doc(hidden)]
pub trait SourceValueRetrieverViaCall {
    fn __lithia_kind(&self) -> RetrieveByCall {
        RetrieveByCall
    }
}

impl<F, R> SourceValueRetrieverViaCall for &&BareNameCandidate<'_, F> where F: FnOnce() -> R {}

/// Fourth choice: a future, named or not.
#[doc(hidden)]
pub trait SourceValueRetrieverViaAwait {
    fn __lithia_kind(&self) -> RetrieveByAwait {
        RetrieveByAwait
    }
}

impl<T: ValueToAwait> SourceValueRetrieverViaAwait for &BareNameCandidate<'_, T> {}
impl<T: ValueToAwait> SourceValueRetrieverViaAwait for &LiteralCandidate<'_, T> {}

/// Last choice: the value itself.
#[doc(hidden)]
pub trait SourceValueRetrieverViaLiteral {
    fn __lithia_kind(&self) -> Value {
        Value
    }
}

impl<T> SourceValueRetrieverViaLiteral for BareNameCandidate<'_, T> {}
impl<T> SourceValueRetrieverViaLiteral for LiteralCandidate<'_, T> {}

/// A typed field's value beside the type `T` its field writes, before the probes above read the value's type
/// (spec §3.7). `(&&FieldInferenceTarget(&v, PhantomData::<String>)).__lithia_holds()`
#[doc(hidden)]
pub struct FieldInferenceTarget<'a, V, T>(pub &'a V, pub PhantomData<T>);

/// First choice: a value whose type may be `T` takes it, so `"a".into()` and `Default::default()` infer it.
#[doc(hidden)]
pub trait FieldInferenceSame {
    fn __lithia_holds(&self) {}
}

impl<T> FieldInferenceSame for &FieldInferenceTarget<'_, T, T> {}

/// Otherwise the value's type is its own: a function, a future or a node, for the probes above.
#[doc(hidden)]
pub trait FieldInferenceOther {
    fn __lithia_holds(&self) {}
}

impl<V, T> FieldInferenceOther for FieldInferenceTarget<'_, V, T> {}

/// `init` was left out.
#[doc(hidden)]
pub struct NoInit;

/// `init: …`, evaluated only for a node that starts pending.
#[doc(hidden)]
pub struct GivenInit<F>(pub F);

/// Refuses `init` where the node starts with its value.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`init` applies to nodes and outputs that may be pending; this one has its value when it is created",
    label = "this value is ready when the node is created",
    note = "an async function or a future given to `node!` makes an async source node, which takes `init`"
)]
pub trait HasNoInitGiven {}

impl HasNoInitGiven for NoInit {}

/// The value an awaited source node starts with: `init`, or `K::default()` (spec §4.4).
#[doc(hidden)]
pub trait InitFor<K> {
    fn __lithia_init(self) -> K;
}

impl<K: InitDefault> InitFor<K> for NoInit {
    fn __lithia_init(self) -> K {
        K::__lithia_init()
    }
}

impl<K, F: FnOnce() -> K> InitFor<K> for GivenInit<F> {
    fn __lithia_init(self) -> K {
        (self.0)()
    }
}

impl RetrieveByCallAwait {
    pub fn __lithia_make<F, O, I>(self, f: F, init: I) -> SourceStart<O::Output, AwaitedValue<O::IntoFuture>>
    where
        F: FnOnce() -> O,
        O: IntoFuture<IntoFuture: Send + 'static>,
        I: InitFor<O::Output>,
    {
        let start: O::Output = init.__lithia_init();
        SourceStart { start, block: AwaitedValue(f().into_future()) }
    }
}

impl RetrieveByCall {
    pub fn __lithia_make<F, R, I>(self, f: F, _init: I) -> SourceStart<R, ()>
    where
        F: FnOnce() -> R,
        I: HasNoInitGiven,
    {
        SourceStart { start: f(), block: () }
    }
}

impl RetrieveByAwait {
    pub fn __lithia_make<T, I>(self, future: T, init: I) -> SourceStart<T::Output, AwaitedValue<T::IntoFuture>>
    where
        T: IntoFuture<IntoFuture: Send + 'static>,
        I: InitFor<T::Output>,
    {
        let start: T::Output = init.__lithia_init();
        SourceStart { start, block: AwaitedValue(future.into_future()) }
    }
}

impl Value {
    pub fn __lithia_make<T, I: HasNoInitGiven>(self, value: T, _init: I) -> SourceStart<T, ()> {
        SourceStart { start: value, block: () }
    }
}

impl RetrieveAsNode {
    pub fn __lithia_make<N, I: HasNoInitGiven>(self, node: N, _init: I) -> ExistingNodeSource<N> {
        ExistingNodeSource(node)
    }
}

/// A node given as a source node's value, which `node!` returns as it is (spec §3.1).
#[doc(hidden)]
pub struct ExistingNodeSource<N>(pub(super) N);

/// `node!` was given no options.
#[doc(hidden)]
pub struct NoOptions;

/// `node!` was given options.
#[doc(hidden)]
pub struct GivenOptions;

/// Refuses options where the value given is a node, which keeps its own (spec §3.1).
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "options apply to a node `node!` makes; a node given as the value is that node, with its own options",
    label = "this value is a node",
    note = "to store the node as a value, put it in parentheses: `node!((handle), …)`"
)]
pub trait HasNoNodeOptions {}

impl HasNoNodeOptions for NoOptions {}

impl<K, Block> SourceStart<K, Block> {
    /// The new source node, ready or pending (spec §3.1, §8).
    #[allow(private_bounds, reason = "only `node!` calls this")]
    pub fn __lithia_source<O>(
        self,
        site: &'static Site,
        _given: O,
        options: Options<K>,
        default_comparator: PickDefaultComparator<K>,
    ) -> SourceHandle<K>
    where
        K: NodeValue,
        Block: SourceBlock<K>,
    {
        source(site, &Captured::default(), Some(self.start), self.block, options, default_comparator, ())
    }

    /// The value of a field, for the node of fields that has it as an output (spec §3.7).
    pub fn __lithia_field_value<O>(
        self,
        site: &'static Site,
        _given: O,
        options: Options<K>,
        default_comparator: PickDefaultComparator<K>,
    ) -> FieldValue<K, Block>
    where
        K: NodeValue,
    {
        field_value(site, Captured::default(), self.start, self.block, options, default_comparator)
    }
}

impl<N: Readable> ExistingNodeSource<N> {
    /// The node given, as a field's value; a node's options are its own (spec §3.1).
    pub fn __lithia_field_value<O: HasNoNodeOptions>(
        self,
        _site: &'static Site,
        _given: O,
        _options: Options<N::Value>,
        _default_comparator: PickDefaultComparator<N::Value>,
    ) -> ExistingNodeSource<N> {
        self
    }

    /// The node given, as it is; a node's options are its own (spec §3.1).
    pub fn __lithia_source<O: HasNoNodeOptions>(
        self,
        _site: &'static Site,
        _given: O,
        _options: Options<N::Value>,
        _default_comparator: PickDefaultComparator<N::Value>,
    ) -> N {
        self.0
    }
}

/// The value a keyed source node holds: a value, or a function's result; a future cannot be keyed.
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`key` keeps a source node made from a value or a function's result, not from a future",
    label = "this value is awaited",
    note = "write `node!(async {{ … .await }}, {{ key: … }})` to key a node fed by a future"
)]
pub trait HasKeyableSource<T> {
    type Value;
    fn __lithia_keyed(self, value: T) -> Self::Value;
}

impl<T> HasKeyableSource<T> for Value {
    type Value = T;
    fn __lithia_keyed(self, value: T) -> T {
        value
    }
}

impl<F: FnOnce() -> R, R> HasKeyableSource<F> for RetrieveByCall {
    type Value = R;
    fn __lithia_keyed(self, f: F) -> R {
        f()
    }
}
