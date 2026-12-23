// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Typed outputs and fields hold the types they spell, and sub-nodes take a visibility, private
//! by default and readable in the module of their `node!` (spec §3.7).
#![deny(warnings)]

use lithia::{DerivedHandle, SourceHandle, node};

pub mod shapes {
    use lithia::{Accessor, DerivedHandle, SourceHandle, node};

    /// Fields of each visibility, each readable here; `hidden` is never read but by the sub-graph.
    pub fn area() -> u64 {
        let rect = node!(
            pub w: u64 = 2,
            pub(crate) h: 3u64,
            pub(super) depth: u64 = 1,
            pub(in crate::shapes) scale: u8 = 1,
            hidden: u32 = 0,
            area: u64 = |w, h| *w.get() * *h.get(),
            view: u64 = w.accessor(),
            inner: () = node!(b: 5u8),
            pending: u32 = async { 7 },
        );
        let w: &SourceHandle<u64> = &rect.w;
        let area: &DerivedHandle<u64> = &rect.area;
        let view: &Accessor<u64> = &rect.view;
        let b: &SourceHandle<u8> = &rect.inner.b;
        let pending: &SourceHandle<u32> = &rect.pending;
        let _ = (w, view, b, pending, rect.depth.clone(), rect.scale.clone());
        *area.get()
    }
}

#[lithia::main]
async fn main() {
    let n: SourceHandle<u32> = node!(12);
    let split = node!(|n| (pub low: u32 { init: 0 }, high: u32, pub(crate) mid) {
        emit { low: *n.get() % 10, high: *n.get() / 10, mid: 1u8 };
    });
    let low: &DerivedHandle<u32> = &split.low;
    let mid: &DerivedHandle<u8> = &split.mid;
    let source = node!((pub x: u32 { init: 0 }, y: f32, z) {
        emit { x: 1, y: 2.0, z: "z" };
    });
    let y: &SourceHandle<f32> = &source.y;
    let later = node!((pub level: u64 { init: 0 }) async {
        emit { level: 2 };
    });
    let next = node!(|n| pub next: u64 { emit { next: u64::from(*n.get()) + 1 } });
    let typed = node!(|n| doubled: u32 { emit { doubled: *n.get() * 2 } });
    let bare = node!(|n| pub(crate) plain { emit { plain: *n.get() } });
    let level: &SourceHandle<u64> = &later.level;
    let next: &DerivedHandle<u64> = &next.next;
    let doubled: &DerivedHandle<u32> = &typed.doubled;
    let plain: &DerivedHandle<u32> = &bare.plain;
    let _ = (low, mid, &split.high, y, &source.x, &source.z, level, next, doubled, plain, shapes::area());
}
