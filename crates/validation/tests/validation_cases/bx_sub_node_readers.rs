// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Case BX: a reader of one sub-node of a node reruns only when that sub-node changes, and a reader of
//! its status stamp when its status does (spec §7.6).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedNode, SourceNode, Status, node};

lithia::__lita_access!("5db57a4c");
use lithia_access::{Options, SubNode, SubNodeSet};

const QUOTIENT: SubNode = SubNode::value(0);
const PARITY: SubNode = SubNode::value(1);

/// The sub-nodes of a quotient and a parity: those in which a new pair differs from the old.
fn halves(old: &(u32, u32), new: &(u32, u32)) -> SubNodeSet {
    let quotient: SubNodeSet = if old.0 != new.0 { QUOTIENT.into() } else { SubNodeSet::EMPTY };
    if old.1 != new.1 { quotient.with(PARITY) } else { quotient }
}

// A plain child reads the values whole.
#[lithia::test]
async fn case_bx_a_sub_node_reader_reruns_for_its_sub_node() {
    let n: SourceNode<i32> = node!(1);
    let cell: DerivedNode<(u32, u32)> = node!(
        |n| {
            let input: i32 = *n.get();
            assert!(input > 0, "not positive");
            ((100 / input) as u32, (input % 2) as u32)
        },
        { __layer: |o: Options<(u32, u32)>| lithia_access::sub_nodes(o, 2, halves) },
    );
    let (parity, status, plain): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let _parity: DerivedNode<u32> = node!(
        |cell| {
            parity.fetch_add(1, Ordering::SeqCst);
            cell.get().1
        },
        { __layer: |o: Options<u32>| lithia_access::reads(o, &[PARITY.into()]) },
    );
    let failed: DerivedNode<bool> = node!(
        |cell| {
            status.fetch_add(1, Ordering::SeqCst);
            matches!(lithia::status(&cell), Status::Failed(_))
        },
        { __layer: |o: Options<bool>| lithia_access::reads(o, &[SubNode::STATUS.into()]) },
    );
    let _plain: DerivedNode<u32> = node!(|cell| {
        plain.fetch_add(1, Ordering::SeqCst);
        cell.get().0
    });
    lithia::flush().await;
    let runs = || -> [u32; 3] { [&parity, &status, &plain].map(|r: &Arc<AtomicU32>| r.load(Ordering::SeqCst)) };
    assert_eq!(runs(), [1, 1, 1]);
    n.set(3); // the quotient changes; the parity and the status do not
    lithia::flush().await;
    assert_eq!(runs(), [1, 1, 2]);
    n.set(0); // the cell fails: its status changes, its value does not
    lithia::flush().await;
    assert_eq!((runs(), *failed.get()), ([1, 2, 2], true));
    n.set(2); // recovers: the parity and the quotient change, and the status
    lithia::flush().await;
    assert_eq!((runs(), *failed.get()), ([2, 3, 3], false));
}
