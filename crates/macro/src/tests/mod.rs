// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The crate's tests that span its modules, each form's expansion against its snapshot and the outputs' errors, and
//! the naming and ecosystem they give the macros.

use proc_macro2::TokenStream;

use lithia_parsing::site::{Mismatch, MissingTypesCause, NamedTypeInfo, Naming};

use crate::carried;

mod outputs;
pub(crate) mod snapshots;

/// The naming tests give every call, as no file is read outside a macro: the fallback at 1:1.
pub(crate) fn fixed_naming(_: &str, _: bool) -> Result<Naming, Mismatch> {
    Ok(Naming::fallback(1, 1))
}

/// The ecosystem tests give every call: none, as where the crate depends on none of its crates.
pub(crate) fn no_ecosystem() -> TokenStream {
    TokenStream::new()
}

/// The ecosystem of a crate that depends on linbo, renamed `schema` and built by the feature `schema`, as an
/// unnamed sub-graph's struct carries it.
pub(crate) fn schema_ecosystem() -> TokenStream {
    carried::every_view(&schema_attributes())
}

/// The attributes the ecosystem asks of a crate that depends on linbo, renamed `schema` and built by the feature
/// `schema`.
pub(crate) fn schema_attributes() -> Vec<lithia_ecosystem::Attribute> {
    let manifest: &str = "[dependencies]\nschema = { package = \"linbo\", version = \"0.1\", optional = true }\n";
    lithia_ecosystem::attributes(manifest, None).expect("TOML")
}

/// The naming tests give a call a `let` names `Pos`, in a module whose `types!()` defines it.
pub(crate) fn named_naming(_: &str, _: bool) -> Result<Naming, Mismatch> {
    let named: NamedTypeInfo = NamedTypeInfo {
        name: "Pos".to_owned(),
        file: "src/a.rs".to_owned(),
        declared: true,
        missing: MissingTypesCause::Module,
        taken: None,
        fields: Vec::new(),
        differs: None,
        namer: "`let`",
        bound: Some("pos".to_owned()),
        handle: None,
    };
    Ok(Naming { name: "Pos".to_owned(), path: "make@pos".to_owned(), named: Some(named) })
}
