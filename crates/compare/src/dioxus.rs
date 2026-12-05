// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Dioxus's single-threaded `Signal` and `Memo` in a `VirtualDom` with an empty app; after a write,
//! `process_events` runs the memos' updates, as an app's event loop would. A store is a
//! `dioxus_stores::Store` of a `Vec`, its fields reached by index.

use dioxus_core::{Element, ScopeId, VNode, VirtualDom, with_owner};
use dioxus_signals::{AnyStorage, Memo, Owner, ReadableExt, Signal, UnsyncStorage, WritableExt};
use dioxus_stores::Store;
use lithia_bench::cases::{self, CREATE, Case, DEEP, DIAMONDS, FIELDS, PARALLEL, READERS, TREE, WORK};
use lithia_bench::measure::{self, Stats};

type Node = Memo<u64>;

fn app() -> Element {
    VNode::empty()
}

fn follow(source: Signal<u64>, k: u64) -> Node {
    Memo::new(move || *source.read() + k)
}

fn chain(from: Node, length: u64) -> Node {
    (0..length).fold(from, |prev: Node, _: u64| -> Node { Memo::new(move || *prev.read() + 1) })
}

fn diamond<R: Fn() -> u64 + Copy + 'static>(a: R) -> Node {
    let b: Node = Memo::new(move || a().wrapping_add(1));
    let c: Node = Memo::new(move || a().wrapping_mul(2));
    Memo::new(move || b.read().wrapping_add(*c.read()))
}

/// What one iteration writes and then reads.
struct Graph {
    write: Box<dyn FnMut(u64)>,
    read: Box<dyn Fn() -> u64>,
}

fn build(name: &str, width: u64, rounds: u64) -> Graph {
    let mut source: Signal<u64> = Signal::new(0);
    match name {
        "deep" => {
            let tail: Node = chain(follow(source, 1), DEEP - 1);
            Graph { write: Box::new(move |i: u64| source.set(i)), read: Box::new(move || *tail.peek()) }
        }
        "broad" => {
            let leaves: Vec<Node> = (0..cases::BROAD).map(|k: u64| follow(source, k)).collect();
            Graph {
                write: Box::new(move |i: u64| source.set(i)),
                read: Box::new(move || leaves.iter().map(|leaf: &Node| *leaf.peek()).sum()),
            }
        }
        "diamonds" => {
            let first: Node = diamond(move || *source.read());
            let tail: Node = (1..DIAMONDS).fold(first, |a: Node, _: u64| -> Node { diamond(move || *a.read()) });
            Graph { write: Box::new(move |i: u64| source.set(i)), read: Box::new(move || *tail.peek()) }
        }
        "tree" => {
            let mut sources: Vec<Signal<u64>> = (0..TREE).map(|_: u64| Signal::new(0)).collect();
            let mut level: Vec<Node> = sources
                .chunks(2)
                .map(|pair: &[Signal<u64>]| -> Node {
                    let (x, y): (Signal<u64>, Signal<u64>) = (pair[0], pair[1]);
                    Memo::new(move || *x.read() + *y.read())
                })
                .collect();
            while level.len() > 1 {
                level = level
                    .chunks(2)
                    .map(|pair: &[Node]| -> Node {
                        let (x, y): (Node, Node) = (pair[0], pair[1]);
                        Memo::new(move || *x.read() + *y.read())
                    })
                    .collect();
            }
            let root: Node = level[0];
            Graph {
                write: Box::new(move |i: u64| sources[cases::tree_slot(i)].set(i)),
                read: Box::new(move || *root.peek()),
            }
        }
        "avoidable" => {
            let cut: Node = Memo::new(move || cases::cut(*source.read()));
            let tail: Node = chain(cut, DEEP);
            Graph { write: Box::new(move |i: u64| source.set(i)), read: Box::new(move || *tail.peek()) }
        }
        "store" | "store-outputs" => store_graph(FIELDS, READERS),
        "fields" => store_graph(width as usize, 1),
        "store-all" => {
            let mut store: Store<Vec<u64>> = Store::new(vec![0; FIELDS]);
            let nodes: Vec<Node> = field_readers(store, FIELDS, READERS);
            Graph {
                write: Box::new(move |i: u64| {
                    store
                        .write()
                        .iter_mut()
                        .enumerate()
                        .for_each(|(f, v): (usize, &mut u64)| *v = cases::all_field(i, f))
                }),
                read: Box::new(move || sum(&nodes)),
            }
        }
        "store-split" => {
            let mut sources: Vec<Signal<u64>> = (0..FIELDS).map(|_: usize| Signal::new(0)).collect();
            let nodes: Vec<Node> =
                sources.iter().flat_map(|s: &Signal<u64>| (0..READERS).map(move |r: u64| follow(*s, r))).collect();
            Graph {
                write: Box::new(move |i: u64| sources[cases::field_slot(i, FIELDS)].set(i)),
                read: Box::new(move || sum(&nodes)),
            }
        }
        "store-projections" => {
            let mut store: Signal<Vec<u64>> = Signal::new(vec![0; FIELDS]);
            let outputs: Vec<Node> = (0..FIELDS).map(|f: usize| Memo::new(move || store.read()[f])).collect();
            let nodes: Vec<Node> = projected(&outputs, READERS);
            Graph {
                write: Box::new(move |i: u64| store.write()[cases::field_slot(i, FIELDS)] = i),
                read: Box::new(move || sum(&nodes)),
            }
        }
        "cell" | "cell-outputs" => {
            let cell: Memo<Vec<u64>> = Memo::new(move || {
                let x: u64 = *source.read();
                (0..FIELDS).map(|f: usize| cases::output(x, FIELDS, f)).collect()
            });
            let outputs: Vec<Node> = (0..FIELDS).map(|f: usize| Memo::new(move || cell.read()[f])).collect();
            let nodes: Vec<Node> = projected(&outputs, READERS);
            Graph { write: Box::new(move |i: u64| source.set(i)), read: Box::new(move || sum(&nodes)) }
        }
        "parallel" => {
            let nodes: Vec<Node> =
                (0..width).map(|k: u64| Memo::new(move || cases::work(*source.read() + k, rounds))).collect();
            Graph {
                write: Box::new(move |i: u64| source.set(i)),
                read: Box::new(move || nodes.iter().fold(0, |sum: u64, node: &Node| sum.wrapping_add(*node.peek()))),
            }
        }
        other => unreachable!("no case {other}"),
    }
}

fn sum(nodes: &[Node]) -> u64 {
    nodes.iter().map(|n: &Node| *n.peek()).sum()
}

/// `readers` memos for each field of `store`, the `r`-th reading its field plus `r`.
fn field_readers(store: Store<Vec<u64>>, n: usize, readers: u64) -> Vec<Node> {
    (0..n)
        .flat_map(|f: usize| (0..readers).map(move |r: u64| (f, r)))
        .map(|(f, r): (usize, u64)| -> Node { Memo::new(move || store.index(f).cloned() + r) })
        .collect()
}

/// `readers` memos for each of `memos`, the `r`-th reading it plus `r`.
fn projected(memos: &[Node], readers: u64) -> Vec<Node> {
    memos
        .iter()
        .flat_map(|m: &Node| {
            (0..readers).map(move |r: u64| -> Node {
                let m: Node = *m;
                Memo::new(move || *m.read() + r)
            })
        })
        .collect()
}

/// A store of `n` fields and `readers` per field; a write sets one field.
fn store_graph(n: usize, readers: u64) -> Graph {
    let store: Store<Vec<u64>> = Store::new(vec![0; n]);
    let nodes: Vec<Node> = field_readers(store, n, readers);
    Graph {
        write: Box::new(move |i: u64| store.index(cases::field_slot(i, n)).set(i)),
        read: Box::new(move || sum(&nodes)),
    }
}

pub fn run(case: &Case) -> Stats {
    let mut dom: VirtualDom = VirtualDom::new(app);
    dom.rebuild_in_place();
    if case.name == "store-create" {
        return measure::sync(case.name, case.expected, |i: u64| -> u64 {
            let owner: Owner<UnsyncStorage> = UnsyncStorage::owner();
            let nodes: Vec<Node> = dom.in_scope(ScopeId::ROOT, || {
                with_owner(owner.clone(), || -> Vec<Node> {
                    let store: Store<Vec<u64>> =
                        Store::new((0..FIELDS).map(|f: usize| cases::all_field(i, f)).collect());
                    field_readers(store, FIELDS, READERS)
                })
            });
            dom.process_events();
            let seen: u64 = dom.in_scope(ScopeId::ROOT, || sum(&nodes));
            drop(owner);
            dom.process_events();
            seen
        });
    }
    if case.name == "create" {
        return measure::sync(case.name, case.expected, |i: u64| -> u64 {
            let owner: Owner<UnsyncStorage> = UnsyncStorage::owner();
            let tail: Node = dom.in_scope(ScopeId::ROOT, || {
                with_owner(owner.clone(), || -> Node {
                    let fresh: Signal<u64> = Signal::new(i);
                    chain(follow(fresh, 1), CREATE - 1)
                })
            });
            dom.process_events();
            let seen: u64 = dom.in_scope(ScopeId::ROOT, || *tail.peek());
            drop(owner);
            dom.process_events();
            seen
        });
    }
    drive(&mut dom, case.name, case.expected, PARALLEL, WORK)
}

/// `width` nodes that each do `rounds` of work on the source.
pub fn parallel(width: u64, rounds: u64) -> Stats {
    let mut dom: VirtualDom = VirtualDom::new(app);
    dom.rebuild_in_place();
    drive(&mut dom, "parallel", move |i: u64| -> u64 { cases::parallel_sum(i, width, rounds) }, width, rounds)
}

/// A store of `n` fields, one reader each, as in `store`.
pub fn fields_series(n: u64) -> Stats {
    let mut dom: VirtualDom = VirtualDom::new(app);
    dom.rebuild_in_place();
    drive(&mut dom, "fields", move |i: u64| -> u64 { cases::slots_sum(i, n) }, n, 0)
}

/// Builds a case's graph in the root scope and times its writes.
fn drive(dom: &mut VirtualDom, name: &str, expected: impl Fn(u64) -> u64, width: u64, rounds: u64) -> Stats {
    let mut graph: Graph = dom.in_scope(ScopeId::ROOT, || build(name, width, rounds));
    measure::sync(name, expected, |i: u64| -> u64 {
        dom.in_scope(ScopeId::ROOT, || (graph.write)(i));
        dom.process_events();
        dom.in_scope(ScopeId::ROOT, || (graph.read)())
    })
}
