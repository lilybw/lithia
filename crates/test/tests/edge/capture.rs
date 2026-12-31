// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Automatic capture in real code: `self`, format strings, generics and `move` (spec §4.2).

use std::sync::Arc;

use lithia::{DerivedHandle, NodeValue, SourceHandle, node};

/// A tag before a format string, as a logging macro of a crate's own takes them.
macro_rules! tagged {
    ($tag:expr, $($format:tt)*) => {
        format!("{}: {}", $tag, format_args!($($format)*))
    };
}

#[derive(Clone, Debug)]
struct Scaler {
    factor: u32,
}

impl Scaler {
    fn scale(&self, n: &SourceHandle<u32>) -> DerivedHandle<u32> {
        let n: SourceHandle<u32> = n.clone();
        node!(|n| *n.get() * self.factor)
    }

    /// `self` inline in a format string, beside a nested item and a `use` that have their own `self`.
    fn describe(&self, n: &SourceHandle<u32>) -> DerivedHandle<String> {
        let n: SourceHandle<u32> = n.clone();
        node!(|n| {
            use std::fmt::{self, Write as _};
            struct Twice(u32);
            impl fmt::Display for Twice {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    write!(f, "{}", self.0 * 2)
                }
            }
            let mut out: String = format!("{self:?}");
            let _ = write!(out, " {}", Twice(*n.get()));
            out
        })
    }

    /// `self` inline in a string a macro lithia does not know reads, and in a formatting macro's in another's.
    #[allow(clippy::format_in_format_args)] // The nesting is what is tested.
    fn tag(&self, n: &SourceHandle<u32>) -> DerivedHandle<String> {
        let n: SourceHandle<u32> = n.clone();
        node!(|n| tagged!(*n.get(), "{self:?}") + &format!(", {}", format!("{self:?}")))
    }

    fn scale_later(&self, n: &SourceHandle<u32>) -> DerivedHandle<u32> {
        let n: SourceHandle<u32> = n.clone();
        node!(async |n| {
            tokio::task::yield_now().await;
            *n.get() * self.factor
        })
    }
}

#[lithia::test]
async fn self_in_a_format_string_is_the_clone_and_nested_items_keep_theirs() {
    let n: SourceHandle<u32> = node!(2);
    let described: DerivedHandle<String> = Scaler { factor: 10 }.describe(&n);
    lithia::testing::settled(&n).await;
    assert_eq!(*described.get(), "Scaler { factor: 10 } 4");
}

#[lithia::test]
async fn self_is_renamed_in_every_string_it_is_captured_from() {
    let n: SourceHandle<u32> = node!(7);
    let tag: DerivedHandle<String> = Scaler { factor: 3 }.tag(&n);
    lithia::flush().await;
    assert_eq!(*tag.get(), "7: Scaler { factor: 3 }, Scaler { factor: 3 }");
}

#[lithia::test]
async fn self_is_captured_as_a_clone() {
    let n: SourceHandle<u32> = node!(2);
    let scaler: Scaler = Scaler { factor: 10 };
    let now: DerivedHandle<u32> = scaler.scale(&n);
    let later: DerivedHandle<u32> = scaler.scale_later(&n);
    let _done_with: Scaler = scaler; // the nodes hold their own clones
    lithia::testing::settled(&n).await;
    assert_eq!((*now.get(), *later.get()), (20, 20));
}

#[lithia::test]
async fn inline_format_arguments_are_captured() {
    let n: SourceHandle<u32> = node!(3);
    let prefix: String = "n".to_string();
    let label: DerivedHandle<String> = node!(|n| format!("{prefix}={value}", value = n.get()));
    let width: usize = 4;
    let padded: DerivedHandle<String> = node!(|n| format!("{:>width$}", n.get()));
    lithia::flush().await;
    assert_eq!(label.get().as_str(), "n=3");
    assert_eq!(padded.get().as_str(), "   3");
    assert_eq!(prefix, "n", "the outer value stays usable");
}

fn store<K: NodeValue>(value: K) -> SourceHandle<K> {
    node!(value)
}

fn mapped<K: NodeValue + Clone + Default, F: Fn(&K) -> K + Send + Sync + Clone + 'static>(
    input: &SourceHandle<K>,
    f: F,
) -> DerivedHandle<K> {
    let input: SourceHandle<K> = input.clone();
    node!(|input| f(&input.get()))
}

#[lithia::test]
async fn effect_works_in_generic_functions() {
    let n: SourceHandle<u32> = store(5u32);
    let plus_one: DerivedHandle<u32> = mapped(&n, |v: &u32| v + 1);
    lithia::flush().await;
    assert_eq!(*plus_one.get(), 6);
}

#[lithia::test]
async fn every_body_sees_its_captures_by_reference() {
    let n: SourceHandle<u32> = node!(1);
    let offset: u32 = 10;
    let sync_body: DerivedHandle<u32> = node!(|n| {
        let seen: &u32 = offset;
        *n.get() + *seen
    });
    let moved_n: SourceHandle<u32> = n.clone();
    let sync_move: DerivedHandle<u32> = node!(move |moved_n| {
        let seen: &u32 = offset;
        *moved_n.get() + *seen
    });
    let async_body: DerivedHandle<u32> = node!(async |n| {
        let seen: &u32 = offset;
        *n.get() + *seen
    });
    let emitted = node!(|n| out {
        let seen: &u32 = offset;
        emit { out: *n.get() + *seen };
    });
    let block: SourceHandle<u32> = node!(async {
        let seen: &u32 = offset;
        *seen
    });
    let moved_block: SourceHandle<u32> = node!(async move {
        let owned: u32 = offset; // a block that runs once owns what it moved in
        owned
    });
    lithia::testing::settled(&n).await; // every derived node here hangs off `n`
    lithia::testing::settled(&block).await;
    lithia::testing::settled(&moved_block).await;
    let values: [u32; 6] =
        [*sync_body.get(), *sync_move.get(), *async_body.get(), *emitted.out.get(), *block.get(), *moved_block.get()];
    assert_eq!(values, [11, 11, 11, 11, 10, 10]);
}

#[lithia::test]
async fn move_closures_see_moved_values_by_reference() {
    let n: SourceHandle<u32> = node!(4);
    let offset: Arc<u32> = Arc::new(100);
    let moved: DerivedHandle<u32> = node!(move |n| *n.get() + **offset);
    lithia::flush().await;
    assert_eq!(*moved.get(), 104);
}

#[lithia::test]
async fn shadowing_and_closures_inside_bodies_are_not_captured() {
    let n: SourceHandle<u32> = node!(2);
    let total: DerivedHandle<u32> = node!(|n| {
        let n_value: u32 = *n.get();
        let add = |x: u32, y: u32| x + y;
        let items: Vec<u32> = (1..=n_value).collect();
        items.iter().fold(0, |acc: u32, item: &u32| add(acc, *item))
    });
    lithia::flush().await;
    assert_eq!(*total.get(), 3);
}

#[lithia::test]
async fn options_accept_bare_constants_and_paths() {
    let n: SourceHandle<i32> = node!(1, { disposed: lithia::disposed::MASK });
    let m: SourceHandle<i32> = node!(1, { disposed: PEND, equals: |a: &i32, b: &i32| a == b });
    lithia::dispose(&n);
    lithia::dispose(&m);
    assert_eq!((*n.get(), *m.get()), (1, 1));
}

const _LIMIT: u32 = 7;

#[lithia::test]
async fn bodies_with_constants_use_items_and_statement_macros_compile() {
    let n: SourceHandle<u32> = node!(9);
    let limited: DerivedHandle<u32> = node!(|n| (*n.get()).min(_LIMIT));
    let circle: DerivedHandle<f64> = node!(|n| {
        use std::f64::consts::PI as pi;
        f64::from(*n.get()) * pi
    });
    let pinned: DerivedHandle<u32> = node!(async |n| {
        let value: u32 = *n.get();
        tokio::pin! {
            let next = std::future::ready(value + 1);
        }
        next.await
    });
    let checked: DerivedHandle<u32> = node!(|n| {
        assert_ne!(n.get().to_string(), "{name}");
        tracing::trace!(value = %n.get(), seen = ?n.get(), "{} seen", n.get());
        *n.get()
    });
    lithia::testing::settled(&n).await;
    assert_eq!(*limited.get(), 7);
    assert!((*circle.get() - 9.0 * std::f64::consts::PI).abs() < 1e-9);
    assert_eq!((*pinned.get(), *checked.get()), (10, 9));
}

#[lithia::test]
async fn a_write_inside_a_match_guard_is_a_writer_edge() {
    let seen: SourceHandle<u32> = node!(0);
    let a: SourceHandle<u32> = node!(1);
    let x: SourceHandle<u32> = node!(0);
    // The only write of `x` sits in a `matches!` guard; the edge keeps `x`'s watcher alive.
    node!(|a| {
        let _ = matches!(Some(*a.get()), Some(v) if { x.set(v * 10); true });
    });
    node!(|x| seen.set(*x.get()));
    lithia::flush().await;
    assert_eq!(*seen.get(), 10);
    drop(x);
    a.set(2);
    lithia::flush().await;
    assert_eq!(*seen.get(), 20);
}

/// A body passed through a `macro_rules!` macro: its captures resolve as they do written out, though the
/// macro's own tokens and the caller's have different hygiene.
macro_rules! derived_from {
    ($n:ident => { $($body:tt)* }) => {
        node!(|$n| { $($body)* })
    };
}

#[lithia::test]
async fn a_body_passed_through_a_macro_captures_as_written_out() {
    let n: SourceHandle<u32> = node!(2);
    let factor: u32 = 10;
    let value: DerivedHandle<u32> = derived_from!(n => {
        *n.get() * factor + 1
    });
    lithia::testing::settled(&n).await;
    assert_eq!(*value.get(), 21);
}

/// A body that depends on one field and writes another classifies each by its own uses, as a capture does: it writes
/// `name` alone, so the watcher of `id`, a node of its own, lives no longer than `id` can change (spec §4.2).
#[lithia::test]
async fn a_dependency_on_a_field_path_writes_only_the_fields_the_body_writes() {
    let other: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let user = node!(id: node!(1u32), name: node!(0u32));
    node!(|user.id, other| {
        let _ = other.get();
        user.name.set(*user.id.get() + 1);
    });
    node!(|user.id| {
        let _ = user.id.get();
    });
    lithia::flush().await;
    assert_eq!(*user.name.get(), 2);
    let watcher_and_store: usize = lithia::testing::live_nodes().await - base;
    drop(user);
    // The synchronizer, which `other` keeps, still holds the fields it captured; the watcher of `id`,
    // which nothing can change now, is let go and freed.
    assert_eq!(lithia::testing::live_nodes().await, base + watcher_and_store - 1);
}

/// A body that reads the handle a `macro_rules!` expression names, and depends on `other`.
macro_rules! reading_in_a_body {
    ($count:expr, $other:ident) => {
        node!(|$other| {
            let _ = $other.get();
            let _ = $count.get();
        })
    };
}

/// A read of a `macro_rules!` expression is a read: the body writes `count` nowhere, so `count`'s watcher lives no
/// longer than `count` can change (spec §4.2).
#[lithia::test]
async fn a_read_of_a_macro_rules_expression_is_no_writer_edge() {
    let other: SourceHandle<u32> = node!(0);
    let base: usize = lithia::testing::live_nodes().await;
    let count: SourceHandle<u32> = node!(1);
    reading_in_a_body!(count, other);
    node!(|count| {
        let _ = count.get();
    });
    lithia::flush().await;
    let body_and_store: usize = lithia::testing::live_nodes().await - base;
    drop(count);
    // The body, which `other` keeps, still holds `count`; its watcher, which nothing can change now, is freed.
    assert_eq!(lithia::testing::live_nodes().await, base + body_and_store - 1);
}

/// The block its statements make, as a macro that binds names of its own expands to.
macro_rules! block_of {
    ($($statement:tt)*) => {{ $($statement)* }};
}

/// A `let` in a macro's arguments binds inside them alone: the `factor` read after it is the outer handle, which the
/// body captures (spec §4.2). Its `let` has no type, as `syn` reads no typed `let` as an expression.
#[lithia::test]
async fn a_name_bound_in_a_macros_arguments_hides_no_capture_after_it() {
    let seed: SourceHandle<u32> = node!(1);
    let factor: SourceHandle<u32> = node!(10);
    let sum: DerivedHandle<u32> = node!(|seed| {
        let own: u32 = block_of!(let factor = *seed.get(); factor + 1);
        own + *factor.get()
    });
    lithia::testing::settled(&sum).await;
    assert_eq!(*sum.get(), 12);
    factor.set(20);
    seed.set(2);
    lithia::testing::settled(&sum).await;
    assert_eq!(*sum.get(), 23);
}

/// A node of fields inside a body: its fields name the fields before them, which the body does not
/// capture from outside (spec §3.7, §4.2).
#[lithia::test]
async fn a_node_of_fields_in_a_body_sees_its_own_fields() {
    let n: SourceHandle<u32> = node!(3);
    let outer: DerivedHandle<u32> = node!(|n| {
        let rect = node!(w: *n.get(), h: 2u32, area: |w, h| *w.get() * *h.get());
        *rect.w.get() * 2
    });
    lithia::testing::settled(&outer).await;
    assert_eq!(*outer.get(), 6);
}

/// A macro that formats nothing keeps its strings as written: `{unit}` in one names no handle, and `{self}` stays
/// (spec §4.2).
#[lithia::test]
async fn a_macro_that_formats_nothing_keeps_its_strings() {
    #[derive(Clone)]
    struct Sheet(u32);
    impl Sheet {
        fn header(&self, n: &SourceHandle<u32>) -> DerivedHandle<String> {
            node!(|n| format!("{}{}{}", vec!["{unit}"][0], concat!("{self}", ":"), *n.get() * self.0))
        }
    }
    let n: SourceHandle<u32> = node!(2);
    let header: DerivedHandle<String> = Sheet(3).header(&n);
    lithia::testing::settled(&header).await;
    assert_eq!(*header.get(), "{unit}{self}:6");
}

/// A body that only reads its parents by their paths holds none of them, `move` or not (spec §4.2, §7.4).
#[lithia::test]
async fn a_body_that_only_reads_by_field_paths_is_let_go_with_its_parents() {
    type Make = fn() -> Box<dyn std::any::Any>;
    let forms: [(&str, Make); 5] = [
        ("move |s.x|", || {
            let s = node!((x: u32 { init: 1 }, y: u32 { init: 2 }) {});
            let sum: DerivedHandle<u32> = node!(move |s.x| *s.x.get());
            Box::new(sum)
        }),
        ("move |s|, fields", || {
            let s = node!(x: 1u32, y: 2u32);
            let sum: DerivedHandle<u32> = node!(move |s| *s.x.get() + *s.y.get());
            Box::new(sum)
        }),
        ("move |s.x|, writes y", || {
            let s = node!(x: 1u32, y: 2u32);
            let sum: DerivedHandle<()> = node!(move |s.x| s.y.set(*s.x.get()));
            Box::new(sum)
        }),
        ("|host|, its value and an output", || {
            let host = node!((y: u32 { init: 1 }) { 10u32 });
            let sum: DerivedHandle<u32> = node!(|host| *host.node.get() + *host.y.get());
            Box::new((host, sum))
        }),
        ("move |host|, its value and an output", || {
            let host = node!((y: u32 { init: 1 }) { 10u32 });
            let sum: DerivedHandle<u32> = node!(move |host| *host.node.get() + *host.y.get());
            Box::new(sum)
        }),
    ];
    for (form, make) in forms {
        let base: usize = lithia::testing::live_nodes().await;
        let held: Box<dyn std::any::Any> = make();
        lithia::flush().await;
        drop(held);
        assert_eq!(lithia::testing::live_nodes().await, base, "{form}");
    }
}
