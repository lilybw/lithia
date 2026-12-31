// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What feeds a source node: nothing beyond the value it starts with, a future, an async block that emits, or a block
//! that runs in the call that makes the node (spec §3.1, §3.6, §3.7 rule 4, §8).

use std::future::Future;
use std::sync::Arc;

use crate::api::handle::SourceHandle;
use crate::api::options::{KeyGiven, KeyOption, Options};
use crate::engine::graph::async_block::{AsyncBlock, BlockCode, CurrentBlock};
use crate::engine::graph::keyed::{CapturedComparisonInputs, Key as KeyValue, LastGiven};
use crate::engine::graph::load::ValueOnceThere;
use crate::engine::graph::node::{BoxFut, TypedNodeRef};
use crate::engine::graph::outputs::{
    AnyOutput, AnyValue, OutputCell, OutputCells, drop_first_values, settle_at_creation,
};
use crate::engine::graph::parts::{BodyPart, ChromaPart, NoBody, OutputsPart, chroma};
use crate::engine::graph::place::ValueLocation;
use crate::engine::lifetime::drops;
use crate::engine::lifetime::handles::{HeldAsByAHandle, SharedLease};
use crate::engine::protocol::reclaim::{adopt_comparator, refresh_by_block};
use crate::engine::run::emit::{self as run_emits, EmitCollector, PolledEmits, run_of_this_body};
use crate::engine::run::load::UnstartedLoad;
use crate::expand::awaited::{AllThere, SomeAwaited};
use crate::expand::capture::Captured;
use crate::expand::create::{node_handle_of, settle_reclaimed, source_node, take_reclaimed};
use crate::expand::emitting::{LastItem, giving_last_item};
use crate::expand::keyed::{GivenKey, typed};
use crate::expand::outputs::OutputIndex;
use crate::{NodeValue, Site};

/// A source node as its call of `node!` gives it, before what feeds it is.
pub(crate) struct GivenSource<'a, K: NodeValue, Key> {
    pub(super) site: &'static Site,
    pub(super) captured: &'a Captured,
    /// What it starts with; none where its block emits its value on every path.
    pub(super) start: Option<K>,
    pub(super) options: Options<K, Key>,
    pub(super) outputs: OutputCells,
}

impl<K: NodeValue, Key: KeyOption> GivenSource<'_, K, Key> {
    /// The node, fed by `code`.
    fn fed_by<Chroma, Outputs, Body>(self, code: Body::Code) -> SourceHandle<K>
    where
        Chroma: ChromaPart,
        Outputs: OutputsPart,
        Body: BodyPart<Value = K>,
    {
        let Some(start) = self.start else {
            unreachable!("lithia: a source node's block emitted no value for it, and it was given none")
        };
        source_node::<K, Chroma, Outputs, Body, Key>(self.site, self.captured, start, code, self.options, self.outputs)
    }
}

/// What feeds a source node: `()`, [`AwaitedValue`], [`EmittingBlock`] or [`BlockInTheCall`].
pub(crate) trait SourceBlock<K: NodeValue> {
    /// The node `given` describes, fed by this.
    fn into_node<Outputs: OutputsPart, Key: KeyOption>(self, given: GivenSource<'_, K, Key>) -> SourceHandle<K>;
}

/// Nothing: the value it starts with is there (spec §3.1).
impl<K: NodeValue> SourceBlock<K> for () {
    #[inline]
    fn into_node<Outputs: OutputsPart, Key: KeyOption>(self, given: GivenSource<'_, K, Key>) -> SourceHandle<K> {
        given.fed_by::<chroma::Sync, Outputs, NoBody<K>>(())
    }
}

/// A future, or an async block that emits nothing: its run hands it over, as `emit { node: value }` would (spec §3.1, §8).
#[doc(hidden)]
pub struct AwaitedValue<F>(pub F);

impl<F: Future<Output: NodeValue> + Send + 'static> SourceBlock<F::Output> for AwaitedValue<F> {
    #[inline]
    fn into_node<Outputs: OutputsPart, Key: KeyOption>(
        self,
        given: GivenSource<'_, F::Output, Key>,
    ) -> SourceHandle<F::Output> {
        let value: ValueOnceThere = leased(given.captured, async move { Some(Arc::new(self.0.await) as AnyValue) });
        let given: GivenSource<'_, F::Output, Key> = match found_unchanged(given) {
            Ok(found) => {
                // It would load what the future before it, of the same captures, does.
                drops::drop_later(value, node_handle_of(&found).node.identity().runtime());
                return found;
            }
            Err(given) => given,
        };
        let load: UnstartedLoad = UnstartedLoad::of_a_new_node(given.site, value);
        let code: BlockCode<F::Output> = BlockCode::HandsOver(vec![load]);
        let lease: Option<SharedLease> = given.captured.lease.clone();
        given.fed_by::<chroma::Async, Outputs, AsyncBlock<F::Output>>(CurrentBlock::brought(code, lease))
    }
}

/// An async block that emits, as a stream's loop does, or whose node has outputs; how it ends; and its node's own value
/// (spec §3.6, §8).
#[doc(hidden)]
pub struct EmittingBlock<F, E, K>(pub F, pub E, pub OutputIndex<K>);

impl<K, F, E> SourceBlock<K> for EmittingBlock<F, E, K>
where
    K: NodeValue,
    F: Future + Send + 'static,
    E: LastItem<F::Output, K>,
{
    #[inline]
    fn into_node<Outputs: OutputsPart, Key: KeyOption>(self, given: GivenSource<'_, K, Key>) -> SourceHandle<K> {
        let EmittingBlock(block, end, _): EmittingBlock<F, E, K> = self;
        let block: BoxFut<Option<K>> = leased(given.captured, giving_last_item(block, end));
        let lease: Option<SharedLease> = given.captured.lease.clone();
        given.fed_by::<chroma::Async, Outputs, AsyncBlock<K>>(CurrentBlock::brought(BlockCode::Async(block), lease))
    }
}

/// `block`, which ends the lease of the handles it took over once it drops (spec §4.2).
fn leased<T, F: Future<Output = T> + Send + 'static>(captured: &Captured, block: F) -> BoxFut<T> {
    match captured.lease.clone() {
        Some(lease) => Box::pin(LeasedBlock { block, lease: EndsLease(lease) }),
        None => Box::pin(block),
    }
}

pin_project_lite::pin_project! {
    /// A one-shot block that ends its lease once dropped: fields drop in order, so the lease ends
    /// after what the block still owns (spec §4.2).
    struct LeasedBlock<F> {
        #[pin]
        block: F,
        lease: EndsLease,
    }
}

impl<F: Future> Future for LeasedBlock<F> {
    type Output = F::Output;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<F::Output> {
        self.project().block.poll(cx)
    }
}

/// Ends a lease when dropped.
struct EndsLease(SharedLease);

impl Drop for EndsLease {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// A block that runs in the call that makes the node, giving its run's last item or none; the chroma of its emits says
/// whether the node awaits anything once it has run (spec §3.1, §3.6, §3.7 rule 4).
#[doc(hidden)]
pub struct BlockInTheCall<Chroma, Block>(pub Chroma, pub Block);

/// All is there once the block has run.
impl<K: NodeValue, Block: FnOnce() -> Option<K>> SourceBlock<K> for BlockInTheCall<AllThere, Block> {
    #[inline]
    fn into_node<Outputs: OutputsPart, Key: KeyOption>(self, given: GivenSource<'_, K, Key>) -> SourceHandle<K> {
        match run_block(given, Box::new(self.1)) {
            Ok((ran, _)) => ran.fed_by::<chroma::Sync, Outputs, NoBody<K>>(()),
            Err(reclaimed) => reclaimed,
        }
    }
}

/// What the block handed over is `Pending` until it lands; the node's run awaits it.
impl<K: NodeValue, Block: FnOnce() -> Option<K>> SourceBlock<K> for BlockInTheCall<SomeAwaited, Block> {
    #[inline]
    fn into_node<Outputs: OutputsPart, Key: KeyOption>(self, given: GivenSource<'_, K, Key>) -> SourceHandle<K> {
        match run_block(given, Box::new(self.1)) {
            Ok((ran, loads)) => {
                let code: CurrentBlock<K> = CurrentBlock::brought(BlockCode::HandsOver(loads), None);
                ran.fed_by::<chroma::Async, Outputs, AsyncBlock<K>>(code)
            }
            Err(reclaimed) => reclaimed,
        }
    }
}

/// The node as its block left it, with the loads the block handed over; or the node its key found, refreshed.
type BlockRan<'a, K, Key> = Result<(GivenSource<'a, K, Key>, Vec<UnstartedLoad>), SourceHandle<K>>;

/// Runs a source node's block, whose emits land in cells until the node exists (spec §3.6, §3.7 rule 4), a `dyn` so that
/// all blocks of one value type share this.
fn run_block<'a, K: NodeValue, Key: KeyOption>(
    mut given: GivenSource<'a, K, Key>,
    block: Box<dyn FnOnce() -> Option<K> + '_>,
) -> BlockRan<'a, K, Key> {
    let reclaimed: Option<HeldAsByAHandle> =
        given.options.keyed.given().and_then(|key: &mut KeyGiven| take_reclaimed(&mut key.0, given.captured));
    // A node reclaimed has a value, which it keeps where the block emits none.
    let start: Option<K> = given.start.take().filter(|_: &K| reclaimed.is_none());
    let (site, outputs): (&'static Site, &OutputCells) = (given.site, &given.outputs);
    let own: Arc<OutputCell<K>> =
        Arc::new(OutputCell::new(0, site, start, given.options.equals.clone(), given.options.shape));
    if let Some(reclaimed) = &reclaimed {
        drop_first_values(outputs, reclaimed.node().identity().runtime());
    }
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
    match reclaimed {
        None => {
            settle_at_creation(outputs);
            if let Some(KeyGiven(key)) = given.options.keyed.given() {
                key.starts_with_init = matches!(own.first_given(), LastGiven::Nothing);
            }
            Ok((GivenSource { start: own.take_value(), ..given }, loads))
        }
        Some(reclaimed) => Err(refreshed(given, reclaimed, own.take_value(), loads)),
    }
}

/// The node found by its key whose maker captured what it did before, as it is but for its comparator (spec §4.7).
fn found_unchanged<'a, K: NodeValue, Key: KeyOption>(
    mut given: GivenSource<'a, K, Key>,
) -> Result<SourceHandle<K>, GivenSource<'a, K, Key>> {
    let reclaimed: Option<HeldAsByAHandle> = given
        .options
        .keyed
        .given()
        .filter(|key: &&mut KeyGiven| key.0.changed.is_empty())
        .and_then(|key: &mut KeyGiven| take_reclaimed(&mut key.0, given.captured));
    let Some(reclaimed) = reclaimed else { return Err(given) };
    let node: TypedNodeRef<K> = typed(reclaimed.node().clone());
    let (key, captures): (KeyValue, CapturedComparisonInputs) = found_by_key(given.options.keyed).key(given.site);
    captures.release(node.as_node().identity().runtime());
    adopt_comparator(&node, given.options.equals);
    settle_reclaimed(&node, key);
    Ok(SourceHandle::outside(&ValueLocation::Node(node)))
}

/// The key that found a node, and what its creation captured.
fn found_by_key<Key: KeyOption>(keyed: Key) -> GivenKey {
    let KeyGiven(keyed): KeyGiven = keyed.into_given().expect("lithia: a node reclaimed without a key");
    keyed
}

/// The node `reclaimed` by its key, given what its creation's block left (spec §10.1, Keyed nodes).
fn refreshed<K: NodeValue, Key: KeyOption>(
    given: GivenSource<'_, K, Key>,
    reclaimed: HeldAsByAHandle,
    own: Option<K>,
    loads: Vec<UnstartedLoad>,
) -> SourceHandle<K> {
    let node: TypedNodeRef<K> = typed(reclaimed.node().clone());
    let mut keyed: GivenKey = found_by_key(given.options.keyed);
    let changed: Vec<u32> = std::mem::take(&mut keyed.changed);
    let (key, captures): (KeyValue, CapturedComparisonInputs) = keyed.key(given.site);
    refresh_by_block(&node, own, loads, captures, &changed, given.options.equals, &given.outputs);
    settle_reclaimed(&node, key);
    SourceHandle::outside(&ValueLocation::Node(node))
}
