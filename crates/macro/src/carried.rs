// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The attributes the types lithia generates carry: those `types!(…)` is given, then those lithia's ecosystem
//! adds where the compiled crate depends on its crates (spec §4.3).

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Attribute, Meta, Path, Token};

/// Why `types!(…)` refuses input that is not attributes.
pub(crate) const NOT_ATTRIBUTES: &str = "lithia::types!() takes only attributes, which it puts on every type it \
                                         defines, as `#[derive(PartialEq)]`; it reads the module it stands in";

/// Why `types!(…)` refuses `#[cfg]`.
const CFG: &str = "lithia::types!() puts no `#[cfg]` on its types, whose impls it writes apart from them; put it on \
                   the call, `#[cfg(…)] lithia::types!(…);`";

/// Why `types!(…)` refuses to derive `Default`.
const DEFAULT: &str = "the types lithia::types!() defines cannot derive `Default`: a derive asks it of their kind, \
                       and no kind has a value; implement it by hand where a type holds values, as \
                       `impl Default for Pos<DTO>`";

/// The ecosystem's attributes as an item carries them, `#[derive(::linbo::Schema)]`, of those `found`.
pub(crate) fn ecosystem(found: &[lithia_ecosystem::Attribute]) -> TokenStream {
    found
        .iter()
        .filter_map(|attribute: &lithia_ecosystem::Attribute| attribute.as_str().parse::<TokenStream>().ok())
        .map(|meta: TokenStream| quote!(#[#meta]))
        .collect()
}

/// The ecosystem's attributes for the crate being compiled, which its `Cargo.toml` asks for.
pub(crate) fn compiled() -> TokenStream {
    ecosystem(&lithia_ecosystem::compiled())
}

/// The attributes `types!(…)` is given, as it puts them on every type it defines, and an error for each it refuses:
/// `#[cfg]` and a derive of `Default`. A derive of `Clone` or `Debug`, which the types have already, is left out.
pub(crate) fn given(input: TokenStream) -> (TokenStream, TokenStream) {
    let attributes: Vec<Attribute> = match Attribute::parse_outer.parse2(input.clone()) {
        Ok(attributes) => attributes,
        Err(_) => {
            let at: Span =
                input.into_iter().next().map_or_else(Span::call_site, |tree: proc_macro2::TokenTree| tree.span());
            return (TokenStream::new(), syn::Error::new(at, NOT_ATTRIBUTES).to_compile_error());
        }
    };
    let (mut kept, mut refused): (TokenStream, Vec<syn::Error>) = (TokenStream::new(), Vec::new());
    for attribute in attributes {
        if let Some(meta) = carried(&attribute.meta, &mut refused) {
            kept.extend(quote!(#[#meta]));
        }
    }
    (kept, refused.iter().map(syn::Error::to_compile_error).collect())
}

/// What a generated type carries of `meta`: it as written, a derive without `Clone` and `Debug`, or nothing where
/// that leaves nothing; an error in `refused` for each part it cannot carry. `cfg_attr`'s are read alike.
fn carried(meta: &Meta, refused: &mut Vec<syn::Error>) -> Option<TokenStream> {
    if meta.path().is_ident("cfg") {
        refused.push(syn::Error::new_spanned(meta.path(), CFG));
        return None;
    }
    let Meta::List(list) = meta else { return Some(meta.to_token_stream()) };
    // What does not parse is kept as written, for rustc to report.
    if list.path.is_ident("derive")
        && let Ok(paths) = Punctuated::<Path, Token![,]>::parse_terminated.parse2(list.tokens.clone())
    {
        let mut derived: Vec<&Path> = Vec::new();
        for path in &paths {
            if standard(path, "default", "Default") {
                refused.push(syn::Error::new_spanned(path, DEFAULT));
            } else if !standard(path, "clone", "Clone") && !standard(path, "fmt", "Debug") {
                // `Clone` and `Debug` the types implement already, and a derive of them would conflict (spec §4.3).
                derived.push(path);
            }
        }
        let derive: &Path = &list.path;
        return (!derived.is_empty()).then(|| quote!(#derive(#(#derived),*)));
    }
    if list.path.is_ident("cfg_attr")
        && let Ok(parts) = Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())
        && parts.len() > 1
    {
        let mut parts: syn::punctuated::IntoIter<Meta> = parts.into_iter();
        let predicate: Option<Meta> = parts.next();
        let inner: Vec<TokenStream> = parts.filter_map(|part: Meta| carried(&part, refused)).collect();
        let cfg_attr: &Path = &list.path;
        return (!inner.is_empty()).then(|| quote!(#cfg_attr(#predicate, #(#inner),*)));
    }
    Some(meta.to_token_stream())
}

/// Whether `path` names the standard library's `name` in its module `module`: `Debug`, `fmt::Debug`,
/// `std::fmt::Debug` or `core::fmt::Debug`.
fn standard(path: &Path, module: &str, name: &str) -> bool {
    let segments: Vec<String> =
        path.segments.iter().map(|segment: &syn::PathSegment| segment.ident.to_string()).collect();
    match segments.as_slice() {
        [last] => path.leading_colon.is_none() && last == name,
        [parent, last] => path.leading_colon.is_none() && parent == module && last == name,
        [root, parent, last] => (root == "std" || root == "core") && parent == module && last == name,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `types!(…)` keeps of `input`, and the messages of what it refuses.
    fn read(input: TokenStream) -> (String, Vec<String>) {
        let (kept, refused): (TokenStream, TokenStream) = given(input);
        let messages: Vec<String> = refused
            .into_iter()
            .filter_map(|tree: proc_macro2::TokenTree| match tree {
                proc_macro2::TokenTree::Group(group) => syn::parse2::<syn::LitStr>(group.stream()).ok(),
                _ => None,
            })
            .map(|message: syn::LitStr| message.value())
            .collect();
        (kept.to_string().replace(' ', ""), messages)
    }

    #[test]
    fn given_attributes_are_kept_as_written_without_the_derives_the_types_have() {
        let (kept, refused): (String, Vec<String>) = read(
            quote!(#[derive(PartialEq, Eq, Hash, Debug)] #[derive(Clone)] #[doc = "Shared."] #[allow(missing_docs)]),
        );
        assert_eq!(kept, "#[derive(PartialEq,Eq,Hash)]#[doc=\"Shared.\"]#[allow(missing_docs)]");
        assert!(refused.is_empty());
        let (kept, _): (String, Vec<String>) =
            read(quote!(#[derive(std::fmt::Debug, core::clone::Clone, fmt::Debug, my::Debug, ::std::fmt::Debug)]));
        assert_eq!(kept, "#[derive(my::Debug)]");
        let (kept, _): (String, Vec<String>) = read(quote! {
            #[cfg_attr(feature = "x", derive(Debug), derive(Hash))]
            #[cfg_attr(test, derive(Clone))]
            #[cfg_attr(a, cfg_attr(b, derive(Eq, Debug)))]
        });
        assert_eq!(kept, "#[cfg_attr(feature=\"x\",derive(Hash))]#[cfg_attr(a,cfg_attr(b,derive(Eq)))]");
    }

    #[test]
    fn a_cfg_a_default_derive_and_anything_but_attributes_are_refused() {
        let (kept, refused): (String, Vec<String>) =
            read(quote!(#[cfg(test)] #[derive(PartialEq, Default)] #[cfg_attr(unix, cfg(test))] #[repr(C)]));
        assert_eq!(kept, "#[derive(PartialEq)]#[repr(C)]");
        assert_eq!(refused, [CFG, DEFAULT, CFG]);
        assert_eq!(read(quote!(Pos)).1, [NOT_ATTRIBUTES]);
        assert_eq!(read(quote!(#![allow(dead_code)])).1, [NOT_ATTRIBUTES]);
        assert_eq!(read(quote!(#[derive(PartialEq)] ;)).1, [NOT_ATTRIBUTES]);
    }

    #[test]
    fn the_ecosystems_attributes_are_written_as_an_item_carries_them() {
        let manifest: &str = "[dependencies]\nlinbo = { version = \"0.1\", optional = true }\n";
        let found: Vec<lithia_ecosystem::Attribute> = lithia_ecosystem::attributes(manifest, None).expect("TOML");
        assert_eq!(
            ecosystem(&found).to_string().replace(' ', ""),
            "#[cfg_attr(feature=\"linbo\",derive(::linbo::Schema))]"
        );
    }
}
