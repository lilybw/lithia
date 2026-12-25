// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The engine: the node graph, the scheduling protocol, runs, lifetimes and executors (spec §5, §7, §10, §11).

pub(crate) mod context;
pub(crate) mod diag;
pub(crate) mod exec;
#[cfg(all(test, not(lithia_loom)))]
pub(crate) mod fixtures;
pub(crate) mod graph;
pub(crate) mod lifetime;
pub(crate) mod protocol;
pub(crate) mod run;
pub(crate) mod sync;
pub(crate) mod value_cell;
