// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The syntax tree of a `node!` call and its parsers, and where each call stands in its file (spec §3.1,
//! §3.2, §3.7). lithia-macro expands what this crate parses; parsing alone generates no code.

#![warn(missing_docs)]

mod hosted;
mod layout;
mod parse;
mod site;
#[cfg(test)]
mod tests;

pub use hosted::{DepPath, FieldSpec, Hosted, NO_VISIBILITY, OutputSpec, PARAM};
pub use layout::{Layout, Role, Sub, handle_type, module_name, nested_name, role_of, with_option, with_type};
pub use parse::{Form, NodeInput, OptionArg, is_internal, ungrouped};
pub use site::{
    Binding, Bound, BoundBy, Collision, DEPTH, FileSites, Handle, Hop, Inferred, Init, Local, LocalKind, Mismatch,
    Named, Naming, NodeShape, NotFound, Placement, Position, Resolution, Rival, Site, Via, built_together, collisions,
    file_sites, locate, module_sites, pascal,
};
