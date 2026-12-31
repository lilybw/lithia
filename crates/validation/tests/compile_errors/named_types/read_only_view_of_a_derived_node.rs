// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// A read-only view holds a derived node as its `Accessor`, as it holds a source node: it reads and does not
// dispose, reflow or scope it, in a named type's `PosAccessor`, an unnamed sub-graph's `accessor()` and a derived
// host-node's view alike (spec §3.3, §3.7, §4.3).
use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!();

fn order() -> Order {
    let order: Order = node!(pub id: u32 = 1, pub total: u64 = |id| u64::from(*id.get()) * 10);
    order
}

fn till(n: &SourceHandle<u32>) -> Till {
    let n: SourceHandle<u32> = n.clone();
    let till: Till = node!(|n| -> u64 (pub coins: u32) { emit { coins: *n.get() }; u64::from(*n.get()) * 100 });
    till
}

fn main() {
    let view: OrderAccessor = order().accessor();
    lithia::dispose(&view.total);
    lithia::reflow(&view.total);
    let _: DerivedHandle<u64> = view.total.clone().scoped();
    let rect = node!(w: 2u32, area: |w| *w.get() * 2);
    lithia::dispose(&rect.accessor().area);
    let n: SourceHandle<u32> = node!(1);
    let till_view: TillAccessor = till(&n).accessor();
    lithia::dispose(&till_view);
    lithia::reflow(&till_view.coins);
}
