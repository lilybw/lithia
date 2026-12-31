// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Each sub-graph's struct implements `SubGraphType` beside itself, inside the call's block, so the
//! impl is local wherever the call stands; and a node may write its own type after its parameters (spec §3.7, §4.3).
#![deny(warnings, non_local_definitions)]

use lithia::{DerivedHandle, SubGraphType, SourceHandle, SubGraph, node};

fn name_of<N, F: SubGraphType>(_: &SubGraph<N, F>) -> &'static str {
    F::NAME
}

struct Shop;

impl Shop {
    fn open(&self, n: &SourceHandle<u32>) -> &'static str {
        let n: SourceHandle<u32> = n.clone();
        let till = node!(|n| -> u64 (pub coins: u32) {
            emit { coins: *n.get() };
            u64::from(*n.get())
        });
        let _: &DerivedHandle<u64> = till.node.handle();
        let _: &DerivedHandle<u32> = &till.coins;
        name_of(&till)
    }
}

#[lithia::main]
async fn main() {
    let n: SourceHandle<u32> = node!(1);
    let typed = node!(|n| -> u32 low { emit { low: *n.get() }; 2 });
    let typed_one = node!(|n| -> u8 pub high: u64 { emit { high: 1 }; 3 });
    let plain: DerivedHandle<i64> = node!(|n| -> i64 { i64::from(*n.get()) });
    let m: SourceHandle<u32> = n.clone();
    let waiting = node!(async move |m| -> String (seen) { emit { seen: *m.get() }; String::new() });
    let rect = node!(w: 2u32, h: |w| -> u32 (twice) { emit { twice: *w.get() * 2 }; *w.get() });
    let inside = || node!(x: 1u8);
    let _: (&DerivedHandle<u32>, &DerivedHandle<u8>, &DerivedHandle<String>) =
        (typed.node.handle(), typed_one.node.handle(), waiting.node.handle());
    let _: (&DerivedHandle<u32>, &DerivedHandle<u64>, &DerivedHandle<u32>) =
        (&typed.low, &typed_one.high, &rect.h.twice);
    let _ = plain;
    assert_eq!(name_of(&typed), "MainTyped");
    assert_eq!(name_of(&inside()), "MainNode1");
    assert_eq!(Shop.open(&n), "ShopOpenTill");
    assert_eq!(rect.node.subtle_names(), ["w", "h"]);
}
