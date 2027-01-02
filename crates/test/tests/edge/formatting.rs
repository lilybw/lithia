// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! How handles format: `Display` through the value, as `try_get` reads it, and `Debug` through the node
//! (spec §3.3, §10.5).

use lithia::{Accessor, DerivedHandle, DisposedError, SourceHandle, node};

#[lithia::test]
async fn each_handle_that_reads_displays_its_value() {
    let count: SourceHandle<u32> = node!(3);
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    let reader: Accessor<u32> = count.accessor();
    lithia::flush().await;
    assert_eq!(format!("{count} {doubled} {reader}"), "3 6 3");
    count.set(4);
    lithia::flush().await;
    assert_eq!(count.to_string(), "4");
    assert_eq!(doubled.to_string(), "8");
    assert_eq!(reader.to_string(), "4");
    let derived_reader: Accessor<u32> = doubled.accessor();
    assert_eq!(derived_reader.to_string(), "8");
}

#[lithia::test]
async fn a_value_that_is_not_copy_displays_the_same() {
    let name: SourceHandle<String> = node!("ada".to_string());
    let shout: DerivedHandle<String> = node!(|name| name.get().to_uppercase());
    let reader: Accessor<String> = name.accessor();
    lithia::flush().await;
    assert_eq!(format!("{name} {shout} {reader}"), "ada ADA ada");
    name.set("grace".to_string());
    lithia::flush().await;
    assert_eq!(format!("{name} {shout} {reader}"), "grace GRACE grace");
}

#[lithia::test]
async fn the_formatter_reaches_the_value() {
    let price: SourceHandle<f64> = node!(2.5);
    let name: SourceHandle<String> = node!("ada".to_string());
    assert_eq!(format!("[{price:>6.2}] [{name:<5}] [{name:^7}]"), "[  2.50] [ada  ] [  ada  ]");
}

#[lithia::test]
async fn a_body_displays_its_dependency_inline() {
    let count: SourceHandle<u32> = node!(3);
    let label: DerivedHandle<String> = node!(|count| format!("count={count}"));
    lithia::flush().await;
    assert_eq!(label.get().as_str(), "count=3");
    count.set(5);
    lithia::flush().await;
    assert_eq!(label.get().as_str(), "count=5");
}

#[lithia::test]
async fn a_sub_graph_and_its_sub_nodes_display_their_values() {
    let count: SourceHandle<u32> = node!(3);
    let derived = node!(|count| (plus) {
        emit { plus: *count.get() + 1 };
        format!("n{}", count.get())
    });
    let source = node!((low: u32) {
        emit { low: 7 };
        5u32
    });
    lithia::flush().await;
    assert_eq!(format!("{derived} {} {source} {}", derived.plus, source.low), "n3 4 5 7");
    source.node.set(6);
    source.low.set(8);
    assert_eq!(format!("{source} {}", source.low), "6 8");
}

#[lithia::test]
async fn a_ghost_that_fails_reads_displays_the_error_without_panicking() {
    let count: SourceHandle<u32> = node!(3);
    let name: SourceHandle<String> = node!("ada".to_string());
    let doubled: DerivedHandle<u32> = node!(|count| *count.get() * 2);
    let reader: Accessor<String> = name.accessor();
    let derived = node!(|count| (plus) {
        emit { plus: *count.get() + 1 };
        *count.get()
    });
    lithia::flush().await;
    lithia::dispose(&derived);
    lithia::dispose(&doubled);
    lithia::dispose(&count);
    lithia::dispose(&name);
    let disposed: String = DisposedError.to_string();
    assert_eq!(disposed, "the node was disposed or has ended");
    assert_eq!(count.to_string(), disposed);
    assert_eq!(name.to_string(), disposed);
    assert_eq!(doubled.to_string(), disposed);
    assert_eq!(reader.to_string(), disposed);
    assert_eq!(derived.to_string(), disposed);
    assert_eq!(derived.plus.to_string(), "4", "an output outlives its host-node");
}

#[lithia::test]
async fn a_masked_ghost_displays_its_last_value() {
    let count: SourceHandle<u32> = node!(3, { disposed: MASK });
    let name: SourceHandle<String> = node!("ada".to_string(), { disposed: PEND });
    lithia::dispose(&count);
    lithia::dispose(&name);
    assert_eq!(format!("{count} {name}"), "3 ada");
}

#[lithia::test]
async fn debug_still_prints_the_node_not_its_value() {
    let name: SourceHandle<String> = node!("value-probe-5521".to_string());
    let shout: DerivedHandle<String> = node!(|name| name.get().to_uppercase());
    lithia::flush().await;
    let handles: [(String, &str); 4] = [
        (format!("{name:?}"), "SourceHandle { id: "),
        (format!("{shout:?}"), "DerivedHandle { id: "),
        (format!("{:?}", name.accessor()), "Accessor { id: "),
        (format!("{:?}", name.setter()), "Setter { id: "),
    ];
    for (debug, start) in &handles {
        assert!(debug.starts_with(start), "{debug}");
        assert!(debug.contains("site: ") && debug.contains("formatting.rs:"), "{debug}");
        assert!(!debug.contains("value-probe-5521"), "Debug prints no value: {debug}");
    }
    for (debug, _) in &handles[..3] {
        assert!(debug.contains("creator: ") && debug.contains("state: Ready"), "{debug}");
    }
    assert_ne!(format!("{name:?}"), name.to_string());
    // The node a handle holds prints as the node, too.
    let inner: String = format!("{:?}", name.node);
    assert!(inner.starts_with("NodeOf { id: ") && inner.contains("state: Ready"), "{inner}");
}
