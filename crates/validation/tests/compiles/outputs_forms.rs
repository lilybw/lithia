// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// The forms of a node with outputs compile (spec §3.7).
use lithia::{DerivedHandle, SourceHandle, node};

#[derive(Clone, Debug, Default, PartialEq)]
struct Point {
    x: u32,
    y: u32,
}

async fn twice(v: u32) -> u32 {
    v * 2
}

#[lithia::main]
async fn main() {
    let n: SourceHandle<u32> = node!(1);
    let split = node!(|n| (low, high { init: 0u32, equals: |a: &u32, b: &u32| a == b }) {
        emit { low: *n.get() % 10 };
        emit { high: *n.get() / 10 };
    });
    let single = node!(|n| doubled { emit { doubled: *n.get() * 2 } });
    let started = node!(|n| tens: u32 { init: 7, no_equals } { emit { tens: *n.get() / 10 } });
    let point: DerivedHandle<Point> = node!(|n| (Point { x: *n.get(), y: 0 }));
    let source = node!((a: u32, b) {
        emit { a: 1, b: 2u32 };
    });
    let later = node!((x: u32) async {
        emit { x: twice(2).await };
    });
    let fields = node!(w: 2u32, h: 3u32, area: node!(|w, h| *w.get() * *h.get()));
    let low: DerivedHandle<u32> = node!(|split.low| *split.low.get());
    let renamed: DerivedHandle<u32> = node!(|split.high as tens| *tens.get());
    let moved: DerivedHandle<u32> = node!(move |split.high as tens| *tens.get() * 2);
    let named: DerivedHandle<u32> = node!(move |n as count| *count.get());
    let typed: DerivedHandle<u32> = node!(|n: SourceHandle<u32>| *n.get());
    let form = node!(pos: node!(x: 1u32, y: 2u32), title: "form");
    let deep: DerivedHandle<u32> = node!(|form.pos.x, form.pos.y as y| form.pos.x.get() + y.get());
    let _ = (named, typed, deep, started.tens.clone());
    let written: SourceHandle<u32> = source.a.clone();
    written.set(3);
    let _ = (single.doubled.clone(), point, later.x.clone(), fields.area.clone(), low, renamed, moved);
}
