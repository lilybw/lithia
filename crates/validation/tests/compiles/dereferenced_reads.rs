// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Case CI: a dependency's read is dereferenced in every body form and position, for a `Copy`
// value and for others, without warnings; a read already dereferenced, followed by a method, a
// field, an index or a call, or standing as a statement is left as it is, and `.clone()` keeps
// the `Ref` (spec §3.1).
#![deny(warnings)]
use lithia::{node, DerivedNode, Ref, SourceNode};

#[derive(Clone, Debug, Default, PartialEq)]
struct Point {
    x: u32,
    y: u32,
}

fn double(value: u32) -> u32 {
    value * 2
}

fn length(text: &str) -> usize {
    text.len()
}

#[lithia::main]
async fn main() {
    let count: SourceNode<u32> = node!(3u32);
    let flag: SourceNode<bool> = node!(true);
    let maybe: SourceNode<Option<u32>> = node!(Some(1u32));
    let stored: SourceNode<fn(u32) -> u32> = node!((double as fn(u32) -> u32));
    let name: SourceNode<String> = node!(String::from("lithia"));
    let items: SourceNode<Vec<String>> = node!(vec![String::from("a")]);
    let label: SourceNode<Option<String>> = node!(Some(String::from("b")));

    // A `Copy` value: each read is the value.
    let _numbers: DerivedNode<u32> = node!(|count, flag, maybe, stored| {
        let mut total: u32 = count.get() + 1 - count.get() * count.get() / 2 % 3;
        total += count.get();
        if count.get() == 3 && count.get() < 10 && !flag.get() || flag.get() {
            total += (0..count.get()).sum::<u32>() + (1..=count.get()).count() as u32;
        }
        total += match count.get() {
            0 => 0,
            n => double(n),
        };
        let mut seen: Vec<u32> = Vec::new();
        seen.push(count.get());
        let point: Point = Point { x: count.get(), y: u32::max(count.get(), 1) };
        let borrowed: &u32 = &count.get();
        let text: String = format!("{} {seen:?} {point:?} {borrowed} {x}", count.get(), x = count.get());
        let kept: Ref<u32> = count.get().clone();
        let shadowed: Vec<Ref<u32>> =
            std::slice::from_ref(count).iter().map(|count: &SourceNode<u32>| count.get()).collect();
        let parsed: Option<u32> = (|| Some(maybe.get()? + 1))();
        let listed: Vec<u32> = vec![count.get(); 2];
        assert!(count.get() > 0);
        total
            + *count.get()
            + (count.get())
            + count.get().pow(2)
            + stored.get()(1)
            + *kept
            + *shadowed[0]
            + text.len() as u32
            + parsed.unwrap_or(0)
            + listed[1]
    });

    // A value that is not `Copy`: a read is borrowed, compared, formatted or called on; `.clone()`
    // keeps the `Ref`.
    let _texts: DerivedNode<usize> = node!(|name, items, label| {
        let borrowed: &String = &name.get();
        let kept: Ref<String> = name.get().clone();
        let owned: String = String::clone(&name.get());
        let mut joined: String = String::new();
        joined += &name.get();
        let mut n: usize = length(&name.get()) + borrowed.len() + kept.len() + owned.len() + joined.len();
        if name.get() == "lithia" && name.get() <= name.get() {
            n += name.get().len() + items.get()[0].len() + items.get().iter().count();
        }
        for item in &items.get() {
            n += item.len();
        }
        if let Some(text) = &label.get() {
            n += text.len();
        }
        n += match &name.get() {
            text if text.is_empty() => 0,
            text => text.len(),
        };
        name.get();
        println!("{} {:?}", name.get(), items.get());
        assert_eq!(name.get(), "lithia");
        n
    });

    // Async, generator, output and sub-node bodies read the same way; a nested `node!` reads its own
    // dependencies, and a handle that is not one is left alone.
    let _fetched: DerivedNode<u32> = node!(async |count| {
        tokio::task::yield_now().await;
        count.get() + 1
    });
    let _ticks: DerivedNode<u32> = node!(|count| {
        for tick in 1..=count.get() {
            yield tick;
        }
    });
    let sums = node!(|count| (twice, square) {
        emit { twice: count.get() * 2, square: count.get() * count.get() };
    });
    let _later = node!(async |count| (next { init: 0 }) {
        tokio::task::yield_now().await;
        emit { next: count.get() + 1 };
    });
    let squared: DerivedNode<u32> = node!(|sums.square| sums.square.get() + 1);
    let renamed: DerivedNode<u32> = node!(|sums.twice as twice| twice.get() + 1);
    let rect = node!(w: 2u32, h: 3u32, area: node!(|w, h| w.get() * h.get()));
    let _source = node!((first) {
        let inner: DerivedNode<u32> = node!(|count| count.get() + 1);
        emit { first: *inner.get() };
    });
    let _selected: DerivedNode<u32> = node!(async |count| {
        tokio::select! {
            biased;
            _ = tokio::task::yield_now(), if count.get() > 0 => count.get(),
            else => 0,
        }
    });
    let _traced: DerivedNode<bool> = node!(|count| {
        tracing::info!(value = count.get(), shown = %count.get(), "count {}", count.get());
        matches!(count.get(), n if n > count.get() - 1)
    });

    lithia::flush().await;
    assert_eq!(*rect.area.get(), 6);
    assert_eq!(*squared.get(), 10);
    assert_eq!(*renamed.get(), 7);
}
