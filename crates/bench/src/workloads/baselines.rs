// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The same work without lithia, for scale: bodies called inline, a graph recomputed in order under
//! one lock, allocations of a node's size, a counter every thread adds to and the runtime's handle.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

/// `length` bodies adding 1, called one after another: a chain's runs with nothing around them.
pub struct Inline {
    bodies: Vec<fn(u64) -> u64>,
}

impl Inline {
    /// `length` bodies.
    pub fn new(length: u64) -> Inline {
        Inline { bodies: (0..length).map(|_: u64| (|x: u64| x + 1) as fn(u64) -> u64).collect() }
    }

    /// Calls every body in turn on `round`; returns the last one's value.
    pub fn run(&self, round: u64) -> u64 {
        self.bodies.iter().fold(round, |acc: u64, f: &fn(u64) -> u64| f(acc))
    }
}

/// The pairs of [`crate::workloads::graphs::Layers`] recomputed in order under one global lock.
pub struct LockedLayers {
    values: Mutex<Vec<(u64, u64)>>,
}

impl LockedLayers {
    /// `layers` layers below the first pair.
    pub fn new(layers: usize) -> LockedLayers {
        LockedLayers { values: Mutex::new(vec![(0, 0); layers + 1]) }
    }

    /// Takes the lock and recomputes every layer from a write of `round`.
    pub fn recompute(&self, round: u64) {
        let mut guard: std::sync::MutexGuard<'_, Vec<(u64, u64)>> = self.values.lock().unwrap();
        guard[0] = (round + 1, round + 2);
        for layer in 1..guard.len() {
            let (l, r): (u64, u64) = guard[layer - 1];
            guard[layer] = (l + r, l.max(r));
        }
    }

    /// The last layer's pair.
    pub fn last(&self) -> (u64, u64) {
        let guard: std::sync::MutexGuard<'_, Vec<(u64, u64)>> = self.values.lock().unwrap();
        guard[guard.len() - 1]
    }
}

/// About the size of a node record, so the allocator sees what creations ask of it.
pub type NodeSized = [u64; 112];

/// Pushes `count` node-sized boxes onto `boxes`.
pub fn fill_boxes(boxes: &mut Vec<Box<NodeSized>>, count: u64) {
    for value in 0..count {
        boxes.push(std::hint::black_box(Box::new([value; 112])));
    }
}

/// One counter every thread adds to, as every creation adds to the `NodeId` counter.
static SHARED: AtomicU64 = AtomicU64::new(0);

/// Adds 1 to the shared counter `adds` times.
pub fn add_shared(adds: u64) {
    for _ in 0..adds {
        std::hint::black_box(SHARED.fetch_add(1, Ordering::SeqCst));
    }
}

/// Takes the current runtime's handle and drops it, `pairs` times, as every creation and free does.
pub fn runtime_handles(pairs: u64) {
    for _ in 0..pairs {
        drop(std::hint::black_box(tokio::runtime::Handle::current()));
    }
}
