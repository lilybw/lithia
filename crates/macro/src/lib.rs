// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Procedural macros of lithia: `node!`, `types!`, `#[lithia::main]` and `#[lithia::test]`.
//! Use them through the `lithia` crate, by whatever name the crate's `Cargo.toml` gives it ([spec §4.3]).
//!
//! [spec §4.3]: https://lilybw.com/lithia/spec/#43-site

#![warn(missing_docs)]

use proc_macro::TokenStream;

mod attrs;
mod captures;
mod carried;
mod krate;
mod node;
#[cfg(test)]
mod tests;
mod types;

// The page's examples run as doctests of lithia-core, which this crate cannot depend on.
#[cfg_attr(not(doctest), doc = include_str!("../docs/node.md"))]
#[proc_macro]
pub fn node(input: TokenStream) -> TokenStream {
    krate::enter();
    let expanded = |input: node::NodeInput| -> syn::Result<proc_macro2::TokenStream> {
        node::expand(input, call_naming, carried::compiled_local)
    };
    match syn::parse::<node::NodeInput>(input).and_then(expanded) {
        Ok(tokens) => tokens.into(),
        // In a block, so several errors still form one expression.
        Err(error) => {
            let errors: proc_macro2::TokenStream = error.to_compile_error();
            quote::quote!({ #errors }).into()
        }
    }
}

/// What names this call's types: its site, read from the file its span names, whose tokens must be `tokens`,
/// the macro's input; the fallback otherwise, or an error for a named sub-graph; a `leaf`'s name only (spec §4.3).
fn call_naming(tokens: &str, leaf: bool) -> Result<lithia_parsing::site::Naming, lithia_parsing::site::Mismatch> {
    let call: proc_macro::Span = proc_macro::Span::call_site();
    let file: Option<std::path::PathBuf> = call.local_file();
    if leaf {
        return lithia_parsing::site::Naming::of_leaf(file.as_deref(), call.line(), call.column(), tokens);
    }
    lithia_parsing::site::Naming::of_call(file.as_deref(), call.line(), call.column(), tokens)
}

// The page's examples run as doctests of lithia-core, which this crate cannot depend on.
#[cfg_attr(not(doctest), doc = include_str!("../docs/types.md"))]
#[proc_macro]
pub fn types(input: TokenStream) -> TokenStream {
    krate::enter();
    let call: proc_macro::Span = proc_macro::Span::call_site();
    let file: Option<std::path::PathBuf> = call.local_file();
    types::expand(input.into(), file.as_deref(), call.line(), call.column(), &carried::compiled()).into()
}

/// Runs `async fn main` under tokio's attribute, given or `tokio::main`, as a lithia task whose polls form batches.
/// `#[lithia::main(tokio::main(flavor = "current_thread"))] async fn main() { let n: SourceHandle<u32> = node!(0); }`
#[proc_macro_attribute]
pub fn main(args: TokenStream, item: TokenStream) -> TokenStream {
    krate::enter();
    attrs::expand(attrs::Entry::Main, args.into(), item.into()).into()
}

/// Runs an async test under tokio's attribute, given or multi-threaded `tokio::test`, as a lithia task whose polls form batches.
/// `#[lithia::test(tokio::test(flavor = "multi_thread"))] async fn counts() { lithia::flush().await; }`
#[proc_macro_attribute]
pub fn test(args: TokenStream, item: TokenStream) -> TokenStream {
    krate::enter();
    attrs::expand(attrs::Entry::Test, args.into(), item.into()).into()
}
