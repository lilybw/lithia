// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Validation cases of the lithia spec (spec §13). They drive the implementation and, once lithia is stable,
//! double as examples; the cases live in `tests/validation`, a file per sub-domain, and `tests/compile.rs`.
//!
//! The library's own items are Case CJ's other crate: named types that `tests/named_types` writes from outside,
//! sites in files it `include!`s, among them files its build script writes, and doctests that name their own.
//!
//! A doctest names its own sub-graph as any crate does, merged with the others:
//!
//! ```
//! use lithia::node;
//!
//! lithia::types!();
//!
//! #[lithia::main]
//! async fn main() {
//!     let point: Point = node!(pub x: u32 = 1);
//!     let made = node!(a: 1u32);
//!     assert_eq!((*point.x.get(), point.node.site().name, made.node.site().name), (1, "Point", "MainMade"));
//!     // Its module path holds the module rustdoc gives each merged doctest, numbered in order.
//!     assert!(made.node.site().path.ends_with("::main@made"), "{}", made.node.site().path);
//! }
//! ```
//!
//! and compiled alone, where rustdoc says which doc comment the code comes from:
//!
//! ```standalone_crate
//! use lithia::node;
//!
//! lithia::types!();
//!
//! #[lithia::main]
//! async fn main() {
//!     let point: Point = node!(pub x: u32 = 1);
//!     let made = node!(a: 1u32);
//!     assert_eq!((*point.x.get(), point.node.site().name, made.node.site().name), (1, "Point", "MainMade"));
//!     assert_eq!(made.node.site().path, "rust_out::main@made");
//! }
//! ```
//!
//! even where rustdoc wraps the code in `fn main`, hidden lines and all:
//!
//! ```standalone_crate
//! # use lithia::node;
//! let made = node!(a: 1u32);
//! assert_eq!((made.node.site().name, made.node.site().path), ("MainMade", "rust_out::main@made"));
//! # let _ = node!(b: 2u32);
//! ```

use lithia::{DerivedHandle, SourceHandle, node};

lithia::types!();

/// A position another crate names, with a nested size, a private field and a derived one.
pub fn plot(start: u32) -> Plot {
    let plot: Plot = node!(
        pub x: u32 = start,
        pub y: u32 = |x| *x.get() * 2,
        hidden: u8 = 1,
        pub size: node!(pub w: u32 = 3, pub h: u32 = |w| *w.get() + 1),
    );
    plot
}

/// A derived host-node of its own type, with an output.
pub fn till(n: &SourceHandle<u32>) -> Till {
    let n: SourceHandle<u32> = n.clone();
    let till: Till = node!(|n| -> u64 (pub coins: u32) { emit { coins: *n.get() }; u64::from(*n.get()) * 100 });
    till
}

/// A leaf another crate names, `CountAccessor` among its views.
pub fn count(start: u64) -> Count {
    let count: Count = node!(start as u32);
    count
}

/// Reads the private field, which only this crate reaches.
pub fn hidden(plot: &Plot) -> u8 {
    *plot.hidden.get()
}

/// A plot's values, its `pub` sub-nodes', which any crate writes by a struct literal: the private field is none.
pub fn values(x: u32) -> PlotDto {
    PlotDto { x, y: x * 2, size: plot::SizeDto { w: 3, h: 4 } }
}

/// The area of a plot's size, derived from the nested type's fields.
pub fn area(plot: &Plot) -> DerivedHandle<u32> {
    let size: plot::Size = plot.size.clone();
    node!(|size.w as w, size.h as h| *w.get() * *h.get())
}

/// Sites of a file the build script writes, which this module's `types!()` defines the named types of.
pub mod generated {
    lithia::types!();

    include!(concat!(env!("OUT_DIR"), "/generated.rs"));
}

/// Sites of a file the build script writes with its own `types!()`.
pub mod generated_own {
    include!(concat!(env!("OUT_DIR"), "/generated_own.rs"));
}

/// Sites of a file of the crate, which this module includes and defines the named types of.
pub mod included {
    lithia::types!();

    include!("included.rs");
}
