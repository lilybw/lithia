// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Reclaiming a keyed node: the lookup in its creator's holdover, the refresh that hands it a new creation's value,
//! body and captures, and giving it back when it cannot be reused (spec §10.1, Keyed nodes).

use std::any::TypeId;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::runtime::Handle;

use crate::NodeValue;
use crate::api::options::{Equals, Policies};
use crate::engine::context;
use crate::engine::graph::header::{Header, KeyedIdentity, Kind};
use crate::engine::graph::ids::{NodeId, RunId};
use crate::engine::graph::keyed::{Inputs, KeyDetector, ReadMasks, has_key, same_reads};
use crate::engine::graph::node::{BodySlot, NodeRef, TypedNodeRef};
use crate::engine::graph::place::Place;
use crate::engine::graph::sched::{CreatorState, SchedGuard};
use crate::engine::lifetime::handles::SharedLease;
use crate::engine::lifetime::{drops, support};
use crate::engine::protocol::{after_unlock, batch, lifecycle};
use crate::engine::run::control::RunControl;

/// The creator of keyed creations made here: the node whose run is being polled, unless disposed.
pub(crate) fn creator() -> Option<NodeRef> {
    let run: Arc<RunControl> = context::creating_run()?;
    run.node.upgrade()
}

/// Reclaims the creator's held-over node with this key, site, kind, value type, policies, parents and reads of them
/// (`masks`) into the current generation's keyed set (spec §10.1, Keyed nodes).
pub(crate) fn reclaim(
    key: KeyDetector<'_>,
    kind: Kind,
    value_type: TypeId,
    shape: &Policies,
    parent_ids: &[NodeId],
    masks: &ReadMasks<'_>,
) -> Option<NodeRef> {
    let KeyDetector { site, hash, value } = key;
    let creator: NodeRef = creator()?;
    let header: &Header = creator.header();
    let fits = |candidate: &Header| -> bool {
        std::ptr::eq(candidate.site, site)
            && candidate.kind == kind
            && candidate.keyed_identity().is_some_and(|keyed: &KeyedIdentity| keyed.value_type == value_type)
            && candidate.shape == *shape
            && !candidate.is_ghost()
            && *candidate.parent_ids() == *parent_ids
            // Its parents' subscriber entries hold what it reads of each, so a refresh cannot change it.
            && (candidate.reads_given() || same_reads(candidate, masks))
    };
    loop {
        let (candidates, created): (Vec<NodeRef>, Vec<NodeRef>) = {
            let guard: SchedGuard<'_> = header.lock_sched();
            if guard.closed {
                return None;
            }
            match guard.creations.as_deref() {
                Some(creations) => {
                    (creations.holdover.bucket(hash, fits), creations.keyed.bucket(hash, |_: &Header| true))
                }
                None => (Vec::new(), Vec::new()),
            }
        };
        // Keys are compared with the scheduling lock released, as they run user code.
        let duplicate: bool = created.iter().any(|node: &NodeRef| has_key(node, hash, value));
        let chosen: Option<NodeRef> = candidates.into_iter().find(|node: &NodeRef| has_key(node, hash, value));
        let found: Option<NodeRef> = match chosen {
            None => None,
            Some(node) => {
                let mut guard: SchedGuard<'_> = header.lock_sched();
                if guard.closed {
                    return None;
                }
                // A candidate gone meanwhile is looked for again.
                let creations: &mut CreatorState = guard.creations_mut();
                let Some(taken) = creations.holdover.take(hash, node.header().id) else {
                    continue;
                };
                creations.keyed.insert(taken.clone());
                Some(taken)
            }
        };
        // A fresh node's creation reports it as the node joins its creator.
        if duplicate && found.is_some() {
            crate::engine::diag::duplicate_key(site);
        }
        return found;
    }
}

/// Gives a reclaimed node back: its creator's generation lets go of it at once.
pub(crate) fn unclaim(node: &NodeRef) {
    let creator: Option<NodeRef> = creator();
    let released: Option<NodeRef> = creator.as_ref().and_then(|creator: &NodeRef| {
        let mut guard: SchedGuard<'_> = creator.header().lock_sched();
        guard.lose_creations();
        let removed: Option<NodeRef> = guard
            .creations
            .as_deref_mut()
            .and_then(|creations: &mut CreatorState| creations.keyed.remove(node.header().id));
        if let Some(removed) = removed.as_ref() {
            support::edges::creation_lost(removed.header());
        }
        removed
    });
    if let Some(released) = released {
        support::edges::release_generation(vec![released]);
    }
}

/// Its creator's run has reclaimed `node`, refreshed if need be: it may run again (spec §7.2).
pub(crate) fn decided<K: NodeValue>(node: &TypedNodeRef<K>) {
    node.header().set_undecided(false);
    let erased: NodeRef = node.clone();
    after_unlock::resume(&erased);
}

/// Hands a reclaimed node what the new creation brought: its comparator, a source node its value,
/// a body its captures, then a rerun (spec §10.1, Keyed nodes). Counts the returned handle as an anchor.
pub(crate) fn refresh<K: NodeValue>(
    node: &TypedNodeRef<K>,
    value: K,
    body: BodySlot<K>,
    inputs: Inputs,
    equals: Option<Equals<K>>,
    lease: Option<SharedLease>,
) {
    let header: &Header = node.header();
    support::rise::add_anchors(header, 1, || -> NodeRef { node.clone() });
    let runtime: Option<&Handle> = header.runtime();
    if let Some(old) = node.adopt_equals(equals) {
        old.release(runtime);
    }
    match header.kind {
        Kind::Source => {
            // A write the node's `equals` may still find equal; a ghost is left alone.
            let _ = Place::Node(node.clone()).write(false, move |_: &K| value);
            inputs.release(runtime);
            return;
        }
        Kind::Derived => {}
        Kind::AsyncSource => {
            // The running block stops, and the new one runs under the next run id.
            let next: RunId = header.runs.advance(Ordering::SeqCst);
            if let Some(block) = header.block() {
                block.block_run.store(next, Ordering::SeqCst);
            }
        }
    }
    let old: BodySlot<K> = match node.code().with_body() {
        Some(code) => std::mem::replace(&mut code.lock().body, body),
        None => body,
    };
    let old_inputs: Option<Inputs> = match header.keyed_identity() {
        Some(keyed) => keyed.inputs.lock().replace(inputs),
        None => Some(inputs),
    };
    let erased: NodeRef = node.clone();
    if header.kind == Kind::AsyncSource {
        lifecycle::kill_run(&erased);
        // The old block stops: what it moved out counts from now on.
        let old: Option<SharedLease> = match header.block() {
            Some(block) => std::mem::replace(&mut *block.lease.lock(), lease),
            None => lease,
        };
        if let Some(old) = old {
            old.end();
        }
    }
    // A run the node owes already, gated until now, runs the new body: no rerun is needed for it.
    let owed: bool = header.kind == Kind::Derived
        && header.lock_sched().run_state().is_some_and(crate::engine::graph::sched::RunSchedule::owes_a_run);
    if !owed {
        batch::record_refresh(&erased);
    }
    if let Some(old) = old {
        drops::drop_later(old, runtime);
    }
    if let Some(old) = old_inputs {
        old.release(runtime);
    }
    // The unused initial value; one whose drop can run user code drops once this thread holds no lithia lock.
    drops::drop_owned(value, runtime);
}

/// A reclaimed node keeps its lineage, which the creator's next run then finds too.
pub(crate) fn keep_lineage(header: &Header) {
    let creator: Option<NodeRef> = creator();
    if let (Some(creator), Some(lineage), Some(key)) = (creator, header.lineage(), header.key()) {
        creator.header().lineage_root().keep_keyed(std::ptr::from_ref(header.site).addr(), key.hash, lineage);
    }
}
