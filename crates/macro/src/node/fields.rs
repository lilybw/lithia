// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes of fields: each field of `node!(x: 1, y: 2)` is a node of its own, as `node!(1)` and `node!(2)` are, beside one
//! of `()` for the whole (spec §3.7).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::{Ident, Type, Visibility};

use lithia_parsing::hosted::FieldSpec;
use lithia_parsing::layout::{Role, handle_type, role_of, with_option, with_type};
use lithia_parsing::names::{nested_shown, pascal};
use lithia_parsing::site::{Inferred, Naming, field_call};
use lithia_parsing::syntax::combine;

use super::hosted::{nested_path, sub_graph_of};
use super::keyed::{KeyArg, detectors, looked_up_first};
use super::options::OptionChains;
use super::source::source_of;
use super::target::SubGraphTarget;

/// What the fields' nodes are named by, and the types their `let`s hold.
struct Fields<'a> {
    target: &'a SubGraphTarget,
    /// The fields written with a named type, `m: other::Size = made`: that type is what the field holds, not a
    /// node's value's (spec §4.3).
    held: Vec<String>,
    /// Whether the node of fields has a key, which its fields' nodes share.
    keyed: bool,
}

/// Expands a node of fields, evaluated and made in the order written; that of the whole takes the whole's options (spec
/// §3.7).
pub(super) fn expand_fields(
    fields: &[FieldSpec],
    site: &TokenStream,
    chains: &OptionChains,
    key: Option<&KeyArg>,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let held: Vec<String> = match target {
        SubGraphTarget::Named { fields: Some(inferred), .. } => inferred
            .iter()
            .filter(|found: &&Inferred| found.path.len() == 1 && found.named)
            .map(|found: &Inferred| found.path[0].clone())
            .collect(),
        _ => Vec::new(),
    };
    let written: Fields<'_> = Fields { target, held, keyed: key.is_some() };
    let mut errors: Option<syn::Error> = None;
    let nodes: Vec<TokenStream> = fields
        .iter()
        .map(|field: &FieldSpec| {
            written.node_of(field).map(|node: TokenStream| written.bound(field, &node)).unwrap_or_else(
                |error: syn::Error| {
                    combine(&mut errors, error);
                    TokenStream::new()
                },
            )
        })
        .collect();
    if let Some(errors) = errors {
        return Err(errors);
    }
    let host: TokenStream = host_of_fields(key.is_some(), chains);
    let vis: Vec<&Visibility> = fields.iter().map(|field: &FieldSpec| &field.vis).collect();
    let names: Vec<&Ident> = fields.iter().map(|field: &FieldSpec| &field.name).collect();
    // Each value is its field's binding, placed at the field's form, where rustc points at a mismatch.
    let values: Vec<TokenStream> = fields
        .iter()
        .map(|field: &FieldSpec| -> TokenStream {
            let mut value: Ident = field.name.clone();
            if let Some(first) = field.form.clone().into_iter().next() {
                value.set_span(field.name.span().located_at(first.span()));
            }
            quote!(#value)
        })
        .collect();
    let sub_graph: TokenStream = sub_graph_of(&vis, &names, &values, written.target);
    let shared: Option<TokenStream> = key.map(shared_key_binding);
    Ok(quote! {{
        #site
        #shared
        #(#nodes)*
        let __lithia_host = #host;
        #sub_graph
    }})
}

/// The name a keyed node of fields binds its key to, evaluated once, for its nodes.
fn shared_key() -> Ident {
    // Without the prefix of the expansion's own names, which each field's `node!` takes for its own.
    Ident::new("store_key", Span::mixed_site())
}

/// Evaluates the key of a node of fields.
fn shared_key_binding(key: &KeyArg) -> TokenStream {
    let (name, value): (Ident, TokenStream) = (shared_key(), key.value());
    quote!(let #name = #value.share();)
}

/// The host-node of a node of fields, found again by its key (spec §4.7).
fn host_of_fields(keyed: bool, chains: &OptionChains) -> TokenStream {
    let name: Ident = shared_key();
    let found: Option<TokenStream> = keyed.then(|| {
        let key: KeyArg = KeyArg::Shared(syn::parse_quote!(#name));
        looked_up_first(&key, &chains.binding, &detectors(&[], false, &HashSet::new()), &quote!(&[]))
    });
    let made: TokenStream = source_of(&quote!(()), &chains.creation, &quote!(()));
    quote!({ #found #made })
}

/// Where the field's form starts, its `node!` included.
fn start_of(field: &FieldSpec) -> Span {
    field.form.clone().into_iter().next().map_or(field.name.span(), |tree: TokenTree| tree.span())
}

/// Where the field's node is made: at its form where its type is written, which a mismatch points at, else at its name.
fn spanned_at(field: &FieldSpec) -> Span {
    if field.ty.is_some() { start_of(field) } else { field.name.span() }
}

impl Fields<'_> {
    /// The type of the field's value, where the field writes it, alone or in its handle's type.
    fn value_type(&self, field: &FieldSpec) -> Option<Type> {
        self.held_type(field).filter(|ty: &Type| !matches!(ty, Type::Infer(_)))
    }

    /// The `node!` of a field, given its name and node path, those of its outer with the field's: `MakeRectW` and
    /// `make@rect.w`; and a nested named type its type's, `pos::Size` (spec §4.3).
    fn node_of(&self, field: &FieldSpec) -> syn::Result<TokenStream> {
        let Naming { name: outer, path, .. }: &Naming = self.target.naming();
        let field_name: String = field.name.unraw().to_string();
        let field_path: String = format!("{path}.{field_name}");
        let joined: String = format!("{outer}{}", pascal(&field_name));
        let key: Option<TokenStream> = self.keyed.then(|| {
            let name: Ident = shared_key();
            quote!(, __lithia_key: #name)
        });
        let form: TokenStream = match (self.target, role_of(&field.form)) {
            (SubGraphTarget::Named { path, .. }, Role::Graph(tokens)) => {
                let nested: TokenStream = nested_path(path, &field.name).map_err(|why: String| {
                    let message: String = format!("this sub-graph has no type of its own: {why}; name the field apart");
                    syn::Error::new_spanned(&field.name, message)
                })?;
                let shown: String = nested_shown(outer, &field_name).unwrap_or(joined);
                with_option(with_type(tokens, &nested), quote!(__lithia_name: (#shown, #field_path) #key))
            }
            (_, Role::Graph(tokens)) => with_option(tokens, quote!(__lithia_name: (#joined, #field_path) #key)),
            // A field written `x: node!(5u32)` is that `node!`'s input, so the node it makes is named by the field,
            // rather than as a call of the file no `let` binds (spec §4.3).
            _ => {
                let form: TokenStream =
                    field_call(&field.form).map_or_else(|| field.form.clone(), |call: syn::Macro| call.tokens);
                // A typed field gives its type to its node, whose value takes it where its own type is open, as
                // `z: String = "z".into()` (spec §3.7).
                let holds: Option<TokenStream> =
                    self.value_type(field).map(|ty: Type| quote!(, __lithia_holds: ::core::marker::PhantomData::<#ty>));
                with_option(form, quote!(__lithia_name: (#joined, #field_path) #holds #key))
            }
        };
        let lithia: TokenStream = crate::krate::lithia_at(spanned_at(field));
        Ok(quote_spanned!(spanned_at(field)=> #lithia::node!(#form)))
    }

    /// Binds the field's name to `handle`, checked to be what the field's type says. A named type's field owns its handle,
    /// so a reference to one is cloned; an unnamed sub-graph's struct holds a `'static` reference (spec §4.3).
    fn bound(&self, field: &FieldSpec, handle: &TokenStream) -> TokenStream {
        let (name, at): (&Ident, Span) = (&field.name, spanned_at(field));
        let lithia: TokenStream = crate::krate::lithia_at(at);
        // A typed field's node holds its type, whatever node its form makes; a mismatch points at its value.
        let checked: TokenStream = match self.held_type(field) {
            Some(ty) => quote_spanned!(at=> #lithia::__private::typed_field::<#ty, _>(#handle)),
            None => handle.clone(),
        };
        let owned: TokenStream = match self.target {
            SubGraphTarget::Named { .. } => quote_spanned!(at=> #lithia::__private::owned(#checked)),
            SubGraphTarget::Local(..) => checked,
        };
        match field.ty.as_ref().filter(|ty: &&Type| handle_type(ty).is_some()) {
            // A handle's type written at a field is its node's, and its argument the value's (spec §4.3).
            Some(handle) => quote_spanned!(at=> let #name: #handle = #owned;),
            None => quote_spanned!(at=> let #name = #owned;),
        }
    }

    /// The type the field's node is checked to hold, `_` too.
    fn held_type(&self, field: &FieldSpec) -> Option<Type> {
        match (&field.ty, field.ty.as_ref().and_then(handle_type)) {
            (Some(_), Some((_, value))) => value,
            (Some(ty), None) if !self.held.contains(&field.name.unraw().to_string()) => Some(ty.clone()),
            _ => None,
        }
    }
}
