// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `node!` expansions call: node creation, keyed lookups, captures and the hidden traits (spec §4).

pub(crate) mod awaited;
pub(crate) mod capture;
pub(crate) mod create;
pub(crate) mod derived_body;
pub(crate) mod emitting;
pub(crate) mod entry;
pub(crate) mod exports;
pub(crate) mod fields;
pub(crate) mod hosts;
pub(crate) mod keyed;
pub(crate) mod made;
pub(crate) mod named;
pub(crate) mod options;
pub(crate) mod outputs;
pub(crate) mod site;
pub(crate) mod source_block;
pub(crate) mod sub_graph;
pub(crate) mod traits;
pub(crate) mod views;
