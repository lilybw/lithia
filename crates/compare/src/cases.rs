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

/// One case: its name, what one iteration does, and the value it must observe after iteration `i`.
pub struct Case {
    pub name: &'static str,
    pub what: &'static str,
    pub expected: fn(u64) -> u64,
}

pub static CASES: [Case; 7] = [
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
];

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
    (0..TREE)
        .map(|slot: u64| -> u64 {
            let back: u64 = (i + TREE - slot) % TREE;
            i.saturating_sub(back)
        })
        .sum()
}

/// What reading `width` nodes that each do `rounds` of work on `i + k` sums to.
pub fn parallel_sum(i: u64, width: u64, rounds: u64) -> u64 {
    (0..width).fold(0, |s: u64, k: u64| s.wrapping_add(work(i + k, rounds)))
}

/// A line of parallel runs: each point's x and the nodes and rounds it runs.
pub struct Series {
    pub name: &'static str,
    pub what: &'static str,
    pub axis: &'static str,
    pub points: fn() -> Vec<(u64, u64, u64)>,
}

pub static SERIES: [Series; 2] = [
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
];
