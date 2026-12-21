// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes for the engine's unit tests, which need no runtime.

use crate::api::handle::SourceNode;
use crate::api::options::{Options, Shape};
use crate::api::site::SiteCounter;
use crate::expand::options::Implicit;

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
pub(crate) fn source() -> SourceNode<u32> {
    crate::expand::create::source(&SITE, 0, Options::new(Shape::new()), |_: Implicit<u32>| None)
}

/// A source node with the shape `shape`, anchored by its handle.
pub(crate) fn source_with(shape: Shape) -> SourceNode<u32> {
    crate::expand::create::source(&SITE, 0, Options::new(shape), |_: Implicit<u32>| None)
}
