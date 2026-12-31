// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Snapshots of `node!`'s expansions, one per body form, in `snapshots/`; a change to an
//! expansion shows in review. `LITHIA_SNAPSHOTS=overwrite cargo test -p lithia-macro` rewrites them.

use std::fmt::Write as _;
use std::path::PathBuf;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

const CASES: &[(&str, &str)] = &[
    ("source", "0"),
    ("source_options", "0, { equals: |a: &u32, b: &u32| a == b, disposed: MASK }"),
    ("source_no_equals", "0, { no_equals }"),
    ("source_keyed", "row.clone(), { key: row.id }"),
    ("source_named", "fetch_user"),
    ("source_awaited", "fetch(7), { init: User::guest() }"),
    ("source_parenthesized", "(handler)"),
    ("async_source", "async { lookup().await }"),
    ("async_source_move", "async move { tx.send(1) }"),
    ("derived", "|n| *n.get() + offset"),
    ("derived_name", "|n| compute"),
    ("derived_typed_future", "|n| -> String { load(*n.get()) }"),
    ("derived_reads", "|n, b.c| n.get() + b.c.get().len() + offset"),
    ("derived_paths", "|n| self.total.set(*n.get() + self.base)"),
    ("derived_move", "move |n| tx.send(*n.get())"),
    ("derived_async", "async |n| { tokio::task::yield_now().await; *n.get() }"),
    // A loop around `select!` that its arms leave by `break`, `return` or `?` is no loop that never completes, so
    // its output is not typed `()` (spec §4.2).
    (
        "derived_async_select_break",
        "async |n| loop { tokio::select! { v = rx.recv() => break v.unwrap_or(0u32), _ = tick.tick() => {} } }",
    ),
    (
        "derived_async_select_return",
        "async |n| loop { tokio::select! { v = rx.recv() => return *n.get() + v, else => {} } }",
    ),
    ("derived_async_select_try", "async |n| loop { tokio::select! { v = fetch(*n.get()) => { v?; }, else => {} } }"),
    // A body that awaits is async, an `.await` in `select!`'s arms or the macro itself too, and one that is an async
    // block; a nested closure's await is its own, so the value's type decides, as for a body whose value is a future,
    // unless the body is in parentheses (spec §3.1).
    ("derived_awaits", "|n| fetch(*n.get()).await"),
    ("derived_awaits_in_select", "|n| tokio::select! { v = rx.recv() => v.unwrap_or(*n.get()), _ = tick.tick() => 0 }"),
    ("derived_async_block", "|n| async move { *n.get() + 1 }"),
    ("derived_nested_await", "|n| { let later = async |x: u32| fetch(x).await; later(*n.get()) }"),
    ("derived_returns_future", "|n| fetch(*n.get())"),
    ("derived_parenthesized_future", "|n| (fetch(*n.get()))"),
    ("derived_keyed", "|n| *n.get() * factor, { key: id }"),
    ("derived_options", "|n| *n.get(), { batches: WHOLE, resilience: NONE }"),
    ("outputs_typed", "|n| (pub low: u32 { init: 0 }, high) { emit { low: *n.get() % 10, high: *n.get() / 10 } }"),
    ("fields_typed", "pub w: u64 = 2, h: 3u64, pub(crate) area: |w, h| *w.get() * *h.get()"),
    ("outputs_host_typed", "|n| -> u64 (low) { emit { low: *n.get() % 10 }; u64::from(*n.get()) }"),
    // A body that emits its node's own value itself: its emits, and what it returns, say how its runs end (spec §3.6).
    ("node_emit", "|n| { if n.get() > 3 { emit { node: *n.get() } } }"),
    ("node_emit_and_value", "|n| (low) { emit { node: 1, low: 2u32 }; doubled(*n.get()) }"),
    ("node_emit_async", "async |n| -> u64 { emit { node: 1 }; u64::from(*n.get()) }"),
    ("node_emit_source", "async move { while let Some(x) = rx.recv().await { emit { node: x } } }"),
    ("node_emit_in_select", "async |n| { tokio::select! { v = next(&n) => emit { node: v }, else => {} } }"),
    ("node_emit_source_block", "{ if c { emit { node: 1u32 } } }"),
    ("node_emit_source_keyed", "{ emit { node: size * 2 } }, { key: id }"),
    ("node_emit_source_host", "(low) { if c { emit { node: 1u32 } } emit { low: 1u32 } }, { init: 7 }"),
    ("outputs_host_typed_async", "async |n| -> u64 (low) { emit { low: *n.get() % 10 }; u64::from(*n.get()) }"),
];

/// Sites a `let` names, `let pos: Pos = node!(…)`, whose sub-graphs are built as the type `types!()` defines.
const NAMED: &[(&str, &str)] = &[
    ("named_fields", "pub x: u32 = start, y: u32 = |x| *x.get() * 2, size: node!(pub w: u32 = 3, { disposed: MASK })"),
    ("named_outputs", "|n| -> u64 (pub coins: u32) { emit { coins: *n.get() }; u64::from(*n.get()) }"),
    ("named_source_outputs", "(pub low: u32) { emit { low: 1 } }"),
];

/// Sites whose crate depends on linbo, which the feature `schema` builds: its schema goes on a named type's values,
/// so their local structs, which stand for no values, carry none of it.
const ECOSYSTEM: &[(&str, &str)] = &[("fields_ecosystem", "pub w: u64 = 2, h: 3u64")];

/// The attributes the snapshot's `types!(…)` is given.
const GIVEN: &str = "#[allow(missing_docs)], Dto: #[derive(Clone, PartialEq, Debug)], Accessor: #[derive(Debug)]";

/// A file with a `types!()` call and the sub-graphs and leaves it names, for the snapshot of what it defines, in a
/// crate that depends on linbo as `ECOSYSTEM`'s does.
const TYPES: &str = r#"
lithia::types!(#[allow(missing_docs)], Dto: #[derive(Clone, PartialEq, Debug)], Accessor: #[derive(Debug)]);

fn make(start: u32) -> Pos {
    let pos: Pos = node!(
        pub x: u32 = start,
        y: u32 = |x| *x.get() * 2,
        size: node!(pub w: u32 = 3, inner: node!(d: u8 = 1)),
        label: |x| -> Label (upper: String) { emit { upper: String::new() }; Label }
    );
    pos
}

fn till(n: &SourceHandle<u32>) -> Till {
    let till: Till = node!(|n| -> u64 (pub coins: u32) { emit { coins: *n.get() }; u64::from(*n.get()) });
    till
}

fn count(start: u32) -> Count {
    let count: Count = node!(start as u64);
    let doubled: Doubled = node!(|count| -> u64 { *count.get() * 2 });
    let seen: Seen = node!(count.accessor());
    count
}
"#;

/// Compares `text` with the snapshot `name`, or writes it there when `overwrite`; false if they differ.
pub(crate) fn matches(name: &str, text: &str, overwrite: bool) -> bool {
    let path: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("snapshots").join(format!("{name}.rs.txt"));
    if overwrite {
        std::fs::write(&path, text).expect("the snapshot is written");
        return true;
    }
    std::fs::read_to_string(&path).ok().as_deref() == Some(text)
}

#[test]
fn expansions_match_their_snapshots() {
    let overwrite: bool = std::env::var("LITHIA_SNAPSHOTS").is_ok_and(|mode: String| mode == "overwrite");
    let mut stale: Vec<&str> = Vec::new();
    type Naming = crate::node::NameOf;
    type Ecosystem = crate::node::EcosystemAttributesFn;
    let (fixed, named, none, schema): (Naming, Naming, Ecosystem, Ecosystem) = (
        crate::tests::fixed_naming,
        crate::tests::named_naming,
        crate::tests::no_ecosystem,
        crate::tests::schema_ecosystem,
    );
    let mut cases: Vec<(&(&str, &str), Naming, Ecosystem)> =
        CASES.iter().map(|case: &(&str, &str)| (case, fixed, none)).collect();
    cases.extend(NAMED.iter().map(|case: &(&str, &str)| (case, named, none)));
    cases.extend(ECOSYSTEM.iter().map(|case: &(&str, &str)| (case, fixed, schema)));
    for ((name, input), naming, ecosystem) in cases {
        let parsed: crate::node::NodeInput = syn::parse_str(input).expect("a snapshot case parses");
        let expansion: String =
            pretty(crate::node::expand(parsed, naming, ecosystem).expect("a snapshot case expands"));
        if !matches(name, &format!("// node!({input})\n\n{expansion}"), overwrite) {
            stale.push(name);
        }
    }
    let sites: lithia_parsing::site::FileSites =
        lithia_parsing::site::FileSites::parse_file(TYPES, "src/shapes.rs").expect("the file parses");
    let at: usize = TYPES.lines().position(|line: &str| line.contains("types!")).expect("a types!() call") + 1;
    let (mut attributes, refused): (crate::carried::CarriedAttributes, TokenStream) =
        crate::carried::given(GIVEN.parse::<TokenStream>().expect("attributes"));
    assert!(refused.is_empty(), "{refused}");
    attributes.extend(&crate::carried::ecosystem(&crate::tests::schema_attributes()));
    // What `types!()` defines is items, which prettyplease prints as rustfmt would.
    let items: syn::File = syn::parse2(crate::types::of_sites(&sites, &[], at, 1, &attributes)).expect("items");
    let expansion: String = prettyplease::unparse(&items);
    if !matches("types", &format!("// lithia::types!() in{TYPES}\n{expansion}"), overwrite) {
        stale.push("types");
    }
    assert!(stale.is_empty(), "expansions changed: {stale:?}; review them, then LITHIA_SNAPSHOTS=overwrite");
}

/// An expansion, one statement per line and indented by its blocks.
fn pretty(tokens: TokenStream) -> String {
    let mut out: String = String::new();
    write(tokens, 0, true, &mut out);
    let lines: Vec<&str> = out.lines().map(str::trim_end).filter(|line: &&str| !line.is_empty()).collect();
    lines.join("\n") + "\n"
}

/// Writes `tokens`; `block` when they are a block's statements, whose `;` ends a line.
fn write(tokens: TokenStream, depth: usize, block: bool, out: &mut String) {
    for tree in tokens {
        match tree {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                let _ = write!(out, "{{\n{}", indent(depth + 1));
                write(group.stream(), depth + 1, true, out);
                let _ = write!(out, "\n{}}} ", indent(depth));
            }
            TokenTree::Group(group) => {
                let (open, close): (&str, &str) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::Brace | Delimiter::None => ("", ""),
                };
                out.push_str(open);
                write(group.stream(), depth, false, out);
                let _ = write!(out, "{close} ");
            }
            TokenTree::Punct(punct) if punct.as_char() == ';' && block => {
                let _ = write!(out, ";\n{}", indent(depth));
            }
            TokenTree::Punct(punct) => {
                out.push(punct.as_char());
                if punct.spacing() == Spacing::Alone {
                    out.push(' ');
                }
            }
            other => {
                let _ = write!(out, "{other} ");
            }
        }
    }
}

fn indent(depth: usize) -> String {
    "    ".repeat(depth)
}
