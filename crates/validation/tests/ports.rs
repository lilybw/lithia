// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Validation case BX: ports, which crates built on lithia reach through their access module (spec §7.6).
//! Every case runs under the workspace's test timeout (`.cargo/config.toml`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use lithia::{DerivedNode, SourceNode, Status, node};

lithia::__lithion_access!("7aab4fe8");
use lithia_access::{Options, Port, PortSet};

const QUOTIENT: Port = Port::value(0);
const PARITY: Port = Port::value(1);

/// The ports of a quotient and a parity: those in which a new pair differs from the old.
fn halves(old: &(u32, u32), new: &(u32, u32)) -> PortSet {
    let quotient: PortSet = if old.0 != new.0 { QUOTIENT.into() } else { PortSet::EMPTY };
    if old.1 != new.1 { quotient.with(PARITY) } else { quotient }
}

// Case BX: a reader of one port reruns only when that port changes, and a reader of the status port
// only when the status does; a plain child reads the value ports whole.
#[lithia::test]
async fn case_bx_a_port_reader_reruns_for_its_port() {
    let n: SourceNode<i32> = node!(1);
    let cell: DerivedNode<(u32, u32)> = node!(
        |n| {
            let input: i32 = *n.get();
            assert!(input > 0, "not positive");
            ((100 / input) as u32, (input % 2) as u32)
        },
        __layer = |o: Options<(u32, u32)>| lithia_access::ports(o, 2, halves)
    );
    let (parity, status, plain): (Arc<AtomicU32>, Arc<AtomicU32>, Arc<AtomicU32>) = Default::default();
    let _parity: DerivedNode<u32> = node!(
        |cell| {
            parity.fetch_add(1, Ordering::SeqCst);
            cell.get().1
        },
        __layer = |o: Options<u32>| lithia_access::reads(o, &[PARITY.into()])
    );
    let failed: DerivedNode<bool> = node!(
        |cell| {
            status.fetch_add(1, Ordering::SeqCst);
            matches!(lithia::status(&cell), Status::Failed(_))
        },
        __layer = |o: Options<bool>| lithia_access::reads(o, &[Port::STATUS.into()])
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
