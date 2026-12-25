// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

#![doc = include_str!("../docs/crate.md")]
// Two `unsafe` blocks, in `context::with_here` and `graph::node::FieldOffset::in_node`, are allowed where they stand.
#![deny(unsafe_code)]
#![warn(missing_docs)]

mod access;
include!("access/generated.rs");
mod api;
mod engine;
mod expand;
#[cfg(feature = "test-util")]
pub mod testing;
#[cfg(not(feature = "test-util"))]
mod testing;

pub use api::free::{defer, dispose, eq, flush, reflow, spawn, spawn_blocking, try_reflow};
pub use api::handle::changes::Changes;
pub use api::handle::node_of::NodeOf;
pub use api::handle::readers::{ErrorReader, StateReader};
pub use api::handle::reference::Ref;
pub use api::handle::{
    Accessor, DerivedHandle, Dispose, Identified, Metadata, Readable, Reflow, Setter, SourceHandle, Writable,
};
pub use api::site::Site;
pub use api::state::{DisposedError, Failure, SetError, State};
pub use api::sub_graph::named::Views;
pub use api::sub_graph::{SubGraph, SubGraphType, Unsettable};
pub use api::task::{JoinError, JoinHandle};
pub use api::value::NodeValue;
pub use engine::graph::ids::NodeId;
pub use lithia_macro::{main, node, test, types};
pub use options::{batches, disposed, resilience};

/// The values of `node!`'s options, one module per option, and the comparator `eq` ([spec §3.2]).
/// `node!(|a, b| a.get() + b.get(), { resilience: lithia::options::resilience::NONE })`
///
/// [spec §3.2]: https://lilybw.com/lithia/spec/#32-options
pub mod options {
    pub use crate::api::free::eq;
    pub use crate::api::options::{batches, disposed, resilience};
    // lita's access surface names the options by this path (spec §7.6).
    #[doc(hidden)]
    pub use crate::api::options::Options;
}

/// What a handle's `node` is and gives: the node, its readers, its site, its stream and the traits that reach them.
/// `fn report(n: &impl lithia::node::Metadata) { eprintln!("{:?} at {}", n.state().get(), n.site()); }`
pub mod node {
    pub use crate::api::handle::changes::Changes;
    pub use crate::api::handle::node_of::NodeOf;
    pub use crate::api::handle::readers::{ErrorReader, StateReader};
    pub use crate::api::handle::{Identified, Metadata};
    pub use crate::api::site::Site;
}

/// Nodes with sub-nodes: the sub-graph `node!` returns, its type's trait, a named type's views, and `Unsettable`.
/// `let area: lithia::graph::Unsettable<u32> = node!(w: 2u32, area: |w| *w.get() * 2).setter().area;`
pub mod graph {
    pub use crate::api::sub_graph::named::Views;
    pub use crate::api::sub_graph::{SubGraph, SubGraphType, Unsettable};
}

/// The sealed traits that say what a handle may do, and the bound on every value ([spec §3.3], [§11.1]).
/// `fn show(n: &impl lithia::traits::Readable<Value = u32>) { println!("{}", n.get()); }`
///
/// [spec §3.3]: https://lilybw.com/lithia/spec/#33-nodes-and-views
/// [§11.1]: https://lilybw.com/lithia/spec/#111-type-bounds
pub mod traits {
    pub use crate::api::handle::{Dispose, Identified, Metadata, Readable, Reflow, Writable};
    pub use crate::api::value::NodeValue;
}

/// The errors lithia returns: a node's failure, a disposed node's, a rejected write's and a task's.
/// `fn read(n: &SourceHandle<u32>) -> Result<u32, lithia::error::DisposedError> { Ok(*n.try_get()?) }`
pub mod error {
    pub use crate::api::state::{DisposedError, Failure, SetError};
    pub use crate::api::task::JoinError;
}

/// Tasks whose polls form batches: spawned, blocking, or run in place in a scope of their own ([spec §3.5]).
/// `let total: u64 = lithia::task::scope(async { sum().await }).await;`
///
/// [spec §3.5]: https://lilybw.com/lithia/spec/#35-free-functions
pub mod task {
    pub use crate::api::free::{spawn, spawn_blocking};
    pub use crate::api::task::{JoinError, JoinHandle, Task, scope};
}

/// The macros, the handles, the traits generic code takes, `Ref` and `State`: `use lithia::prelude::*;`.
pub mod prelude {
    pub use crate::api::handle::reference::Ref;
    pub use crate::api::handle::{
        Accessor, DerivedHandle, Dispose, Identified, Metadata, Readable, Reflow, Setter, SourceHandle, Writable,
    };
    pub use crate::api::state::State;
    pub use lithia_macro::{node, types};
}

/// `emit` writes a node's own value, `node`, and its outputs, and works only inside the body of its
/// `node!`; written anywhere else, this macro says so.
#[macro_export]
macro_rules! emit {
    ($($tokens:tt)*) => {
        ::core::compile_error!(
            "`emit` writes a node's own value, `node`, and its outputs, and works only in the body of its node!"
        )
    };
}

/// Items used by the macro expansions; not part of the public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::expand::exports::*;
}

/// A sub-graph in a standalone doctest, compiled from no file of the call's: its name falls back to `NodeL…`.
/// A merged doctest's bundle is a file, and its calls are named in it: `MainPos` there.
#[cfg(doctest)]
#[doc = "```standalone_crate\nlet pos = lithia::node!(x: 0u32, y: 1u32);\nlet site: &lithia::Site = pos.node.site();\n\
         assert!(site.name.starts_with(\"NodeL\"), \"{}\", site.name);\n\
         assert!(site.path.ends_with(&format!(\"@{}\", &site.name[4..])), \"{}\", site.path);\n\
         assert_eq!(pos.node.subtle_names(), [\"x\", \"y\"]);\n```"]
struct GeneratedInDoctest;

/// The `node!` page's examples, compiled and run as doctests; the macro crate cannot run them.
#[cfg(doctest)]
#[doc = include_str!("../../macro/docs/node.md")]
struct NodePage;

/// The `types!` page's examples, compiled and run as doctests; the macro crate cannot run them.
#[cfg(doctest)]
#[doc = include_str!("../../macro/docs/types.md")]
struct TypesPage;

/// The README's example, compiled and run as a doctest.
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct ReadmeExample;
