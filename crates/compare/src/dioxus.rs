// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Dioxus's single-threaded `Signal` and `Memo` in a `VirtualDom` with an empty app; after a write,
//! `process_events` runs the memos' updates, as an app's event loop would.

use crate::cases::{self, CREATE, Case, DEEP, DIAMONDS, PARALLEL, TREE, WORK};
use crate::measure::{self, Stats};
use dioxus_core::{Element, ScopeId, VNode, VirtualDom, with_owner};
use dioxus_signals::{AnyStorage, Memo, Owner, ReadableExt, Signal, UnsyncStorage, WritableExt};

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

pub fn run(case: &Case) -> Stats {
    let mut dom: VirtualDom = VirtualDom::new(app);
    dom.rebuild_in_place();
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

/// Builds a case's graph in the root scope and times its writes.
fn drive(dom: &mut VirtualDom, name: &str, expected: impl Fn(u64) -> u64, width: u64, rounds: u64) -> Stats {
    let mut graph: Graph = dom.in_scope(ScopeId::ROOT, || build(name, width, rounds));
    measure::sync(name, expected, |i: u64| -> u64 {
        dom.in_scope(ScopeId::ROOT, || (graph.write)(i));
        dom.process_events();
        dom.in_scope(ScopeId::ROOT, || (graph.read)())
    })
}
