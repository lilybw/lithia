// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The syntax tree of a `node!` call and its parsers, and where each call stands in its file (spec §3.1,
//! §3.2, §3.7). lithia-macro expands what this crate parses; parsing alone generates no code.

#![warn(missing_docs)]

mod hosted;
mod parse;
mod site;
#[cfg(test)]
mod tests;

pub use hosted::{DepPath, FieldSpec, Hosted, NO_VISIBILITY, OutputSpec, PARAM};
pub use parse::{Form, NodeInput, OptionArg, is_internal, ungrouped};
pub use site::{
    Binding, Collision, FileSites, Naming, NotFound, Position, Rival, Site, collisions, file_sites, locate,
    module_sites,
};
