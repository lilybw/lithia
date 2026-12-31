// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!` tells of a sub-graph through `SubGraphType` and its host-node's `node`: the name and node path its call's
//! place gives, where it is written, and its sub-nodes; and the name and node path every site carries (spec §4.3).

use std::sync::{Arc, Mutex};

use lithia::{DerivedHandle, ErrorReader, Readable, Site, SourceHandle, SubGraph, SubGraphType, node};

/// A sub-graph's `SubGraphType` constants, read through its `node`, and where its call is written.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    name: &'static str,
    path: &'static str,
    site: (&'static str, u32, u32),
    subtles: &'static [&'static str],
}

fn told<N: Readable, F: SubGraphType>(sub: &SubGraph<N, F>) -> Told {
    let site: &Site = sub.node.site();
    assert_eq!((F::NAME, F::PATH, F::SUBTLE_NAMES), (site.name, site.path, sub.node.subtle_names()));
    Told {
        name: site.name,
        path: site.path,
        site: (site.file, site.line, site.column),
        subtles: sub.node.subtle_names(),
    }
}

/// What a sub-graph's type tells of it, `SubGraphType`'s constants, without a value.
fn generated<G: SubGraphType>(_: &G) -> (&'static str, &'static str, &'static [&'static str]) {
    (G::NAME, G::PATH, G::SUBTLE_NAMES)
}

mod store {
    pub mod shelf {
        use lithia::node;

        use super::super::{Told, told};

        /// A node of fields in a nested inline module, and the line it is written on.
        pub fn make() -> (Told, u32) {
            let line: u32 = line!() + 1;
            let pos = node!(x: 0u32, pub y: 1u32);
            (told(&pos), line)
        }
    }
}

#[lithia::test]
async fn a_sub_graph_in_a_nested_module_is_named_by_its_item_and_binding() {
    let (pos, line): (Told, u32) = store::shelf::make();
    let expected: Told = Told {
        name: "MakePos",
        path: "edge::generated::store::shelf::make@pos",
        site: (file!(), line, 23),
        subtles: &["x", "y"],
    };
    assert_eq!(pos, expected);
}

struct Shop;

trait Tell<T> {
    fn tell(&self) -> Told;
}

impl Shop {
    /// A derived host-node of its own type `u32`, in a method.
    async fn stock(&self, n: &SourceHandle<u32>) -> Told {
        let n: SourceHandle<u32> = n.clone();
        let shelves = node!(|n| -> u32(low, r#high) {
            emit { low: *n.get() % 10, r#high: *n.get() / 10 };
            *n.get() + 1
        });
        lithia::flush().await;
        let host: &DerivedHandle<u32> = shelves.node.handle();
        assert_eq!(*host.get(), 43);
        assert_eq!(*shelves.high.get(), 4);
        told(&shelves)
    }
}

impl Tell<u32> for Shop {
    fn tell(&self) -> Told {
        let sub = node!(a: 1u32);
        told(&sub)
    }
}

impl Tell<String> for Shop {
    fn tell(&self) -> Told {
        let sub = node!(a: 1u32);
        told(&sub)
    }
}

#[lithia::test]
async fn a_sub_graph_in_a_method_is_named_by_its_impl_and_method() {
    let n: SourceHandle<u32> = node!(42);
    let stock: Told = Shop.stock(&n).await;
    assert_eq!(
        (stock.name, stock.path, stock.subtles),
        ("ShopStockShelves", "edge::generated::Shop::stock@shelves", &["low", "high"][..])
    );
    assert_eq!(stock.site.0, file!());

    let by_u32: Told = Tell::<u32>::tell(&Shop);
    let by_string: Told = Tell::<String>::tell(&Shop);
    let by_u32_path: &str = "edge::generated::<Shop as Tell<u32>>::tell@sub";
    assert_eq!((by_u32.name, by_u32.path), ("ShopTellU32TellSub", by_u32_path));
    let by_string_path: &str = "edge::generated::<Shop as Tell<String>>::tell@sub";
    assert_eq!((by_string.name, by_string.path), ("ShopTellStringTellSub", by_string_path));
}

#[lithia::test]
async fn views_and_forms_tell_the_same() {
    let rect = node!(w: 2u32, h: 3u32);
    let written: Told = told(&rect);
    assert_eq!((written.name, written.subtles), ("ViewsAndFormsTellTheSameRect", &["w", "h"][..]));
    assert_eq!(told(&rect.accessor()), written);
    // The set-only view's host-node reads nothing, so its type tells its name; its `node` tells its subtles.
    let set = rect.setter();
    assert_eq!(generated(&set), (written.name, written.path, written.subtles));
    assert_eq!(set.node.subtle_names(), written.subtles);

    let source = node!((a: u8, b) { emit { a: 1, b: 2u8 } });
    let later = node!((c: u8) async { emit { c: 3 } });
    let n: SourceHandle<u32> = node!(1);
    let typed = node!(async |n| -> u32(d) {
        emit { d: *n.get() };
        7
    });
    let names: [&str; 3] = [told(&source).name, told(&later).name, told(&typed).name];
    assert_eq!(
        names,
        ["ViewsAndFormsTellTheSameSource", "ViewsAndFormsTellTheSameLater", "ViewsAndFormsTellTheSameTyped"]
    );
    assert_eq!(told(&later).path, "edge::generated::views_and_forms_tell_the_same@later");
}

#[lithia::test]
async fn a_fields_sub_graph_is_named_by_its_outer_and_its_field() {
    // A field's form is read by a `node!` the outer one writes, which gives it the outer's name and node path
    // with the field's, in either form; lines above it do not move them.
    let rect = node!(w: 2u32, split: |w| (low, high) { emit { low: *w.get(), high: 0u32 } }, pair: node!(a: 1u8));
    assert_eq!(rect.node.subtle_names(), ["w", "split", "pair"]);
    let (split, pair): (Told, Told) = (told(&rect.split), told(&rect.pair));
    let outer: &str = "AFieldsSubGraphIsNamedByItsOuterAndItsFieldRect";
    assert_eq!((split.name, pair.name), (&*format!("{outer}Split"), &*format!("{outer}Pair")));
    let path: &str = "edge::generated::a_fields_sub_graph_is_named_by_its_outer_and_its_field@rect";
    assert_eq!((split.path, pair.path), (&*format!("{path}.split"), &*format!("{path}.pair")));
    assert_eq!((split.subtles, pair.subtles), (&["low", "high"][..], &["a"][..]));
}

#[lithia::test]
async fn sub_graphs_without_a_site_of_their_own_fall_back() {
    // A call a `macro_rules!` writes stands at no call of the file.
    macro_rules! pair {
        () => {
            node!(a: 1u8, b: 2u8)
        };
    }
    let pair = pair!();
    assert!(pair.node.site().name.starts_with("NodeL"), "{}", pair.node.site().name);

    // A nested call in a body is a call of the file, named where it stands.
    let seen: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let n: SourceHandle<u32> = node!(1);
    let outer: DerivedHandle<u32> = node!(|n| {
        let inner = node!(|n| (x) { emit { x: *n.get() } });
        seen.lock().expect("unpoisoned").push(inner.node.site().name);
        *n.get()
    });
    lithia::flush().await;
    assert_eq!(*outer.get(), 1);
    assert_eq!(seen.lock().expect("unpoisoned").first(), Some(&"SubGraphsWithoutASiteOfTheirOwnFallBackInner"));
}

/// The site a node's failure carries, once its body has panicked: its error's.
fn failed_at(error: ErrorReader) -> Site {
    match &*error.get() {
        Some(failure) => failure.site,
        None => panic!("the body panicked, yet the node holds no error"),
    }
}

/// A body's value, or a panic once `n` is above zero.
fn fails(n: u32) -> u32 {
    assert!(n == 0, "site-name-probe");
    n
}

#[lithia::test]
async fn every_site_carries_its_name_and_node_path() {
    let n: SourceHandle<u32> = node!(1);
    let module: &str = module_path!();
    let item: &str = "every_site_carries_its_name_and_node_path";
    let named = |site: &Site| -> (&'static str, &'static str) { (site.name, site.path) };
    // A sub-graph's host-node: its site's name and node path are its struct's `SubGraphType` ones.
    let rect = node!(|n| -> u32(low) {
        emit { low: 0u32 };
        fails(*n.get())
    });
    // A node of fields: each field's node and a nested sub-graph's take their outer's name and node path with
    // their field's, as the nested one's struct does, and so does a field written as a `node!`.
    let parts = node!(w: 2u32, area: |w| fails(*w.get()), split: |w| -> u32 (high) {
        emit { high: 0u32 };
        fails(*w.get())
    }, leaf: node!(|w| fails(*w.get())));
    // Leaves, bound by a `let` and by none; a field's `node!` before them takes no ordinal of the item.
    let probe: DerivedHandle<u32> = node!(|n| fails(*n.get()));
    let (unbound,): (DerivedHandle<u32>,) = (node!(|n| fails(*n.get())),);
    // A call a `macro_rules!` writes stands at no call of the file, and falls back.
    macro_rules! failing {
        ($n:ident) => {
            node!(|$n| fails(*$n.get()))
        };
    }
    let written: DerivedHandle<u32> = failing!(n);
    lithia::flush().await;

    let of_type =
        |(name, path, _): (&'static str, &'static str, &[&str])| -> (&'static str, &'static str) { (name, path) };
    assert_eq!(named(&failed_at(rect.node.error())), of_type(generated(&rect)));
    assert_eq!(rect.node.site().path, format!("{module}::{item}@rect"));
    assert_eq!(named(&failed_at(parts.split.node.error())), of_type(generated(&parts.split)));
    let parts_at: &Site = parts.node.site();
    let area: (String, String) = (format!("{}Area", parts_at.name), format!("{}.area", parts_at.path));
    assert_eq!(named(&failed_at(parts.area.node.error())), (&*area.0, &*area.1));
    assert_eq!(area.0, "EverySiteCarriesItsNameAndNodePathPartsArea");
    let leaf: (String, String) = (format!("{}Leaf", parts_at.name), format!("{}.leaf", parts_at.path));
    assert_eq!(named(&failed_at(parts.leaf.node.error())), (&*leaf.0, &*leaf.1));
    let (probe_at, unbound_at): (Site, Site) = (failed_at(probe.node.error()), failed_at(unbound.node.error()));
    assert_eq!(named(&probe_at), ("EverySiteCarriesItsNameAndNodePathProbe", &*format!("{module}::{item}@probe")));
    assert_eq!(named(&unbound_at), ("EverySiteCarriesItsNameAndNodePathNode1", &*format!("{module}::{item}@1")));
    let fallback: Site = failed_at(written.node.error());
    assert!(fallback.name.starts_with("NodeL"), "{}", fallback.name);
    // The fallback has no item: `@` and the position its name holds, `@L12C5` for `NodeL12C5`.
    assert_eq!(fallback.path, format!("{module}@{}", &fallback.name[4..]));
}
