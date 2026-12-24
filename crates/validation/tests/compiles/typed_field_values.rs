// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A typed field's value takes the type its field writes where its own is open, as `"z".into()`, in an unnamed
//! sub-graph and a named one; a function, a future, a node and a body keep their own (spec §3.7).
#![deny(warnings)]

use lithia::{Accessor, DerivedHandle, SourceHandle, node};

/// A named type whose fields' values take their written types.
pub mod named {
    use lithia::{SourceHandle, node};

    lithia::types!();

    /// Each field's value is typed by its field alone.
    pub fn store() -> Store {
        let store: Store = node!(
            pub(crate) z: String = "string".into(),
            pub d: u32 = Default::default(),
            pub v: Vec<u8> = vec![],
            pub o: Option<String> = None,
            pub w: u64 = 7u8.into(),
            pub s: SourceHandle<String> = "s".into(),
        );
        store
    }
}

async fn later() -> u32 {
    3
}

fn compute() -> u32 {
    4
}

#[lithia::main]
async fn main() {
    let store = node!(x: 5, pub y: 4, pub(crate) z: String = "string".into());
    let open = node!(
        d: u32 = Default::default(),
        v: Vec<u8> = vec![],
        o: Option<String> = None,
        w: u64 = 7u8.into(),
        r: Vec<u32> = (1..4).collect(),
        s: SourceHandle<String> = "s".into(),
        n: String = node!("n".into()),
    );
    let kept = node!(
        f: u32 = later(),
        c: u32 = compute,
        a: u32 = open.d.accessor(),
        l: usize = |f| *f.get() as usize,
        p: String = async { "p".into() },
    );
    lithia::flush().await;
    let z: &SourceHandle<String> = &store.z;
    let s: &SourceHandle<String> = &open.s;
    let (a, l): (&Accessor<u32>, &DerivedHandle<usize>) = (&kept.a, &kept.l);
    assert_eq!((*store.x.get(), *store.y.get(), z.get().as_str()), (5, 4, "string"));
    assert_eq!((*open.d.get(), open.v.get().len(), open.o.get().is_none(), *open.w.get()), (0, 0, true, 7));
    assert_eq!(*open.r.get(), [1, 2, 3]);
    assert_eq!((s.get().as_str(), open.n.get().as_str(), *a.get()), ("s", "n", 0));
    assert_eq!((*kept.f.get(), *kept.c.get(), *l.get(), kept.p.get().as_str()), (3, 4, 3, "p"));

    let named: named::Store = named::store();
    assert_eq!((named.z.get().as_str(), *named.d.get(), named.v.get().len(), *named.w.get()), ("string", 0, 0, 7));
    assert_eq!((named.o.get().is_none(), named.s.get().as_str()), (true, "s"));
}
