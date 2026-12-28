// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Nodes of fields: `node!(x: 1, y: 2)` is short for `node!((x, y) { emit { x: 1, y: 2 } })`, and a field that is a node
//! of its own stands beside the outputs (spec §3.7).

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::{Ident, Type, Visibility};

use lithia_parsing::hosted::{FieldSpec, OutputSpec};
use lithia_parsing::input::{Form, NodeInput, OptionArg};
use lithia_parsing::layout::{Role, handle_type, role_of, with_option, with_type};
use lithia_parsing::names::{nested_shown, pascal};
use lithia_parsing::site::{Inferred, Naming, field_call};
use lithia_parsing::syntax::combine;

use super::creation::Creation;
use super::emitted_pieces::{Analysis, analysed};
use super::hosted::{EmitScan, nested_path, out_token, sub_graph_of};
use super::keyed::{KeyArg, detectors};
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
    let roles: Vec<FieldRole> = roles_of(fields);
    let held: Vec<String> = match target {
        SubGraphTarget::Named { fields: Some(inferred), .. } => inferred
            .iter()
            .filter(|found: &&Inferred| found.path.len() == 1 && found.named)
            .map(|found: &Inferred| found.path[0].clone())
            .collect(),
        _ => Vec::new(),
    };
    let written: Fields<'_> = Fields { target, held };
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
    match key {
        Some(key) => keyed(fields, &roles, &nodes, &written, site, chains, key),
        None => Ok(unkeyed(fields, &roles, &nodes, &written, site, chains)),
    }
}

/// The expansion without a key.
fn unkeyed(
    fields: &[FieldSpec],
    roles: &[FieldRole],
    nodes: &[TokenStream],
    written: &Fields<'_>,
    site: &TokenStream,
    chains: &OptionChains,
) -> TokenStream {
    let mut before: Vec<TokenStream> = Vec::new();
    let mut handles: Vec<TokenStream> = Vec::new();
    let mut after: Vec<TokenStream> = Vec::new();
    for (index, (field, (role, node))) in fields.iter().zip(roles.iter().zip(nodes)).enumerate() {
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
    let (declared, host): (TokenStream, TokenStream) = match handles.is_empty() {
        true => (TokenStream::new(), source_of(&quote!(()), &chains.creation)),
        false => (outputs_token(), host_of(chains)),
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
    quote! {{
        #site
        #declared
        #(#before)*
        let __lithia_host = #host;
        #(#handles)*
        #(#after)*
        #sub_graph
    }}
}

/// The expansion with a key, which finds the node again with all its outputs, so that each field is one (spec §4.7).
fn keyed(
    fields: &[FieldSpec],
    roles: &[FieldRole],
    nodes: &[TokenStream],
    written: &Fields<'_>,
    site: &TokenStream,
    chains: &OptionChains,
    key: &KeyArg,
) -> syn::Result<TokenStream> {
    if let Some(at) = roles.iter().position(|role: &FieldRole| *role != FieldRole::Output) {
        let name: &Ident = &fields[at].name;
        let why: &str = if roles[at] == FieldRole::NodeAfterHost { ", which reads an earlier field," } else { "" };
        let message: String = format!(
            "`key` keeps a node together with its outputs, and the field `{name}`{why} is a node of its own; \
             give that node its own `key`, or make it beside this one"
        );
        return Err(syn::Error::new_spanned(key.span_token(), message));
    }
    let outputs: Vec<OutputSpec> = fields.iter().map(|field: &FieldSpec| written.as_output(field)).collect();
    let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
    for input in fields.iter().filter_map(input_of) {
        visit_captures(&input, &mut captures);
    }
    let Analysis { names, self_class, .. }: Analysis = analysed(captures);
    let declared: TokenStream = outputs_token();
    let values: Vec<TokenStream> = fields
        .iter()
        .zip(nodes)
        .enumerate()
        .map(|(index, (field, node)): (usize, (&FieldSpec, &TokenStream))| -> TokenStream {
            let (evaluated, at): (TokenStream, Span) = (evaluated(index, field, node), start_of(field));
            let (value, token): (Ident, Ident) = (value_token(index, field), out_token(index));
            let lithia: TokenStream = crate::krate::lithia_at(at);
            quote_spanned!(at=> #evaluated #lithia::__private::is_output(&#value, #token);)
        })
        .collect();
    let host: TokenStream = host_of(chains);
    let creation: Creation<'_> = Creation {
        site,
        dependencies: TokenStream::new(),
        detectors: detectors(&names, self_class.is_some()),
        source: true,
        outputs: Some(&outputs),
        create: quote!(#declared #(#values)* #host),
    };
    Ok(creation.expand(Some(key), chains, written.target))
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
fn host_of(chains: &OptionChains) -> TokenStream {
    let (lithia, options): (TokenStream, &TokenStream) = (crate::krate::lithia(), &chains.creation);
    quote!(#lithia::__private::source_of_fields(&__LITHIA_SITE, __lithia_fields, #options))
}

/// The input `node!` reads of a field's form; `None` where it refuses it, which its own `node!` says.
fn input_of(field: &FieldSpec) -> Option<NodeInput> {
    syn::parse2::<NodeInput>(field.form.clone()).ok()
}

/// What each field is. A field that names an earlier one reads its handle, which an output has once the node is made; so
/// that field and all after it are made then, one by one, which keeps the order they are written in.
fn roles_of(fields: &[FieldSpec]) -> Vec<FieldRole> {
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
                Some(input) if is_value(&input, field) => FieldRole::Output,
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
        let form: TokenStream = match (self.target, role_of(&field.form)) {
            (SubGraphTarget::Named { path, .. }, Role::Graph(tokens)) => {
                let nested: TokenStream = nested_path(path, &field.name).map_err(|why: String| {
                    let message: String = format!("this sub-graph has no type of its own: {why}; name the field apart");
                    syn::Error::new_spanned(&field.name, message)
                })?;
                let shown: String = nested_shown(outer, &field_name).unwrap_or(joined);
                with_option(with_type(tokens, &nested), quote!(__lithia_name: (#shown, #field_path)))
            }
            (_, Role::Graph(tokens)) => with_option(tokens, quote!(__lithia_name: (#joined, #field_path))),
            // A field written `x: node!(5u32)` is that `node!`'s input, so the node it makes is named by the field,
            // rather than as a call of the file no `let` binds (spec §4.3).
            _ => {
                let form: TokenStream =
                    field_call(&field.form).map_or_else(|| field.form.clone(), |call: syn::Macro| call.tokens);
                // A typed field gives its type to its node, whose value takes it where its own type is open, as
                // `z: String = "z".into()` (spec §3.7).
                let holds: Option<TokenStream> =
                    self.value_type(field).map(|ty: Type| quote!(, __lithia_holds: ::core::marker::PhantomData::<#ty>));
                let output: Option<TokenStream> = (role == FieldRole::Output).then(|| quote!(, __lithia_field: ()));
                with_option(form, quote!(__lithia_name: (#joined, #field_path) #holds #output))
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

    /// The field as the output it is short for.
    fn as_output(&self, field: &FieldSpec) -> OutputSpec {
        let options: Vec<OptionArg> = input_of(field).map(|input: NodeInput| input.options).unwrap_or_default();
        let given =
            |name: &str| -> Option<&OptionArg> { options.iter().find(|option: &&OptionArg| option.name == name) };
        OutputSpec {
            vis: field.vis.clone(),
            name: field.name.clone(),
            ty: self.value_type(field),
            init: None,
            equals: given("equals").and_then(|option: &OptionArg| option.value.clone()),
            no_equals: given("no_equals").is_some(),
            resilience: None,
            disposed: given("disposed").and_then(|option: &OptionArg| option.value.clone()),
        }
    }
}
