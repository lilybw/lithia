// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The value a function returns, its body's tail or a `return`, named by the function's return type: in a
//! function, a method or an associated function, a sub-graph or a leaf, and a field written as a `node!` named
//! by its outer and its field.

use lithia::{SourceNode, node};

lithia::types!();

/// One of two sub-graphs of one shape, by a `return` or the body's tail.
pub fn spot(wide: bool) -> Spot {
    if wide {
        return node!(pub w: u32 = 10, pub h: u32 = |w| *w.get() + 1);
    }
    node!(pub w: u32 = 1, pub h: u32 = |w| *w.get() + 1)
}

/// A leaf, by the body's tail.
pub fn tally(start: u32) -> Tally {
    node!(start as u64)
}

/// A type whose method and associated function return named types.
pub struct Shop;

impl Shop {
    /// A sub-graph, by a method's tail.
    pub fn shelf(&self) -> Shelf {
        node!(pub items: u8 = 3)
    }

    /// One of two leaves, by an associated function's `return` or its tail.
    pub fn open(now: bool) -> Open {
        if now {
            return node!(true);
        }
        node!(false)
    }
}

/// A body's value, or a panic once `n` is above zero.
fn fails(n: u32) -> u32 {
    assert!(n == 0, "returned-site-probe");
    n
}

/// A named sub-graph whose fields written as a `node!`, its own and its nested type's, fail once `n` is above zero.
pub fn probe(n: &SourceNode<u32>) -> Probe {
    let n: SourceNode<u32> = n.clone();
    node!(pub x: u32 = node!(|n| fails(*n.get())), pub size: node!(pub w: u32 = node!(|n| fails(*n.get()))))
}
