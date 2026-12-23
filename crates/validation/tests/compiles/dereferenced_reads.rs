// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

// Case CI: a dependency's read is dereferenced where a `Ref` cannot stand, in every body form, for
// `Copy` values and, in comparisons, for others without moving them; everywhere else it is the
// `Ref` it is outside `node!`, so code that compiles as plain Rust means the same (spec §3.1).
#![deny(warnings)]
use std::cell::Cell;
use std::ops::{Range, RangeFrom};

use lithia::{node, DerivedHandle, Ref, SourceHandle};

#[derive(Debug)]
struct Point {
    x: u32,
    y: Ref<u32>,
}

fn double(value: u32) -> u32 {
    value * 2
}

fn length(text: &str) -> usize {
    text.len()
}

fn kept(read: Ref<String>) -> usize {
    read.len()
}

#[lithia::main]
async fn main() {
    let count: SourceHandle<u32> = node!(3u32);
    let other: SourceHandle<u32> = node!(4u32);
    let delta: SourceHandle<i32> = node!(-2i32);
    let ratio: SourceHandle<f64> = node!(0.5f64);
    let flag: SourceHandle<bool> = node!(true);
    let maybe: SourceHandle<Option<u32>> = node!(Some(1u32));
    let stored: SourceHandle<fn(u32) -> u32> = node!((double as fn(u32) -> u32));
    let name: SourceHandle<String> = node!(String::from("lithia"));
    let items: SourceHandle<Vec<String>> = node!(vec![String::from("a")]);
    let label: SourceHandle<Option<String>> = node!(Some(String::from("b")));

    // Operators, a compound assignment's value, conditions, guards and a range's end beside a value:
    // a read of a `Copy` value is the value.
    let operators: DerivedHandle<u32> = node!(|count, other, delta, ratio, flag| {
        let mut total: u32 = count.get() + 1 - count.get() * other.get() / 2 % 3;
        total += count.get() & 1 | other.get() ^ 2 | count.get() << 1 >> other.get();
        total -= (count.get() as f64 * ratio.get()) as u32;
        total += (-delta.get() * 2) as u32;
        if count.get() == 3
            && count.get() != other.get()
            && count.get() < other.get()
            && count.get() <= 3
            && other.get() > 3
            && other.get() >= count.get()
            && (!flag.get() || flag.get())
        {
            total += 1;
        }
        if flag.get() {
            total += (0..count.get()).sum::<u32>() + (1..=count.get()).count() as u32;
        }
        while flag.get() {
            total += 1;
            break;
        }
        total += match total {
            n if flag.get() => n % 10,
            _ => 0,
        };
        total
    });

    // Comparisons take their operands by reference, so reads of values that are not `Copy` are
    // compared without moving them, and two reads compare their values as their `Ref`s would.
    let compared: DerivedHandle<bool> = node!(|name, items, label| {
        name.get() == "lithia"
            && name.get() != String::new()
            && name.get() <= name.get()
            && name.get() > String::from("a")
            && items.get() == items.get()
            && items.get() != Vec::<String>::new()
            && label.get() >= None
            && kept(name.get()) == 6
    });

    // Elsewhere a read is the `Ref`: bound, passed, pushed, kept in a field or a macro's value,
    // returned, matched on, borrowed or formatted, and a range of two reads or of one end holds them.
    let left: DerivedHandle<u32> = node!(|count, other, name, items, label, maybe, stored| {
        let read: Ref<u32> = count.get();
        let named: Ref<String> = name.get();
        let mut seen: Vec<Ref<u32>> = Vec::new();
        seen.push(count.get());
        let point: Point = Point { x: *count.get(), y: count.get() };
        let listed: Vec<Ref<u32>> = vec![count.get(); 2];
        let wrapped: Option<Ref<u32>> = Some(count.get());
        let tail: Ref<u32> = { count.get() };
        let span: Range<Ref<u32>> = count.get()..other.get();
        let from: RangeFrom<Ref<u32>> = count.get()..;
        let matched: Ref<u32> = match count.get() {
            value if *value > 2 => value,
            _ => other.get(),
        };
        let borrowed: &String = &name.get();
        let mut joined: String = String::new();
        joined += &name.get();
        let shown: String = format!("{} {:?} {point:?}", name.get(), items.get());
        let same: bool = Ref::ptr_eq(&count.get(), &read);
        let text: usize = match &*label.get() {
            Some(text) => text.len(),
            None => 0,
        };
        let parsed: Option<u32> = maybe.get().map(|value: u32| value + 1);
        let cells: [Cell<u32>; 1] = [Cell::new(1)];
        let shadowed: u32 = cells.iter().map(|count: &Cell<u32>| count.get() + 1).sum();
        // A read in a comparison is the value, which a `Ref` compares with on either side.
        let first: Ref<u32> = count.get();
        let equal: bool = first == count.get() && count.get() == first && first <= other.get() && read == first;
        let words: bool = named == name.get() && name.get() == named && named == "lithia" && "lithia" == named;
        let kept_items: Ref<Vec<String>> = items.get();
        let lists: bool = kept_items == items.get() && items.get() == kept_items && label.get() == Ref::clone(&label.get());
        let sizes: usize = length(&name.get()) + kept(name.get()) + borrowed.len() + named.len() + joined.len();
        *read * 2
            + point.x
            + *point.y
            + *seen[0]
            + *listed[1]
            + wrapped.map_or(0, |value: Ref<u32>| *value)
            + *tail
            + *span.start
            + *span.end
            + *from.start
            + *matched
            + *count.get()
            + count.get().pow(2)
            + stored.get()(1)
            + items.get()[0].len() as u32
            + (sizes + shown.len() + text) as u32
            + parsed.unwrap_or(0)
            + shadowed
            + u32::from(same && equal && words && lists)
    });

    // Async, generator, output and sub-node bodies read the same way; a nested `node!` reads its own
    // dependencies, and macros' arguments read as written.
    let _fetched: DerivedHandle<u32> = node!(async |count| {
        tokio::task::yield_now().await;
        count.get() + 1
    });
    let _ticks: DerivedHandle<u32> = node!(|count| {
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
    let squared: DerivedHandle<u32> = node!(|sums.square| sums.square.get() + 1);
    let renamed: DerivedHandle<u32> = node!(|sums.twice as twice| twice.get() + 1);
    let rect = node!(w: 2u32, h: 3u32, area: node!(|w, h| w.get() * h.get()));
    let _source = node!((first) {
        let inner: DerivedHandle<u32> = node!(|count| count.get() + 1);
        emit { first: *inner.get() };
    });
    let _selected: DerivedHandle<u32> = node!(async |count, flag| {
        tokio::select! {
            biased;
            _ = tokio::task::yield_now(), if flag.get() => count.get() + 1,
            else => 0,
        }
    });
    let traced: DerivedHandle<bool> = node!(|count, flag| {
        tracing::info!(value = count.get() + 1, shown = %count.get(), "count {}", count.get());
        assert!(count.get() > 0 && flag.get());
        matches!(*count.get(), n if n > count.get() - 1 && flag.get())
    });

    lithia::flush().await;
    assert_eq!(*operators.get(), 24);
    assert!(*compared.get());
    assert_eq!(*left.get(), 121);
    assert_eq!(*rect.area.get(), 6);
    assert_eq!(*squared.get(), 10);
    assert_eq!(*renamed.get(), 7);
    assert!(*traced.get());
}
