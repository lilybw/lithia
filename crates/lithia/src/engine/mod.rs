// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The engine: the node graph, the scheduling protocol, runs, lifetimes and executors (spec §5, §7, §10, §11).

pub(crate) mod context;
pub(crate) mod diag;
pub(crate) mod exec;
#[cfg(test)]
#[cfg_attr(lithia_loom, allow(dead_code, reason = "loom runs few of the tests that use them"))]
pub(crate) mod fixtures;
pub(crate) mod graph;
pub(crate) mod lifetime;
pub(crate) mod protocol;
pub(crate) mod run;
pub(crate) mod sync;
pub(crate) mod value_cell;
