// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a sub-graph's named type holds, read from its `node!` input: the host-node's handle and each
//! sub-node's, by what its form makes (spec §3.7, §4.3).

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::{Expr, Ident, Type, Visibility};

use crate::{Form, Hosted, NodeInput, ungrouped};

/// Which handle a node is held by in a named type, `Pos<K>`: each maps to one of `Kind`'s types.
#[derive(Clone)]
pub enum Role {
    /// A source node, `K::Source<T>`.
    Source,
    /// A derived node, `K::Derived<T>`.
    Derived,
    /// An accessor, `K::Accessor<T>`.
    Accessor,
    /// A nested sub-graph, a named type of its own; the tokens of the `node!` input that makes it.
    Graph(TokenStream),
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
}

/// The handles a sub-graph's named type holds: its host-node's, of type `host_ty`, and its sub-nodes'.
pub struct Layout {
    /// The host-node's handle: `Source` or `Derived`.
    pub host: Role,
    /// The host-node's own type, `|x|: T`; `()` where none is written.
    pub host_ty: Type,
    /// The sub-nodes, in the order they are declared.
    pub subs: Vec<Sub>,
}

impl NodeInput {
    /// What a named type of this input holds, or `None` for an input that makes no sub-graph.
    pub fn layout(&self) -> Option<Layout> {
        let unit: Type = syn::parse_quote!(());
        let (host, outputs): (Role, &[crate::OutputSpec]) = match self.hosted.as_ref()? {
            Hosted::Fields(fields) => {
                let subs: Vec<Sub> = fields
                    .iter()
                    .map(|field: &crate::FieldSpec| Sub {
                        vis: field.vis.clone(),
                        name: field.name.clone(),
                        ty: field.ty.clone(),
                        role: role_of(&field.form),
                    })
                    .collect();
                return Some(Layout { host: Role::Source, host_ty: unit, subs });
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
            })
            .collect();
        Some(Layout { host, host_ty: self.ty.clone().unwrap_or(unit), subs })
    }
}

/// The handle a field's form makes: a closure a derived node, a host-node form or a `node!` of one a
/// sub-graph, `x.accessor()` an accessor, anything else, or a form `node!` will refuse, a source node.
pub fn role_of(form: &TokenStream) -> Role {
    let Ok(input): syn::Result<NodeInput> = syn::parse2(form.clone()) else { return Role::Source };
    if input.hosted.is_some() {
        return Role::Graph(form.clone());
    }
    match input.form() {
        Ok(Form::Derived(_)) => Role::Derived,
        Ok(Form::Source(value)) => match ungrouped(value) {
            Expr::Macro(call)
                if call.mac.path.segments.last().is_some_and(|last: &syn::PathSegment| last.ident == "node") =>
            {
                role_of(&call.mac.tokens)
            }
            Expr::MethodCall(call) if call.method == "accessor" && call.args.is_empty() => Role::Accessor,
            _ => Role::Source,
        },
        _ => Role::Source,
    }
}

/// The name of a nested sub-graph's type, its field's name in PascalCase: `size` is `Size`; why it
/// has none where that is empty, as for `__`, or `Self`, as for `self_`.
pub fn nested_name(field: &Ident) -> Result<Ident, String> {
    let name: String = crate::site::pascal(&field.unraw().to_string());
    match name.as_str() {
        "" => Err(format!("`{}` is empty in PascalCase", field.unraw())),
        "Self" => Err(format!("`{}` is `Self` in PascalCase, which Rust reserves", field.unraw())),
        _ => Ok(Ident::new(&name, field.span())),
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

/// `tokens`, a `node!` input, with the hidden option `__type: path` added to its options, so the
/// `node!` it is given to builds the named type at `path` (spec §4.3).
pub fn with_type(tokens: TokenStream, path: &TokenStream) -> TokenStream {
    with_option(tokens, quote::quote!(__type: #path))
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
