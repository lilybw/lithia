// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What lithia-macro reads of `node!` and `types!()`: their syntax tree, where each call stands in its file, the
//! names lithia generates and its messages (spec §3.7, §4.3, §4.6). Internal to lithia-macro: no stability promise.

#![warn(missing_docs)]

pub mod diagnostics;
pub mod hosted;
pub mod input;
pub mod layout;
pub mod macros;
pub mod names;
pub mod site;
pub mod syntax;

pub use input::NodeInput;
pub use layout::Layout;
pub use site::{FileSites, Naming};
