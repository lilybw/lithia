// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A named sub-graph of each form builds without a warning, its public items documented, code for a sub-graph reads the
//! same whether its `let` names it or not, and a site's `cfg`s go on its type (spec §3.7, §4.3).
#![deny(warnings, missing_docs)]

use lithia::{Accessor, DerivedHandle, SourceHandle, node};

/// Every form of sub-graph, named.
pub mod forms {
    use lithia::{SourceHandle, node};

    lithia::types!();

    /// A sub-graph of each form, each named by its `let`.
    pub fn all(n: &SourceHandle<u32>) -> (Fields, Derived, Later, Source, Fed) {
        let n: SourceHandle<u32> = n.clone();
        let fields: Fields = node!(pub w: u32 = 2, pub h: u32 = |w| *w.get() + 1, pub(crate) r: u32 = w.accessor());
        let derived: Derived = node!(|n| -> u64 (pub low: u32) { emit { low: *n.get() }; u64::from(*n.get()) });
        let later: Later = node!(async |n| (pub low: u32) { emit { low: *n.get() } });
        let source: Source = node!((pub low: u32) { emit { low: 1 } });
        let fed: Fed = node!((pub low: u32 { init: 0 }) async { emit { low: 2 } });
        (fields, derived, later, source, fed)
    }

    /// Named sub-graphs whose bodies end with a call of `()`, or never end, as a host-node of `()` may.
    pub fn unit_ends(n: &SourceHandle<u32>) -> (Logged, Endless) {
        let n: SourceHandle<u32> = n.clone();
        let logged: Logged = node!(|n| (pub low: u32) {
            emit { low: *n.get() };
            log(*n.get())
        });
        let endless: Endless = node!((pub high: u32 { init: 0 }) async {
            emit { high: 1 };
            loop {
                tokio::task::yield_now().await;
            }
        });
        (logged, endless)
    }

    /// Named nodes whose bodies emit their own value themselves, of the type written, beside outputs and alone.
    pub fn own_values(n: &SourceHandle<u32>) -> (Admitted, Sifted) {
        let n: SourceHandle<u32> = n.clone();
        let admitted: Admitted = node!(|n| -> u32 (pub seen: u32) {
            emit { seen: *n.get() };
            if *n.get() > 3 {
                emit { node: *n.get() }
            }
        });
        let sifted: Sifted = node!(|n| -> u32 { if *n.get() > 3 { emit { node: *n.get() } } });
        (admitted, sifted)
    }

    /// Takes a value and gives back `()`.
    fn log(_: u32) {}

    /// Its type is defined only where the site is built: no such type as `Missing` is needed.
    #[cfg(any())]
    fn never() {
        let never: Never = node!(a: Missing = Missing);
    }
}

/// A named sub-graph whose types are spelled by `self::` and `super::` paths, its fields as visible as written.
pub mod spelled {
    use lithia::node;

    lithia::types!();

    /// Its fields read here, where `kept` is private, and in the parent, where `up` is visible.
    pub fn make() -> Spelled {
        let spelled: Spelled = node!(pub(super) up: super::Up = super::Up, kept: self::Kept = Kept);
        let _: &Kept = &spelled.kept.get();
        spelled
    }

    /// A value of this module, spelled `self::Kept`.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Kept;
}

/// A value of this module, which a field of `spelled` spells `super::Up`.
#[derive(Clone, Debug, PartialEq)]
pub struct Up;

/// What a caller does with a sub-graph, written once for both: everything about its host-node by its `node`.
macro_rules! exercise {
    ($graph:ident) => {{
        let _: lithia::Ref<u64> = $graph.node.get();
        let _ = ($graph.node.try_get(), $graph.node.changes(), $graph.node.with(|v: &u64| *v));
        let _: (&DerivedHandle<u64>, lithia::NodeId) = ($graph.node.handle(), $graph.node.id());
        let _ = ($graph.node.site().name, $graph.node.site().path, $graph.node.subtle_names());
        let low: &DerivedHandle<u32> = &$graph.low;
        let _: &Accessor<u32> = &$graph.accessor().low;
        let doubled: DerivedHandle<u64> = node!(|$graph| *$graph.node.get() * 2);
        let from_low: DerivedHandle<u32> = node!(|$graph.low as low| *low.get() + 1);
        let _ = (low, doubled, from_low, format!("{}", $graph), $graph.node.state(), $graph.node.error());
        lithia::reflow(&$graph);
        $graph.node.scope();
        $graph
    }};
}

lithia::types!();

#[lithia::main]
async fn main() {
    // A leaf its `let` names is its handle's type, which `types!()` defines too.
    let _: Up = (*spelled::make().up.get()).clone();
    let count: Count = node!(0u32);
    count.set(1);
    let _: (CountAccessor, SourceHandle<u32>) = (count.accessor(), count.clone());
    let n: SourceHandle<u32> = node!(3);
    let (fields, derived, later, source, fed): (forms::Fields, forms::Derived, forms::Later, forms::Source, forms::Fed) =
        forms::all(&n);
    let view: forms::FieldsAccessor = fields.accessor();
    let _: (&Accessor<u32>, &Accessor<u32>, &Accessor<u32>) = (&view.w, &view.h, &view.r);
    let _: (&DerivedHandle<u32>, &SourceHandle<u32>, &SourceHandle<u32>) = (&later.low, &source.low, &fed.low);
    let _ = derived;
    let (logged, endless): (forms::Logged, forms::Endless) = forms::unit_ends(&n);
    let _: (&DerivedHandle<u32>, &SourceHandle<u32>) = (&logged.low, &endless.high);

    let m: SourceHandle<u32> = n.clone();
    let unnamed = node!(|m| -> u64 (pub low: u32) { emit { low: *m.get() }; u64::from(*m.get()) });
    let _ = exercise!(unnamed);
    let named: Till = node!(|n| -> u64 (pub low: u32) { emit { low: *n.get() }; u64::from(*n.get()) });
    let _: Till = exercise!(named);
}
