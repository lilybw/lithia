// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What crates built on lithia reach of it, one module each, renamed whenever its surface changes
//! (spec §7.6, Access); `generated.rs` holds the names, which `.github/scripts/access.py` writes.

// Without a consumer's feature, the parts only it reaches go unused; lints here keep the surface unhashed.
#[cfg_attr(not(feature = "linbo-access"), allow(dead_code))]
pub(crate) mod linbo;
#[cfg_attr(not(feature = "lita-access"), allow(dead_code, unused_imports))]
pub(crate) mod lita;
#[cfg_attr(not(feature = "lita-access"), allow(dead_code))]
pub(crate) mod sub_nodes;
