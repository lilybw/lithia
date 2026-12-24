// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The emits of a host-node's body, collected while it is polled or called, for the item that lands them
//! (spec §3.7 rule 2).

use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::NodeValue;
use crate::engine::graph::node::NodeRef;
use crate::engine::graph::outputs::{Emit, Emits, OutputCell};

/// What one sink collects: the emits of a poll, and the host-node whose outputs they are compared with.
struct Collected {
    emits: Emits,
    /// A derived host-node: only its current run's items change its outputs, so an emit compared
    /// with an output's value still compares the same at the poll's end (spec §3.7 rules 3, 4).
    host: Option<NodeRef>,
    /// The outputs below 64 an emit of this poll is recorded for; a later emit of one is compared at
    /// the land, with what that emit landed.
    recorded: u64,
    /// Whether the body emitted at all since the sink was entered, an emit found equal and left out too.
    emitted: bool,
}

crate::engine::sync::thread_local! {
    /// What the host-node bodies being polled on this thread collect, innermost last.
    static SINKS: RefCell<Vec<Collected>> = const { RefCell::new(Vec::new()) };
}

/// Collects the emits of a host-node's body while it is polled or called; a body run inside
/// another's, as a source host-node's creation run is, collects its own.
#[must_use = "emits are collected only while the sink lives"]
pub(crate) struct Sink(PhantomData<*const ()>);

impl Sink {
    /// Starts collecting; `host`, a derived host-node, lets an emit its comparator finds equal go unrecorded.
    pub(crate) fn enter(host: Option<NodeRef>) -> Sink {
        SINKS.with(|sinks: &RefCell<Vec<Collected>>| {
            sinks.borrow_mut().push(Collected { emits: Vec::new(), host, recorded: 0, emitted: false });
        });
        Sink(PhantomData)
    }

    /// Whether the body has emitted since the sink was entered, whether or not a value changed (spec §7.3 item 4).
    pub(crate) fn emitted(&self) -> bool {
        SINKS.with(|sinks: &RefCell<Vec<Collected>>| sinks.borrow().last().is_some_and(|last: &Collected| last.emitted))
    }

    /// The emits collected so far.
    pub(crate) fn take(&self) -> Emits {
        SINKS.with(|sinks: &RefCell<Vec<Collected>>| {
            let mut sinks: std::cell::RefMut<'_, Vec<Collected>> = sinks.borrow_mut();
            let Some(collected) = sinks.last_mut() else {
                return Vec::new();
            };
            collected.recorded = 0;
            std::mem::take(&mut collected.emits)
        })
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        let left: Option<Collected> = SINKS.with(|sinks: &RefCell<Vec<Collected>>| sinks.borrow_mut().pop());
        drop(left);
    }
}

/// Emits `value` to the output at `index` of the host-node whose body is running (spec §3.7 rule 2).
#[track_caller]
pub(crate) fn emit<T: NodeValue>(index: u32, value: T) {
    let mut held: Option<T> = Some(value);
    let unchanged: Option<T> = SINKS.with(|sinks: &RefCell<Vec<Collected>>| -> Option<T> {
        let Ok(mut sinks) = sinks.try_borrow_mut() else {
            panic!("lithia: `emit` inside an `equals` comparator is not allowed");
        };
        let collected: &mut Collected = sinks.last_mut()?;
        let value: T = held.take()?;
        collected.emitted = true;
        let bit: u64 = 1u64.checked_shl(index).unwrap_or(0);
        // An emit equal to the output's value changes nothing (spec §3.7 rule 3): it goes unboxed
        // and unrecorded where no write can come between it and the land.
        if bit != 0
            && collected.recorded & bit == 0
            && let Some(host) = &collected.host
            && let Some(cell) = host.header().outputs().get(index as usize)
            && let Some(cell) = cell.as_any().downcast_ref::<OutputCell<T>>()
            && cell.unchanged_by(&value)
        {
            return Some(value);
        }
        collected.recorded |= bit;
        collected.emits.push(Emit { index, value: Arc::new(value) });
        None
    });
    // In the body, as any value it lets go of.
    drop(unchanged);
    assert!(held.is_none(), "lithia: `emit` works only in the body of a node! that declares outputs");
}
