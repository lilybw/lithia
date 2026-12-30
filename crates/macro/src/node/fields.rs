// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes of fields: `node!(x: 1, y: 2)` is short for `node!((x, y) { emit { x: 1, y: 2 } })`, and a field that is a node
//! of its own stands beside the outputs (spec §3.7).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::{Expr, Ident, PathSegment, Type, Visibility};

use lithia_parsing::hosted::FieldSpec;
use lithia_parsing::input::{Form, NodeInput, OptionArg};
use lithia_parsing::layout::{Role, handle_type, role_of, with_option, with_type};
use lithia_parsing::names::{nested_shown, pascal};
use lithia_parsing::site::{Inferred, Naming, field_call};
use lithia_parsing::syntax::combine;

use super::hosted::{EmitScan, nested_path, sub_graph_of};
use super::keyed::{KeyArg, detectors, looked_up_first};
use super::options::OptionChains;
use super::source::source_of;
use super::target::SubGraphTarget;
use super::visit_captures;
use crate::captures::CaptureAnalyzer;

/// What a field is of its node.
#[derive(Clone, Copy, PartialEq)]
enum FieldRole {
    /// An output: its value is evaluated before the node is made, whose block emits it.
    Output,
    /// A node of its own, made where it is written.
    NodeInPlace,
    /// A node of its own from the first field that names an earlier one on, made once the outputs have handles.
    NodeAfterHost,
}

/// What the fields' nodes are named by, and the types their `let`s hold.
struct Fields<'a> {
    target: &'a SubGraphTarget,
    /// The fields written with a named type, `m: other::Size = made`: that type is what the field holds, not a
    /// node's value's (spec §4.3).
    held: Vec<String>,
    /// Whether the node of fields has a key, which its fields' nodes share.
    keyed: bool,
}

/// Expands a node of fields, evaluated and made in the order written: the values up to the first field that names an
/// earlier one are outputs of a host-node of `()`, which holds the node's options; the others are nodes (spec §3.7).
pub(super) fn expand_fields(
    fields: &[FieldSpec],
    site: &TokenStream,
    chains: &OptionChains,
    key: Option<&KeyArg>,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let roles: Vec<FieldRole> = roles_of(fields, key.is_some());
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
        .zip(&roles)
        .map(|(field, role): (&FieldSpec, &FieldRole)| {
            written.node_of(field, *role).unwrap_or_else(|error: syn::Error| {
                combine(&mut errors, error);
                TokenStream::new()
            })
        })
        .collect();
    if let Some(errors) = errors {
        return Err(errors);
    }
    let mut before: Vec<TokenStream> = Vec::new();
    let mut handles: Vec<TokenStream> = Vec::new();
    let mut after: Vec<TokenStream> = Vec::new();
    for (index, (field, (role, node))) in fields.iter().zip(roles.iter().zip(&nodes)).enumerate() {
        match role {
            FieldRole::Output => {
                before.push(evaluated(index, field, node));
                // Placed at the form throughout, where rustc points at a mismatch.
                let (value, host): (Ident, TokenStream) = (value_token(index, field), quote!(__lithia_host));
                let handle: TokenStream = quote_spanned!(start_of(field)=> (#value).__lithia_handle(&#host));
                handles.push(written.bound(field, &handle));
            }
            FieldRole::NodeInPlace => before.push(written.bound(field, node)),
            FieldRole::NodeAfterHost => after.push(written.bound(field, node)),
        }
    }
    // Each links itself to the host-node, which it fails with, as its `resilience` says.
    let linked: Vec<TokenStream> = fields
        .iter()
        .zip(&roles)
        .filter(|(field, role): &(&FieldSpec, &FieldRole)| **role != FieldRole::Output && fails_with_the_host(field))
        .map(|(field, _): (&FieldSpec, &FieldRole)| link_of(field))
        .collect();
    let (declared, host): (TokenStream, TokenStream) = match handles.is_empty() {
        true => (TokenStream::new(), plain_host(key.is_some(), chains, !linked.is_empty())),
        false => (outputs_token(), host_of(chains, !linked.is_empty())),
    };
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
        #declared
        #(#before)*
        let __lithia_host = #host;
        #(#handles)*
        #(#after)*
        #(#linked)*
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

/// The host-node of a node of fields that has no outputs, found again by its key (spec §4.7).
fn plain_host(keyed: bool, chains: &OptionChains, links: bool) -> TokenStream {
    let name: Ident = shared_key();
    let found: Option<TokenStream> = keyed.then(|| {
        let key: KeyArg = KeyArg::Shared(syn::parse_quote!(#name));
        looked_up_first(&key, &chains.binding, &detectors(&[], false, &HashSet::new()), &quote!(&[]))
    });
    let lithia: TokenStream = crate::krate::lithia();
    let outputs: TokenStream = if links { quote!(#lithia::__private::BesideFieldsThatFail(())) } else { quote!(()) };
    let made: TokenStream = source_of(&quote!(()), &chains.creation, &outputs);
    quote!({ #found #made })
}

/// The internal name of the evaluated value of field `index`, placed at its form, where rustc points at a mismatch.
fn value_token(index: usize, field: &FieldSpec) -> Ident {
    format_ident!("__lithia_field_{}", index, span = start_of(field))
}

/// Declares the outputs the fields add to.
fn outputs_token() -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    quote!(let __lithia_fields = #lithia::__private::FieldOutputs::none();)
}

/// Evaluates field `index`, whose `node!` is `node`, and adds it to the outputs.
fn evaluated(index: usize, field: &FieldSpec, node: &TokenStream) -> TokenStream {
    let value: Ident = value_token(index, field);
    quote_spanned!(spanned_at(field)=> let (#value, __lithia_fields) = #node.__lithia_add_to(__lithia_fields);)
}

/// The creation call of the host-node whose block emits the fields that are outputs.
fn host_of(chains: &OptionChains, links: bool) -> TokenStream {
    let (lithia, options): (TokenStream, &TokenStream) = (crate::krate::lithia(), &chains.creation);
    let declared: TokenStream =
        if links { quote!(#lithia::__private::BesideFieldsThatFail) } else { quote!(::core::convert::identity) };
    quote!(#lithia::__private::source_of_fields(&__LITHIA_SITE, __lithia_fields, #options, #declared))
}

/// Links the node of `field` to the host-node.
fn link_of(field: &FieldSpec) -> TokenStream {
    let (lithia, name, at): (TokenStream, &Ident, Span) = (crate::krate::lithia(), &field.name, spanned_at(field));
    quote_spanned!(at=> #lithia::__private::link_field_to_host(&#name, &__lithia_host);)
}

/// Whether the field is a value that gives a `resilience` other than `COMPLETE`, and so may fail with its host-node; a
/// node's own `resilience`, that of a derived node, is about its parents (spec §9.2).
fn fails_with_the_host(field: &FieldSpec) -> bool {
    let is_complete = |value: &Expr| -> bool {
        let last: Option<&PathSegment> = match value {
            Expr::Path(path) => path.path.segments.last(),
            _ => None,
        };
        last.is_some_and(|last: &PathSegment| last.ident == "COMPLETE")
    };
    field_call(&field.form).is_none()
        && !matches!(role_of(&field.form), Role::Graph(_))
        && input_of(field).is_some_and(|input: NodeInput| {
            matches!(input.form(), Ok(Form::Source(_) | Form::AsyncSource(_)))
                && input.options.iter().any(|option: &OptionArg| {
                    option.name == "resilience" && !option.value.as_ref().is_some_and(is_complete)
                })
        })
}

/// The input `node!` reads of a field's form; `None` where it refuses it, which its own `node!` says.
fn input_of(field: &FieldSpec) -> Option<NodeInput> {
    syn::parse2::<NodeInput>(field.form.clone()).ok()
}

/// What each field is. A field that names an earlier one reads its handle, which an output has once the node is made; so
/// that field and all after it are made then, one by one, which keeps the order they are written in. The fields of a
/// `keyed` node are each found again by its key, and compared with the value given last, as a node alone is (spec §4.7).
fn roles_of(fields: &[FieldSpec], keyed: bool) -> Vec<FieldRole> {
    let names: Vec<&Ident> = fields.iter().map(|field: &FieldSpec| &field.name).collect();
    let mut after_host: bool = false;
    fields
        .iter()
        .enumerate()
        .map(|(index, field): (usize, &FieldSpec)| -> FieldRole {
            let input: Option<NodeInput> = input_of(field);
            after_host |= input.as_ref().is_some_and(|input: &NodeInput| names_any(input, field, &names[..index]));
            match input {
                _ if after_host => FieldRole::NodeAfterHost,
                Some(input) if !keyed && is_value(&input, field) => FieldRole::Output,
                _ => FieldRole::NodeInPlace,
            }
        })
        .collect()
}

/// Whether the form is a value or a future, and no node of its own: `node!(…)`, a derived node, a sub-graph or a body
/// that emits (spec §3.7); nor one with a key of its own, which is found again apart from the others (spec §4.7).
fn is_value(input: &NodeInput, field: &FieldSpec) -> bool {
    let keyed: bool = input.options.iter().any(|option: &OptionArg| option.name == "key");
    if keyed || input.hosted.is_some() || field_call(&field.form).is_some() {
        return false;
    }
    match input.form() {
        Ok(Form::Source(value)) => EmitScan::of(value).first.is_none(),
        Ok(Form::AsyncSource(block)) => EmitScan::of_block(&block.block).first.is_none(),
        _ => false,
    }
}

/// Whether the field's form names one of `names`, as a `node!` captures a name.
fn names_any(input: &NodeInput, field: &FieldSpec, names: &[&Ident]) -> bool {
    let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
    visit_captures(input, &mut captures);
    names.iter().any(|name: &&Ident| {
        captures.found.iter().any(|found: &Ident| found.unraw() == name.unraw())
            // What is written like a constant is no capture (spec §4.2), so any use of it counts.
            || (!is_lowercase(name) && has_ident(field.form.clone(), name))
    })
}

/// Whether `name` starts as a variable's does.
fn is_lowercase(name: &Ident) -> bool {
    name.unraw().to_string().trim_start_matches('_').starts_with(char::is_lowercase)
}

/// Whether `tokens` hold `name` anywhere.
fn has_ident(tokens: TokenStream, name: &Ident) -> bool {
    tokens.into_iter().any(|tree: TokenTree| match tree {
        TokenTree::Ident(ident) => ident.unraw() == name.unraw(),
        TokenTree::Group(group) => has_ident(group.stream(), name),
        _ => false,
    })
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
    fn node_of(&self, field: &FieldSpec, role: FieldRole) -> syn::Result<TokenStream> {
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
                // A `node!` written there takes the options it takes anywhere.
                let value: Option<TokenStream> =
                    field_call(&field.form).is_none().then(|| quote!(, __lithia_field: ()));
                let output: Option<TokenStream> = (role == FieldRole::Output).then(|| quote!(, __lithia_output: ()));
                with_option(form, quote!(__lithia_name: (#joined, #field_path) #holds #value #output #key))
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
