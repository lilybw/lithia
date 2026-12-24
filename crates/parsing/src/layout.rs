// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a sub-graph's named type holds, read from its `node!` input: the host-node's handle and each
//! sub-node's, by what its form makes ([spec §3.7], [§4.3]).
//!
//! [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
//! [§4.3]: https://lilybw.com/lithia/spec/#43-site

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::{Expr, GenericArgument, Ident, PathArguments, Type, Visibility};

use crate::hosted::HostForm;
use crate::input::{Form, NodeInput};
use crate::site::{Inferred, InferredHandle};
use crate::syntax::ungroup_all;

/// Which handle a node is held by in a named type, `Pos`, which decides what each of its views holds
/// ([spec §3.3](https://lilybw.com/lithia/spec/#33-nodes-and-views)).
#[derive(Clone)]
pub enum Role {
    /// A source node's handle, `SourceHandle<T>`.
    Source,
    /// A derived node's handle, `DerivedHandle<T>`.
    Derived,
    /// An accessor, `Accessor<T>`.
    Accessor,
    /// A nested sub-graph, a named type of its own; the tokens of the `node!` input that makes it.
    Graph(TokenStream),
    /// A named sub-graph bound elsewhere, `Size`, by its type's path from the site's module, `Size` or
    /// `other::Size` ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
    Named(syn::Path),
}

/// One sub-node of a sub-graph: an output, or a field of a node of fields.
pub struct SubNodeSpec {
    /// Its visibility as written; `Inherited` where none is.
    pub vis: Visibility,
    /// Its name.
    pub name: Ident,
    /// Its value's type as written, if it is.
    pub ty: Option<Type>,
    /// The handle it is held by.
    pub role: Role,
    /// A nested sub-graph's own layout, where its input parses.
    pub nested: Option<Layout>,
    /// Why its file does not say its handle or its type, which `node!` reports at it
    /// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
    pub error: Option<String>,
}

/// The handles a sub-graph's named type holds: its host-node's, of type `host_ty`, and its sub-nodes'.
pub struct Layout {
    /// The host-node's handle: `Source` or `Derived`.
    pub host: Role,
    /// The host-node's own type, `|x|: T`; `()` where none is written.
    pub host_ty: Type,
    /// The sub-nodes, in the order they are declared.
    pub subs: Vec<SubNodeSpec>,
    /// Whether the sub-nodes are fields, of a node of fields, rather than outputs.
    pub fields: bool,
}

impl NodeInput {
    /// What a named type of this input holds, or `None` for an input that makes no sub-graph.
    pub fn layout(&self) -> Option<Layout> {
        let unit: Type = syn::parse_quote!(());
        let (host, outputs): (Role, &[crate::hosted::OutputSpec]) = match self.hosted.as_ref()? {
            HostForm::Fields(fields) => {
                let subs: Vec<SubNodeSpec> = fields
                    .iter()
                    .map(|field: &crate::hosted::FieldSpec| -> SubNodeSpec {
                        // A handle's type at a field, `x: DerivedHandle<u32> = d`, is its role and value's type.
                        let (role, ty): (Role, Option<Type>) =
                            match (role_of(&field.form), field.ty.as_ref().and_then(handle_type)) {
                                (Role::Graph(tokens), _) => (Role::Graph(tokens), field.ty.clone()),
                                (_, Some((role, value))) => (role, value),
                                (role, None) => (role, field.ty.clone()),
                            };
                        let nested: Option<Layout> = match &role {
                            Role::Graph(tokens) => nested(tokens),
                            _ => None,
                        };
                        SubNodeSpec { vis: field.vis.clone(), name: field.name.clone(), ty, role, nested, error: None }
                    })
                    .collect();
                return Some(Layout { host: Role::Source, host_ty: unit, subs, fields: true });
            }
            HostForm::Derived(outputs) => (Role::Derived, outputs),
            HostForm::Source(outputs, _) | HostForm::AsyncSource(outputs) => (Role::Source, outputs),
        };
        let subs: Vec<SubNodeSpec> = outputs
            .iter()
            .map(|output: &crate::hosted::OutputSpec| SubNodeSpec {
                vis: output.vis.clone(),
                name: output.name.clone(),
                ty: output.ty.clone(),
                role: host.clone(),
                nested: None,
                error: None,
            })
            .collect();
        Some(Layout { host, host_ty: self.ty.clone().unwrap_or(unit), subs, fields: false })
    }
}

/// The layout of a nested sub-graph's input, where it parses.
fn nested(tokens: &TokenStream) -> Option<Layout> {
    syn::parse2::<NodeInput>(tokens.clone()).ok().as_ref().and_then(NodeInput::layout)
}

impl Layout {
    /// Takes each field's handle, and its type where none is written, from `inferred`, what its site's file
    /// says of its fields ([spec §4.3]); a field the file says too little of keeps the error saying why.
    ///
    /// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
    pub fn infer(&mut self, inferred: &[Inferred]) {
        self.infer_under(&mut Vec::new(), inferred);
    }

    /// `infer` for the fields below `path`.
    fn infer_under(&mut self, path: &mut Vec<String>, inferred: &[Inferred]) {
        for sub in &mut self.subs {
            path.push(sub.name.unraw().to_string());
            if let Some(nested) = &mut sub.nested {
                nested.infer_under(path, inferred);
            } else if let Some(found) = inferred.iter().find(|found: &&Inferred| found.path == *path) {
                sub.role = match &found.handle {
                    InferredHandle::Source => Role::Source,
                    InferredHandle::Derived => Role::Derived,
                    InferredHandle::Accessor => Role::Accessor,
                    InferredHandle::Named(name) => Role::Named(
                        syn::parse_str::<syn::Path>(name)
                            .unwrap_or_else(|_: syn::Error| syn::Path::from(Ident::new_raw(name, Span::call_site()))),
                    ),
                };
                // A named type written at the field says its handle's value type, which takes its place.
                if sub.ty.is_none() || found.named {
                    sub.ty = found.ty.as_deref().and_then(|ty: &str| syn::parse_str::<Type>(ty).ok());
                }
                sub.error.clone_from(&found.error);
            }
            path.pop();
        }
    }
}

/// The handle a type names and its value's type, for `SourceHandle<T>`, `DerivedHandle<T>` and `Accessor<T>` by their
/// last segment: `lithia::DerivedHandle<u32>` is `Derived` of `u32`; the value's type is `None` where it is `_`.
pub fn handle_type(ty: &Type) -> Option<(Role, Option<Type>)> {
    let Type::Path(path) = ty else { return None };
    let last: &syn::PathSegment = path.path.segments.last().filter(|_: &&syn::PathSegment| path.qself.is_none())?;
    let role: Role = match last.ident.to_string().as_str() {
        "SourceHandle" => Role::Source,
        "DerivedHandle" => Role::Derived,
        "Accessor" => Role::Accessor,
        _ => return None,
    };
    let PathArguments::AngleBracketed(arguments) = &last.arguments else { return None };
    let mut arguments: syn::punctuated::Iter<'_, GenericArgument> = arguments.args.iter();
    let (Some(GenericArgument::Type(value)), None): (Option<&GenericArgument>, Option<&GenericArgument>) =
        (arguments.next(), arguments.next())
    else {
        return None;
    };
    Some((role, (!matches!(value, Type::Infer(_))).then(|| value.clone())))
}

/// The handle a field's form makes: a closure a derived node, a host-node form or a `node!` of one a
/// sub-graph, `x.accessor()` an accessor, anything else, or a form `node!` will refuse, a source node.
pub fn role_of(form: &TokenStream) -> Role {
    let input: NodeInput = match syn::parse2(form.clone()) {
        Ok(input) => input,
        // Only a host-node form declares a sub-node, so one refused for a sub-node named `node` makes a sub-graph
        // still, which `node!` refuses at that name (spec §4.6).
        Err(error) if names_node(&error) => return Role::Graph(form.clone()),
        Err(_) => return Role::Source,
    };
    if input.hosted.is_some() {
        return Role::Graph(form.clone());
    }
    match input.form() {
        Ok(Form::Derived(_)) => Role::Derived,
        Ok(Form::Source(value)) => match ungroup_all(value) {
            Expr::Macro(call) if crate::macros::is_node_macro(&call.mac.path) => role_of(&call.mac.tokens),
            Expr::MethodCall(call) if call.method == "accessor" && call.args.is_empty() => Role::Accessor,
            _ => Role::Source,
        },
        _ => Role::Source,
    }
}

/// Whether `error` refuses a field or an output named `node`.
fn names_node(error: &syn::Error) -> bool {
    let refused: [String; 2] =
        [crate::diagnostics::reserved_name("field"), crate::diagnostics::reserved_name("output")];
    error.clone().into_iter().any(|one: syn::Error| refused.contains(&one.to_string()))
}

/// `tokens`, a `node!` input, with the hidden option `__lithia_type: path` added to its options, so the
/// `node!` it is given to builds the named type at `path` ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
pub fn with_type(tokens: TokenStream, path: &TokenStream) -> TokenStream {
    with_option(tokens, quote::quote!(__lithia_type: #path))
}

/// `tokens`, a `node!` input, with `option`, as `name: value`, first among its options ([spec §3.2]).
/// `with_option(quote!(a: 1), quote!(__layer: l))` is `a: 1, { __layer: l }`.
///
/// [spec §3.2]: https://lilybw.com/lithia/spec/#32-options
pub fn with_option(tokens: TokenStream, option: TokenStream) -> TokenStream {
    let mut trees: Vec<TokenTree> = tokens.into_iter().collect();
    let len: usize = trees.len();
    // A group in braces after a comma, last, is the options' group, as `node!` reads it (spec §3.2).
    if let [.., TokenTree::Punct(comma), TokenTree::Group(group)] = trees.as_slice()
        && comma.as_char() == ','
        && group.delimiter() == Delimiter::Brace
    {
        let inner: TokenStream = group.stream();
        let merged: TokenStream = if inner.is_empty() { option } else { quote::quote!(#option, #inner) };
        let mut rebuilt: proc_macro2::Group = proc_macro2::Group::new(Delimiter::Brace, merged);
        rebuilt.set_span(group.span());
        trees[len - 1] = TokenTree::Group(rebuilt);
        return trees.into_iter().collect();
    }
    let comma: Option<TokenStream> = match trees.last() {
        Some(TokenTree::Punct(punct)) if punct.as_char() == ',' => None,
        _ => Some(quote::quote!(,)),
    };
    let mut out: TokenStream = trees.into_iter().collect();
    out.extend(comma);
    out.extend(quote::quote!({ #option }));
    out
}
