// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes with outputs (spec §3.7) in place of the stores and cells of sub-nodes: a write of one
//! output, or an emit that changes one, reruns only that output's readers.

use super::{Handle, sum};
use crate::cases::{self, Case, FIELDS, READERS};
use crate::measure::{self, Stats};
use lithia::{Readable, SourceHandle, node};

/// A source host-node with one source output per field, every output's handle in field order.
macro_rules! output_store {
    ($($f:ident),*) => {{
        let store = node!(($($f { init: 0u64 }),*) {});
        let handles: Vec<SourceHandle<u64>> = vec![$(store.$f.clone()),*];
        handles
    }};
}

/// A derived host-node computing one output per field from `source`, every output's handle in field order.
macro_rules! output_cell {
    ($source:ident; $(($f:ident $at:literal))*) => {{
        let cell = node!(|$source| ($($f),*) {
            let v: u64 = *$source.get();
            emit { $($f: cases::output(v, FIELDS, $at)),* };
        });
        let handles: Vec<Handle> = vec![$(cell.$f.clone()),*];
        handles
    }};
}

/// The 32 source outputs of a store host-node holding 0, in field order.
pub fn store() -> Vec<SourceHandle<u64>> {
    output_store!(
        f0, f1, f2, f3, f4, f5, f6, f7, f8, f9, f10, f11, f12, f13, f14, f15, f16, f17, f18, f19, f20, f21, f22, f23,
        f24, f25, f26, f27, f28, f29, f30, f31
    )
}

/// The 32 outputs of a derived host-node computing `cases::output` of `source` for each, in field order.
pub fn cell(source: &SourceHandle<u64>) -> Vec<Handle> {
    output_cell!(source; (f0 0) (f1 1) (f2 2) (f3 3) (f4 4) (f5 5) (f6 6) (f7 7) (f8 8) (f9 9) (f10 10) (f11 11) (f12 12) (f13 13) (f14 14) (f15 15) (f16 16) (f17 17) (f18 18) (f19 19) (f20 20) (f21 21) (f22 22) (f23 23) (f24 24) (f25 25) (f26 26) (f27 27) (f28 28) (f29 29) (f30 30) (f31 31))
}

/// `READERS` nodes for each of `outputs`, source or derived, the `r`-th adding `r`: `output_readers(&store())`.
pub fn output_readers<R: Readable<Value = u64> + Clone + Send + Sync + 'static>(outputs: &[R]) -> Vec<Handle> {
    outputs.iter().flat_map(|o: &R| (0..READERS).map(move |r: u64| -> Handle { node!(|o| *o.get() + *r) })).collect()
}

/// Case `store-outputs`: as `store`, the store a source host-node with 32 source outputs, one written per iteration.
pub async fn store_outputs(case: &'static Case) -> Stats {
    let outputs: Vec<SourceHandle<u64>> = store();
    let nodes: Vec<Handle> = output_readers(&outputs);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        outputs[cases::field_slot(i, FIELDS)].set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}

/// Case `cell-outputs`: as `cell`, the node computing the 32 outputs a derived host-node that emits them.
pub async fn cell_outputs(case: &'static Case) -> Stats {
    let source: SourceHandle<u64> = node!(0u64);
    let outputs: Vec<Handle> = cell(&source);
    let nodes: Vec<Handle> = output_readers(&outputs);
    measure::asynchronous(case.name, case.expected, async |i: u64| -> u64 {
        source.set(i);
        lithia::flush().await;
        sum(&nodes)
    })
    .await
}
