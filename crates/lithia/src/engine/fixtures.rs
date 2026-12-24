// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes for the engine's unit tests, which need no runtime.

use crate::api::handle::SourceHandle;
use crate::api::options::{Options, Policies};
use crate::api::site::SiteCounter;
use crate::expand::options::DefaultComparator;

fn here() -> &'static str {
    "tests"
}

static HELD: SiteCounter = SiteCounter::new();

/// The site every fixture node is made at.
pub(crate) static SITE: crate::Site =
    crate::Site::__new(file!(), line!(), column!(), module_path!(), here, "source", "", "", &HELD);

/// A second site, apart from `SITE`.
pub(crate) static OTHER_SITE: crate::Site =
    crate::Site::__new(file!(), line!(), column!(), module_path!(), here, "other", "", "", &HELD);

/// A source node, anchored by its handle.
pub(crate) fn source() -> SourceHandle<u32> {
    crate::expand::create::source(&SITE, 0, Options::new(Policies::new()), |_: DefaultComparator<u32>| None)
}

/// A reference to no node: what is left of a freed one.
pub(crate) fn dangling() -> crate::engine::graph::node::WeakNodeRef {
    use crate::engine::graph::parts::{Body, Inputs, NoOutputs, NotKeyed, chroma};
    let weak: std::sync::Weak<crate::engine::graph::node::Node<chroma::Sync, Inputs, NoOutputs, Body<u32>, NotKeyed>> =
        std::sync::Weak::new();
    weak
}

/// A source node with the shape `shape`, anchored by its handle.
pub(crate) fn source_with(shape: Policies) -> SourceHandle<u32> {
    crate::expand::create::source(&SITE, 0, Options::new(shape), |_: DefaultComparator<u32>| None)
}

/// A node reading `input` that fails through its parents as `resilience` says, with the runtime it lives under; its
/// seed is not delivered, so it is decided as any node is.
pub(crate) fn reader_with(
    input: &SourceHandle<u32>,
    resilience: crate::api::options::resilience::Resilience,
) -> (crate::api::handle::DerivedHandle<u32>, tokio::runtime::Runtime) {
    let runtime: tokio::runtime::Runtime =
        tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    let reader: crate::api::handle::DerivedHandle<u32> = {
        let _guard: tokio::runtime::EnterGuard<'_> = runtime.enter();
        crate::expand::create::derived(
            &SITE,
            &[crate::expand::create::node_ref(input)],
            &crate::expand::capture::Captured::default(),
            0,
            || 0,
            Options::new(Policies::new().resilience(resilience)),
            |_: DefaultComparator<u32>| None,
        )
    };
    let erased: crate::engine::graph::node::NodeRef = reader.node.erased();
    let mut sched: crate::engine::graph::sched::SchedGuard<'_> = erased.header().lock_sched();
    (sched.unseeded, sched.queued) = (false, false);
    drop(sched);
    (reader, runtime)
}

/// Like `reader_with`, failing through any parent that fails.
pub(crate) fn reader_of(
    input: &SourceHandle<u32>,
) -> (crate::api::handle::DerivedHandle<u32>, tokio::runtime::Runtime) {
    reader_with(input, crate::api::options::resilience::NONE)
}
