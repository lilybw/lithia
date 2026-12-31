// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The cases every library runs, their sizes, and the values a correct run observes.

/// Nodes in the chain of `deep` and of `create`, and below the cut of `avoidable`.
pub const DEEP: u64 = 100;
/// Nodes reading the one source in `broad`.
pub const BROAD: u64 = 1_000;
/// Diamonds in a row in `diamonds`.
pub const DIAMONDS: u64 = 10;
/// Sources summed by the binary tree of `tree`.
pub const TREE: u64 = 256;
/// Nodes built and dropped per iteration in `create`.
pub const CREATE: u64 = 1_000;
/// Nodes in `parallel`, each doing `WORK` rounds of a xorshift.
pub const PARALLEL: u64 = 64;
/// Rounds of work per node in `parallel`.
pub const WORK: u64 = 20_000;
/// Nodes in each point of the `width` series, each doing `WORK` rounds.
pub const WIDTHS: [u64; 7] = [10, 30, 100, 300, 1_000, 3_000, 10_000];
/// Rounds per node in each point of the `work` series, over `PARALLEL` nodes.
pub const ROUNDS: [u64; 9] = [0, 2_500, 5_000, 7_500, 10_000, 12_500, 15_000, 17_500, 20_000];
/// Fields of the store in the store cases and outputs of the node in `cell`: lithia's sub-nodes.
pub const FIELDS: usize = 32;
/// Nodes reading each field in the store cases and each output in `cell`.
pub const READERS: u64 = 4;
/// Fields in each point of the `fields` series, one reader each; 62 is lithia's most sub-nodes.
pub const FIELD_COUNTS: [u64; 7] = [1, 2, 4, 8, 16, 32, 62];
/// Stores, each with its synchronizer, made and let go of per iteration in `write-loop`.
pub const STORES: u64 = 1_000;
/// Handle-less watchers of the hub in `hub-drop`.
pub const HUB: u64 = 10_000;
/// Children each run of the creator makes in `rerun-children`.
pub const CHILDREN: u64 = 10_000;
/// Sources bound to each other in `mesh-create`.
pub const MESH: u64 = 16;

/// One case: its name, what one iteration does, and the value it must observe after iteration `i`.
pub struct Case {
    pub name: &'static str,
    pub what: &'static str,
    pub expected: fn(u64) -> u64,
}

pub static CASES: [Case; 15] = [
    Case {
        name: "parallel",
        what: "Write a source, then read the 64 nodes that each do the same fixed CPU work on it (20 000 xorshift rounds). lithia runs them on its worker threads; the others run them on the reading thread.",
        expected: |i: u64| -> u64 { parallel_sum(i, PARALLEL, WORK) },
    },
    Case {
        name: "deep",
        what: "Write a source, then read the end of a chain of 100 nodes.",
        expected: |i: u64| -> u64 { i + DEEP },
    },
    Case {
        name: "broad",
        what: "Write a source, then read the 1 000 nodes that read it.",
        expected: |i: u64| -> u64 { (0..BROAD).map(|k: u64| i + k).sum() },
    },
    Case {
        name: "diamonds",
        what: "Write a source, then read the end of 10 diamonds in a row.",
        expected: |i: u64| -> u64 { (0..DIAMONDS).fold(i, |a: u64, _: u64| diamond(a)) },
    },
    Case {
        name: "tree",
        what: "Write one of 256 sources, then read the root of the binary tree that sums them.",
        expected: tree_sum,
    },
    Case {
        name: "avoidable",
        what: "Write a source whose reader keeps its value, then read the end of the 100 nodes below that reader.",
        expected: |_: u64| -> u64 { DEEP },
    },
    Case {
        name: "create",
        what: "Create a source and a chain of 1 000 nodes, read its end, and drop it all.",
        expected: |i: u64| -> u64 { i + CREATE },
    },
    Case {
        name: "store",
        what: "Write one of a store's 32 fields, a different one each time, then read the 128 nodes that each read one field (4 per field). Each library's own store: lithia's sub-nodes, Leptos's and Dioxus's stores indexed by field, Sycamore's selectors, Solid's store of an array.",
        expected: |i: u64| -> u64 { store_sum(i, FIELDS as u64, READERS) },
    },
    Case {
        name: "store-all",
        what: "Write all 32 fields of the store at once, then read the 128 nodes that each read one field.",
        expected: |i: u64| -> u64 { all_sum(i, FIELDS as u64, READERS) },
    },
    Case {
        name: "store-split",
        what: "As store, with a source for each of the 32 fields instead of one store.",
        expected: |i: u64| -> u64 { store_sum(i, FIELDS as u64, READERS) },
    },
    Case {
        name: "store-projections",
        what: "As store, with the 32 fields in one plain source and a node projecting each field, which the readers read.",
        expected: |i: u64| -> u64 { store_sum(i, FIELDS as u64, READERS) },
    },
    Case {
        name: "store-create",
        what: "Create a store of 32 fields and the 128 nodes that read them, read them all, and drop it all.",
        expected: |i: u64| -> u64 { all_sum(i, FIELDS as u64, READERS) },
    },
    Case {
        name: "cell",
        what: "Write a source, then read the 128 readers of a node computing 32 outputs from it, of which one changes per write. lithia's outputs are sub-nodes; the others project each output of a memo.",
        expected: |i: u64| -> u64 { cell_sum(i, FIELDS as u64, READERS) },
    },
    Case {
        name: "store-outputs",
        what: "As store, the store being a source node with 32 source outputs (lithia's spec §3.7), one written per iteration. The others run their store.",
        expected: |i: u64| -> u64 { store_sum(i, FIELDS as u64, READERS) },
    },
    Case {
        name: "cell-outputs",
        what: "As cell, the node computing the 32 outputs being a derived node with 32 derived outputs that it emits (lithia's spec §3.7), and for Solid a projection, its derived store. The others run their cell.",
        expected: |i: u64| -> u64 { cell_sum(i, FIELDS as u64, READERS) },
    },
];

/// lithia's own cases, which only its runner runs: lifetimes whose shapes the others' cases leave out.
pub static ENGINE_CASES: [Case; 5] = [
    Case {
        name: "write-loop",
        what: "Create 1 000 stores of three fields, each with a handle-less synchronizer reading its id: even ones write its name (a path), odd ones its name and, when it differs, its id (a loop); read the names, dispose the ids and drop the stores, which lets all of it go.",
        expected: |i: u64| -> u64 { (0..STORES).map(|k: u64| synced(i + k)).sum() },
    },
    Case {
        name: "hub-drop",
        what: "Create a hub and 10 000 handle-less watchers of it, let them run, and drop the hub, which lets them all go.",
        expected: |i: u64| -> u64 { HUB * i },
    },
    Case {
        name: "rerun-children",
        what: "Write the parent of a node whose every run creates 10 000 handle-less children, releasing the 10 000 of its last run, and let the new ones run.",
        expected: |_: u64| -> u64 { CHILDREN },
    },
    Case {
        name: "create-writer",
        what: "As create, with a store and its write-loop synchronizer alive elsewhere in the process.",
        expected: |i: u64| -> u64 { i + CREATE },
    },
    Case {
        name: "mesh-create",
        what: "Create 16 sources bound to each other by effects that write all the others through a captured Vec, write one, read them all, and drop it all.",
        expected: |i: u64| -> u64 { MESH * i },
    },
];

/// The name a `write-loop` synchronizer fetches for `id`.
pub fn synced(id: u64) -> u64 {
    id + 1
}

/// The reader in `avoidable`: a threshold no written value crosses, so its value stays 0.
pub fn cut(x: u64) -> u64 {
    u64::from(x > u64::MAX / 2)
}

/// The step of one diamond: `b = a + 1`, `c = 2a`, `d = b + c`.
pub fn diamond(a: u64) -> u64 {
    a.wrapping_add(1).wrapping_add(a.wrapping_mul(2))
}

/// `rounds` of CPU work no compiler can skip.
pub fn work(seed: u64, rounds: u64) -> u64 {
    let mut h: u64 = seed | 1;
    for _ in 0..rounds {
        h ^= h << 13;
        h ^= h >> 7;
        h ^= h << 17;
    }
    h
}

/// The source `tree` writes in iteration `i`.
pub fn tree_slot(i: u64) -> usize {
    (i % TREE) as usize
}

/// The tree's sum after iterations `1..=i`, each writing `i` to source `i % 256`.
pub fn tree_sum(i: u64) -> u64 {
    slots_sum(i, TREE)
}

/// The sum of `n` slots after iterations `1..=i`, each writing `i` to slot `i % n`.
pub fn slots_sum(i: u64, n: u64) -> u64 {
    (0..n)
        .map(|slot: u64| -> u64 {
            let back: u64 = (i + n - slot) % n;
            i.saturating_sub(back)
        })
        .sum()
}

/// The field iteration `i` writes in a store of `n` fields.
pub fn field_slot(i: u64, n: usize) -> usize {
    (i % n as u64) as usize
}

/// What `readers` nodes per field, the `r`-th reading `field + r`, sum to once iteration `i` wrote field `i % n`.
pub fn store_sum(i: u64, n: u64, readers: u64) -> u64 {
    readers * slots_sum(i, n) + n * readers * (readers - 1) / 2
}

/// The value of field `f` once iteration `i` wrote every field: `i + f`.
pub fn all_field(i: u64, f: usize) -> u64 {
    i + f as u64
}

/// What the readers sum to once iteration `i` wrote `i + f` to every field `f`.
pub fn all_sum(i: u64, n: u64, readers: u64) -> u64 {
    readers * (n * i + n * (n - 1) / 2) + n * readers * (readers - 1) / 2
}

/// Output `f` of `n` computed from `x`: `(x + n - f) / n`, so writing `i` changes only output `i % n`.
pub fn output(x: u64, n: usize, f: usize) -> u64 {
    (x + n as u64 - f as u64) / n as u64
}

/// What the readers of the `n` outputs sum to once the source holds `i`.
pub fn cell_sum(i: u64, n: u64, readers: u64) -> u64 {
    readers * (0..n).map(|f: u64| output(i, n as usize, f as usize)).sum::<u64>() + n * readers * (readers - 1) / 2
}

/// What reading `width` nodes that each do `rounds` of work on `i + k` sums to.
pub fn parallel_sum(i: u64, width: u64, rounds: u64) -> u64 {
    (0..width).fold(0, |s: u64, k: u64| s.wrapping_add(work(i + k, rounds)))
}

/// A line of runs: each point's x and the nodes and rounds it runs; a `fields` point has x fields.
pub struct Series {
    pub name: &'static str,
    pub what: &'static str,
    pub axis: &'static str,
    pub points: fn() -> Vec<(u64, u64, u64)>,
}

pub static SERIES: [Series; 3] = [
    Series {
        name: "width",
        what: "Write a source, then read the nodes that each do 20 000 xorshift rounds on it, for more and more nodes.",
        axis: "nodes",
        points: || -> Vec<(u64, u64, u64)> { WIDTHS.iter().map(|w: &u64| (*w, *w, WORK)).collect() },
    },
    Series {
        name: "work",
        what: "Write a source, then read the 64 nodes that each do that many xorshift rounds on it.",
        axis: "rounds of work per node",
        points: || -> Vec<(u64, u64, u64)> { ROUNDS.iter().map(|r: &u64| (*r, PARALLEL, *r)).collect() },
    },
    Series {
        name: "fields",
        what: "Write one of a store's fields, a different one each time, then read the nodes that each read one field, for stores of more and more fields.",
        axis: "fields",
        points: || -> Vec<(u64, u64, u64)> { FIELD_COUNTS.iter().map(|n: &u64| (*n, *n, 0)).collect() },
    },
];
