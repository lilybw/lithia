// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

#![doc = include_str!("../docs/crate.md")]
// One `unsafe` block, in `context::with_here`, is allowed where it stands.
#![deny(unsafe_code)]
#![warn(missing_docs)]

mod access;
include!("access/generated.rs");
mod api;
mod engine;
mod expand;
mod testing;

// Option modules keep a crate path of their own, which lita's access surface names (spec §7.6).
use api::options;

pub use api::free::{defer, dispose, eq, flush, reflow, spawn, spawn_blocking, try_reflow};
pub use api::handle::changes::Changes;
pub use api::handle::node_of::NodeOf;
pub use api::handle::readers::{ErrorReader, StateReader};
pub use api::handle::reference::Ref;
pub use api::handle::{Accessor, DerivedNode, Dispose, Readable, Reflow, Setter, SourceNode, Writable};
pub use api::site::Site;
pub use api::state::{Failure, Ghosted, Rejected, State};
pub use api::sub_graph::named::Views;
pub use api::sub_graph::{Generated, SubGraph, Unsettable};
pub use api::task::{JoinError, JoinHandle};
pub use api::value::NodeValue;
pub use engine::graph::ids::NodeId;
pub use lithia_macro::{main, node, test, types};
pub use options::{batches, disposed, resilience};

/// `emit` writes a host-node's outputs, and works only inside the body of a `node!` that
/// declares them; written anywhere else, this macro says so.
#[macro_export]
macro_rules! emit {
    ($($tokens:tt)*) => {
        ::core::compile_error!(
            "`emit` writes a node's outputs and works only in the body of a node! that declares them"
        )
    };
}

/// Test utilities: `settled` and `live_nodes`. Unstable: may change in any release.
pub mod test {
    pub use crate::testing::settled::{live_nodes, settled};
}

/// Items used by the macro expansions; not part of the public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::api::handle::NodeHandle;
    pub use crate::api::handle::node_of::{HasNode, Leaf};
    pub use crate::api::handle::sealed::Sealed;
    pub use crate::api::options::{
        EqualsByDefault, Implicit, ImplicitViaEq, ImplicitViaNone, Options, Shape, layer, no_implicit,
    };
    pub use crate::api::site::{SiteCounter, fn_path};
    pub use crate::api::sub_graph::named::{UnitHost, Untyped, read_only_clone, unit_host};
    pub use crate::api::sub_graph::subtles::{SubtleHandle, SubtleRole, SubtleVisitor, Subtles};
    pub use crate::api::sub_graph::{OwnedHandle, SubNodes, SubViews, View, field_of, owned, sub_graph, typed_field};
    pub use crate::api::task::TaskFuture;
    pub use crate::engine::graph::NODE_ALLOCATIONS;
    pub use crate::engine::graph::ids::NodeId;
    pub use crate::engine::graph::keyed::{Inputs, Probe};
    pub use crate::engine::run::yielder::{YieldItem, Yielder};
    pub use crate::expand::capture::{Captured, Capturing, ReadOnly};
    pub use crate::expand::create::{
        derived, derived_async, derived_gen, move_dep, node_ref, output, source, source_async, source_gen,
    };
    pub use crate::expand::entry::{StartPaused, TestUtil, entry, entry_test};
    pub use crate::expand::hosts::{
        derived_host, derived_host_async, derived_out, source_host, source_host_async, source_out,
    };
    pub use crate::expand::keyed::{
        HandleId, KeyRef, KeyValue, NodeKey, ProbeViaArc, ProbeViaEq, ProbeViaHandle, ProbeViaOpaque, Probed, Reclaim,
        Reclaimed, reclaim_derived, reclaim_source, reclaim_source_async,
    };
    pub use crate::expand::made::{
        AsNode, Await, Call, CallAwait, GivenInit, GivenOptions, Holds, HoldsViaOther, HoldsViaSame, InitFor,
        KeyedSource, Made, Named, NoInit, NoInitGiven, NoNodeOptions, NoOptions, NodeMade, SourceViaAwait,
        SourceViaCall, SourceViaCallAwait, SourceViaNode, SourceViaValue, Value, Valued, source_made,
    };
    pub use crate::expand::outputs::{Out, OutputDecl, emit, output_decl};
    pub use crate::expand::traits::{Capture, CaptureAny, CaptureSend, FieldAny, InitDefault, MoveAny, OutputDefault};
    pub use tokio;

    /// Executor and harness for loom models; only under `--cfg lithia_loom`.
    #[cfg(lithia_loom)]
    pub mod model {
        pub use crate::engine::exec::model::{ModelScope, WordModel, quiet, reset, run_one, work_until};
    }
}

/// A sub-graph in a standalone doctest, compiled from no file of the call's: its name falls back to `NodeL…`.
/// A merged doctest's bundle is a file, and its calls are named in it: `MainPos` there.
#[cfg(doctest)]
#[doc = "```standalone_crate\nlet pos = lithia::node!(x: 0u32, y: 1u32);\nlet site: &lithia::Site = pos.node.site();\n\
         assert!(site.name.starts_with(\"NodeL\"), \"{}\", site.name);\n\
         assert!(site.path.ends_with(&format!(\"@{}\", &site.name[4..])), \"{}\", site.path);\n\
         assert_eq!(pos.node.subtles(), [\"x\", \"y\"]);\n```"]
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
