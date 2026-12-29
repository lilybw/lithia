// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The values of a node of fields: `node!(x: 1, y: 2)` is a host-node whose block emits each as an output, as
//! `node!((x, y) { emit { x: 1, y: 2 } })` writes it (spec §3.7).

use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::access::sub_nodes::SubNode;
use crate::api::handle::{Readable, SourceHandle};
use crate::api::options::{Options, resilience};
use crate::engine::graph::ids::Stamp;
use crate::engine::graph::load::ValueOnceThere;
use crate::engine::graph::node::NodeRef;
use crate::engine::graph::outputs::AnyValue;
use crate::engine::graph::sub_nodes::SubNodesChanged;
use crate::engine::protocol::batch;
use crate::engine::run::emit::{self as run_emits, RunOfBody, run_of_this_body};
use crate::expand::awaited::{AllThere, EmitChroma, SomeAwaited};
use crate::expand::capture::Captured;
use crate::expand::create::source;
use crate::expand::hosts::source_out;
use crate::expand::made::ExistingNodeSource;
use crate::expand::options::PickDefaultComparator;
use crate::expand::outputs::{BesideFieldsThatFail, DeclaredOutputs, OutputDecl, OutputIndex, output_decl};
use crate::expand::source_block::{AwaitedValue, BlockInTheCall, SourceBlock, leased_value};
use crate::{NodeValue, Site};

/// A field's value, evaluated, before the node whose output it is exists.
#[doc(hidden)]
pub struct FieldValue<K, Block> {
    site: &'static Site,
    captured: Captured,
    start: K,
    block: Block,
    options: Options<K>,
    default_comparator: PickDefaultComparator<K>,
}

/// A field's value `start`, or the future `block` that gives it and starts with it, with the field's options.
#[doc(hidden)]
pub fn field_value<K: NodeValue, Block>(
    site: &'static Site,
    captured: Captured,
    start: K,
    block: Block,
    options: Options<K>,
    default_comparator: PickDefaultComparator<K>,
) -> FieldValue<K, Block> {
    FieldValue { site, captured, start, block, options, default_comparator }
}

/// What the block of a node of fields does with one field's value.
pub enum FirstEmit {
    Value(AnyValue),
    Load(ValueOnceThere),
}

/// What feeds a field's value: nothing, or the future it awaits.
pub trait FieldBlock<K: NodeValue> {
    /// Whether the value is awaited.
    type Chroma: EmitChroma;

    /// What the output starts with, none where the block of its host-node writes it at once, and that block's emit.
    fn first_emit(self, start: K, captured: &Captured) -> (Option<K>, FirstEmit);
}

impl<K: NodeValue> FieldBlock<K> for () {
    type Chroma = AllThere;

    fn first_emit(self, start: K, _captured: &Captured) -> (Option<K>, FirstEmit) {
        (None, FirstEmit::Value(Arc::new(start)))
    }
}

impl<F: Future<Output: NodeValue> + Send + 'static> FieldBlock<F::Output> for AwaitedValue<F> {
    type Chroma = SomeAwaited;

    fn first_emit(self, start: F::Output, captured: &Captured) -> (Option<F::Output>, FirstEmit) {
        (Some(start), FirstEmit::Load(leased_value(captured, self.0)))
    }
}

/// The outputs a node of fields has so far, in the order written, and what its block emits to each; `Chroma` says whether
/// one is awaited.
#[doc(hidden)]
pub struct FieldOutputs<Chroma> {
    outputs: Vec<OutputDecl>,
    emits: Vec<FirstEmit>,
    captured: Captured,
    chroma: PhantomData<fn() -> Chroma>,
}

impl FieldOutputs<AllThere> {
    /// None yet.
    pub fn none() -> FieldOutputs<AllThere> {
        FieldOutputs { outputs: Vec::new(), emits: Vec::new(), captured: Captured::default(), chroma: PhantomData }
    }
}

/// A field that is an output of its node, by its index.
#[doc(hidden)]
pub struct FieldAsOutput<K>(OutputIndex<K>);

impl<K, Block> FieldValue<K, Block> {
    /// The next of `fields`, which starts with this value; and the fields with it.
    #[allow(private_bounds, reason = "only `node!` calls this")]
    pub fn __lithia_add_to<Chroma: EmitChroma>(
        self,
        fields: FieldOutputs<Chroma>,
    ) -> (FieldAsOutput<K>, FieldOutputs<<Block::Chroma as EmitChroma>::Beside<Chroma>>)
    where
        K: NodeValue,
        Block: FieldBlock<K>,
    {
        let FieldValue { site, captured: captured_here, start, block, options, default_comparator }: FieldValue<
            K,
            Block,
        > = self;
        let FieldOutputs { mut outputs, mut emits, mut captured, .. }: FieldOutputs<Chroma> = fields;
        let out: OutputIndex<K> = OutputIndex::new(outputs.len() as u32);
        let (init, emit): (Option<K>, FirstEmit) = block.first_emit(start, &captured_here);
        outputs.push(output_decl(site, out, init, options, default_comparator));
        emits.push(emit);
        captured.join(captured_here);
        (FieldAsOutput(out), FieldOutputs { outputs, emits, captured, chroma: PhantomData })
    }
}

impl<K: NodeValue> FieldAsOutput<K> {
    /// Its handle, once `host` is made.
    pub fn __lithia_handle(self, host: &SourceHandle<()>) -> SourceHandle<K> {
        source_out(host, self.0)
    }
}

impl<N: Readable> ExistingNodeSource<N> {
    /// A field whose value is a node is that node, beside the outputs (spec §3.1, §3.7).
    pub fn __lithia_add_to<Chroma>(self, fields: FieldOutputs<Chroma>) -> (Self, FieldOutputs<Chroma>) {
        (self, fields)
    }

    /// The node itself.
    pub fn __lithia_handle(self, _host: &SourceHandle<()>) -> N {
        self.0
    }
}

/// The source node of `fields`, whose block emits each in the order written (spec §3.7).
#[doc(hidden)]
#[allow(private_bounds, reason = "only `node!` calls this")]
pub fn source_of_fields<Chroma: EmitChroma>(
    site: &'static Site,
    fields: FieldOutputs<Chroma>,
    options: Options<()>,
    default_comparator: PickDefaultComparator<()>,
) -> SourceHandle<()>
where
    BlockInTheCall<Chroma, Box<dyn FnOnce() -> Option<()>>>: SourceBlock<()>,
{
    source_beside(site, fields, options, default_comparator, |outputs: Vec<OutputDecl>| outputs)
}

/// `source_of_fields`, for a node some of whose fields are nodes of their own that fail with it (spec §3.7, §9.2).
#[doc(hidden)]
#[allow(private_bounds, reason = "only `node!` calls this")]
pub fn source_of_fields_beside_nodes<Chroma: EmitChroma>(
    site: &'static Site,
    fields: FieldOutputs<Chroma>,
    options: Options<()>,
    default_comparator: PickDefaultComparator<()>,
) -> SourceHandle<()>
where
    BlockInTheCall<Chroma, Box<dyn FnOnce() -> Option<()>>>: SourceBlock<()>,
{
    source_beside(site, fields, options, default_comparator, BesideFieldsThatFail)
}

/// The source node of `fields`, which declares them as `declared` makes of them.
fn source_beside<Chroma: EmitChroma, Declared: DeclaredOutputs>(
    site: &'static Site,
    fields: FieldOutputs<Chroma>,
    options: Options<()>,
    default_comparator: PickDefaultComparator<()>,
    declared: impl FnOnce(Vec<OutputDecl>) -> Declared,
) -> SourceHandle<()>
where
    BlockInTheCall<Chroma, Box<dyn FnOnce() -> Option<()>>>: SourceBlock<()>,
{
    let FieldOutputs { outputs, emits, captured, .. }: FieldOutputs<Chroma> = fields;
    let block: Box<dyn FnOnce() -> Option<()>> = Box::new(move || -> Option<()> {
        let run: RunOfBody = run_of_this_body();
        for (index, emit) in (0_u32..).zip(emits) {
            match emit {
                FirstEmit::Value(value) => run_emits::emit(run, Some(index), value),
                FirstEmit::Load(value) => run_emits::hand(run, Some(index), value, None),
            }
        }
        None
    });
    let block: BlockInTheCall<Chroma, Box<dyn FnOnce() -> Option<()>>> = BlockInTheCall(Chroma::CHROMA, block);
    source(site, &captured, Some(()), block, options, default_comparator, declared(outputs))
}

/// Fails `field`, a node of its own, while `host` fails, unless its `resilience` is `COMPLETE`: as an output's does
/// (spec §3.7, §9.2). The host-node is no parent of it, and neither keeps the other alive.
#[doc(hidden)]
pub fn link_field_to_host<Field: Readable>(field: &Field, host: &SourceHandle<()>) {
    let field: NodeRef = field.__lithia_node().node;
    if field.identity().shape.resilience != resilience::COMPLETE && host.__lithia_node().node.link_field(&field) {
        batch::record_write(&field, Stamp::NONE, SubNodesChanged::one(SubNode::STATE).with(SubNode::ERROR));
    }
}
