// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a sub-graph's named type holds, read from its `node!` input: the host-node's handle and each
//! sub-node's, by what its form makes (spec §3.7, §4.3).

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::{Expr, GenericArgument, Ident, PathArguments, Type, Visibility};

use crate::{Form, Handle, Hosted, Inferred, NodeInput, ungrouped};

/// Which handle a node is held by in a named type, `Pos`, which decides what each of its views holds (spec §3.3).
#[derive(Clone)]
pub enum Role {
    /// A source node, `SourceNode<T>`.
    Source,
    /// A derived node, `DerivedNode<T>`.
    Derived,
    /// An accessor, `Accessor<T>`.
    Accessor,
    /// A nested sub-graph, a named type of its own; the tokens of the `node!` input that makes it.
    Graph(TokenStream),
    /// A named sub-graph bound elsewhere, `Size`, by its type's path from the site's module, `Size` or
    /// `other::Size` (spec §4.3).
    Named(syn::Path),
}

/// One sub-node of a sub-graph: an output, or a field of a node of fields.
pub struct Sub {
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
    /// Why its file does not say its handle or its type, which `node!` reports at it (spec §4.6).
    pub error: Option<String>,
}

/// The handles a sub-graph's named type holds: its host-node's, of type `host_ty`, and its sub-nodes'.
pub struct Layout {
    /// The host-node's handle: `Source` or `Derived`.
    pub host: Role,
    /// The host-node's own type, `|x|: T`; `()` where none is written.
    pub host_ty: Type,
    /// The sub-nodes, in the order they are declared.
    pub subs: Vec<Sub>,
    /// Whether the sub-nodes are fields, of a node of fields, rather than outputs.
    pub fields: bool,
}

impl NodeInput {
    /// What a named type of this input holds, or `None` for an input that makes no sub-graph.
    pub fn layout(&self) -> Option<Layout> {
        let unit: Type = syn::parse_quote!(());
        let (host, outputs): (Role, &[crate::OutputSpec]) = match self.hosted.as_ref()? {
            Hosted::Fields(fields) => {
                let subs: Vec<Sub> = fields
                    .iter()
                    .map(|field: &crate::FieldSpec| -> Sub {
                        // A handle's type written at a field, `x: DerivedNode<u32> = d`, is its role and value's type.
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
                        Sub { vis: field.vis.clone(), name: field.name.clone(), ty, role, nested, error: None }
                    })
                    .collect();
                return Some(Layout { host: Role::Source, host_ty: unit, subs, fields: true });
            }
            Hosted::Derived(outputs) => (Role::Derived, outputs),
            Hosted::Source(outputs, _) | Hosted::AsyncSource(outputs) => (Role::Source, outputs),
        };
        let subs: Vec<Sub> = outputs
            .iter()
            .map(|output: &crate::OutputSpec| Sub {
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
    /// says of its fields (spec §4.3); a field the file says too little of keeps the error saying why.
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
                    Handle::Source => Role::Source,
                    Handle::Derived => Role::Derived,
                    Handle::Accessor => Role::Accessor,
                    Handle::Named(name) => Role::Named(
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

/// The handle a type names and its value's type, for `SourceNode<T>`, `DerivedNode<T>` and `Accessor<T>` by their
/// last segment: `lithia::DerivedNode<u32>` is `Derived` of `u32`; the value's type is `None` where it is `_`.
pub fn handle_type(ty: &Type) -> Option<(Role, Option<Type>)> {
    let Type::Path(path) = ty else { return None };
    let last: &syn::PathSegment = path.path.segments.last().filter(|_: &&syn::PathSegment| path.qself.is_none())?;
    let role: Role = match last.ident.to_string().as_str() {
        "SourceNode" => Role::Source,
        "DerivedNode" => Role::Derived,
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
        Ok(Form::Source(value)) => match ungrouped(value) {
            Expr::Macro(call) if crate::is_node_macro(&call.mac.path) => role_of(&call.mac.tokens),
            Expr::MethodCall(call) if call.method == "accessor" && call.args.is_empty() => Role::Accessor,
            _ => Role::Source,
        },
        _ => Role::Source,
    }
}

/// Whether `error` refuses a field or an output named `node`.
fn names_node(error: &syn::Error) -> bool {
    let refused: [String; 2] = [crate::reserved_name("field"), crate::reserved_name("output")];
    error.clone().into_iter().any(|one: syn::Error| refused.contains(&one.to_string()))
}

/// The name of a nested sub-graph's type, its field's name in PascalCase: `size` is `Size`; why it
/// has none where that is empty, as for `__`, or `Self`, as for `self_`.
pub fn nested_name(field: &Ident) -> Result<Ident, String> {
    nested_text(&field.unraw().to_string()).map(|name: String| Ident::new(&name, field.span()))
}

/// `nested_name` of a field named `field`, without `r#`, as text.
fn nested_text(field: &str) -> Result<String, String> {
    let name: String = crate::site::pascal(field);
    match name.as_str() {
        "" => Err(format!("`{field}` is empty in PascalCase")),
        "Self" => Err(format!("`{field}` is `Self` in PascalCase, which Rust reserves")),
        _ => Ok(name),
    }
}

/// The name of the type nested in the named type `outer` for its field `field`, without `r#`, as its `NAME`
/// shows it: `pos::Size` for `Pos`'s `size`, `pos::size::Inner` for `pos::Size`'s `inner` (spec §4.3).
pub fn nested_shown(outer: &str, field: &str) -> Result<String, String> {
    let nested: String = nested_text(field)?;
    Ok(match outer.rsplit_once("::") {
        Some((path, last)) => format!("{path}::{}::{nested}", module_name(last)),
        None => format!("{}::{nested}", module_name(outer)),
    })
}

/// The identifier of the type a `let` names `name`, given without `r#`: raw where `name` is a keyword, as
/// `let p: r#match = node!(…)` names `r#match` (spec §4.3).
pub fn type_ident(name: &str, span: Span) -> Ident {
    match syn::parse_str::<Ident>(name) {
        Ok(mut ident) => {
            ident.set_span(span);
            ident
        }
        Err(_) => Ident::new_raw(name, span),
    }
}

/// The module that holds a named type's nested types, its name in snake_case: `Pos` is `pos`,
/// `HttpServer` and `HTTPServer` are `http_server`; a keyword is raw, `r#type`.
pub fn module_name(ty: &str) -> Ident {
    let chars: Vec<char> = ty.chars().collect();
    let mut snake: String = String::new();
    for (at, c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let after_lower: bool = at > 0 && (chars[at - 1].is_lowercase() || chars[at - 1].is_ascii_digit());
            let ends_acronym: bool = at > 0
                && chars[at - 1].is_uppercase()
                && chars.get(at + 1).is_some_and(|next: &char| next.is_lowercase());
            if (after_lower || ends_acronym) && !snake.ends_with('_') {
                snake.push('_');
            }
            snake.extend(c.to_lowercase());
        } else {
            snake.push(*c);
        }
    }
    match syn::parse_str::<Ident>(&snake) {
        Ok(ident) => ident,
        Err(_) if !matches!(snake.as_str(), "crate" | "self" | "super" | "_") => {
            Ident::new_raw(&snake, Span::call_site())
        }
        Err(_) => Ident::new(&format!("{snake}_"), Span::call_site()),
    }
}

/// `tokens`, a `node!` input, with the hidden option `__lithia_type: path` added to its options, so the
/// `node!` it is given to builds the named type at `path` (spec §4.3).
pub fn with_type(tokens: TokenStream, path: &TokenStream) -> TokenStream {
    with_option(tokens, quote::quote!(__lithia_type: #path))
}

/// `tokens`, a `node!` input, with `option`, as `name: value`, first among its options (spec §3.2).
/// `with_option(quote!(a: 1), quote!(__layer: l))` is `a: 1, { __layer: l }`.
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
