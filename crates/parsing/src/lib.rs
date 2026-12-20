// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The syntax tree of a `node!` call and its parsers, and where each call stands in its file (spec §3.1,
//! §3.2, §3.7). lithia-macro expands what this crate parses; parsing alone generates no code.

#![warn(missing_docs)]

pub mod diagnostics;
mod hosted;
mod input;
mod layout;
pub mod macros;
pub mod names;
mod site;
pub mod syntax;

pub use hosted::{DepPart, DepPath, FieldSpec, Hosted, NO_VISIBILITY, OutputSpec, PARAM, reserved_name};
pub use input::{Form, HIDDEN_OPTIONS, NodeInput, OptionArg, is_internal};
pub use layout::{Layout, Role, Sub, handle_type, role_of, with_option, with_type};
pub use macros::{is_node_macro, node_call_at};
pub use site::{
    Binding, Bound, BoundBy, Collision, DEPTH, Declaration, FileSites, Handle, Hop, Includer, Inferred, Init, Local,
    LocalKind, Looked, Mismatch, Missing, Named, Naming, NodeShape, NotFound, Placement, Position, Resolution, Rival,
    Site, Taken, Via, built_together, bytes_read, collisions, field_call, file_sites, generated, included, includer,
    locate, looked_at, module_sites, sites_of,
};
