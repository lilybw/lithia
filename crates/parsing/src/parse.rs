// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The input of `node!`: its value or closure and its options (spec §3.1, §3.2).

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::parse::{Parse, ParseStream};
use syn::{Expr, ExprAsync, ExprClosure, Ident, Token};

use crate::hosted::{
    DepPath, Derived, FieldSpec, Hosted, OutputSpec, closure_ahead, fields_ahead, parse_derived, parse_fields,
    parse_source_host, source_host_ahead,
};

/// One `name = value` option, or a bare `name` flag.
pub struct OptionArg {
    /// The option's name.
    pub name: Ident,
    /// Its value, or `None` for a flag.
    pub value: Option<Expr>,
}

/// The parsed input of `node!`: a value or closure, then options; a host-node's outputs or
/// fields, and a closure's dependencies on outputs, beside them (spec §3.7).
pub struct NodeInput {
    /// The value or closure: `()` for a node of fields, a source host-node's block or async block.
    pub value: Expr,
    /// What a host-node form adds: its outputs or fields.
    pub hosted: Option<Hosted>,
    /// A closure's dependencies on outputs, in the order written.
    pub paths: Vec<DepPath>,
    /// A closure's plain parameters, where its parameters may also bind outputs' paths.
    pub plain: Option<Vec<String>>,
    /// The options after the value, in the order written.
    pub options: Vec<OptionArg>,
    /// The whole input as text, for the site an expansion records.
    pub tokens: String,
}

impl Parse for NodeInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        reserved(input.cursor().token_stream())?;
        let tokens: String = input.cursor().token_stream().to_string();
        let mut plain: Option<Vec<String>> = None;
        let (value, hosted, paths): (Expr, Option<Hosted>, Vec<DepPath>) = if fields_ahead(input) {
            (syn::parse_quote!(()), Some(Hosted::Fields(parse_fields(input)?)), Vec::new())
        } else if closure_ahead(input) {
            let derived: Derived = parse_derived(input)?;
            plain = Some(derived.plain);
            (Expr::Closure(derived.closure), derived.outputs.map(Hosted::Derived), derived.paths)
        } else if source_host_ahead(input) {
            let (value, hosted): (Expr, Hosted) = parse_source_host(input)?;
            (value, Some(hosted), Vec::new())
        } else {
            (input.parse()?, None, Vec::new())
        };
        let mut options: Vec<OptionArg> = Vec::new();
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let is_option: bool = input.peek(Ident) && input.peek2(Token![=]) && !input.peek2(Token![==]);
            if is_option {
                let name: Ident = input.parse()?;
                input.parse::<Token![=]>()?;
                let value: Expr = input.parse()?;
                options.push(OptionArg { name, value: Some(value) });
                continue;
            }
            let ahead: ParseStream<'_> = &input.fork();
            let is_flag: bool = ahead.parse::<Ident>().is_ok() && (ahead.is_empty() || ahead.peek(Token![,]));
            if !is_flag {
                return Err(input.error("expected `name = value` or `no_equals`; wrap tuple values in parentheses"));
            }
            options.push(OptionArg { name: input.parse()?, value: None });
        }
        Ok(NodeInput { value, hosted, paths, plain, options, tokens })
    }
}

/// Attributes on a body's closure or block, which the expansion does not carry over.
const DROPPED_ATTRIBUTE: &str =
    "node! does not carry attributes on its closure or block over; put them on the enclosing statement";

/// Adds `error` to those found so far, so every error in the input is reported at once.
pub(crate) fn combine(errors: &mut Option<syn::Error>, error: syn::Error) {
    match errors {
        Some(errors) => errors.combine(error),
        None => *errors = Some(error),
    }
}

/// An expression without the invisible group a `macro_rules!` fragment arrives in.
pub fn ungrouped(expr: &Expr) -> &Expr {
    match expr {
        Expr::Group(group) => ungrouped(&group.expr),
        other => other,
    }
}

/// What `node!` creates.
pub enum Form<'a> {
    /// A source node of a value.
    Source(&'a Expr),
    /// A source node fed by an async block.
    AsyncSource(&'a ExprAsync),
    /// A derived node of a closure with parameters.
    Derived(&'a ExprClosure),
    /// A source host-node whose body runs when it is created.
    SourceHost(&'a [OutputSpec], &'a syn::Block),
    /// A node of fields.
    Fields(&'a [FieldSpec]),
}

impl NodeInput {
    /// What the input creates, or an error for a form `node!` refuses.
    pub fn form(&self) -> syn::Result<Form<'_>> {
        match &self.hosted {
            Some(Hosted::Source(outputs, block)) => return Ok(Form::SourceHost(outputs, block)),
            Some(Hosted::Fields(fields)) => return Ok(Form::Fields(fields)),
            _ => {}
        }
        match &self.value {
            Expr::Closure(closure) if closure.inputs.is_empty() => Err(syn::Error::new_spanned(
                closure,
                "a closure without parameters is no derived node; to store it as a source node's value, \
                 wrap it in parentheses: `node!((|| …))`",
            )),
            Expr::Closure(closure) => {
                if let Some(attr) = closure.attrs.first() {
                    return Err(syn::Error::new_spanned(attr, DROPPED_ATTRIBUTE));
                }
                if closure.asyncness.is_none()
                    && let Expr::Async(block) = ungrouped(&closure.body)
                {
                    return Err(syn::Error::new_spanned(
                        block.async_token,
                        "a closure that returns an async block makes a node whose value is a future; \
                         write `async |…| { … }` or `async move |…| { … }` for an async body",
                    ));
                }
                Ok(Form::Derived(closure))
            }
            Expr::Async(block) => match block.attrs.first() {
                Some(attr) => Err(syn::Error::new_spanned(attr, DROPPED_ATTRIBUTE)),
                None => Ok(Form::AsyncSource(block)),
            },
            Expr::Assign(assign) => {
                let right: String = assign.right.to_token_stream().to_string();
                Err(syn::Error::new_spanned(
                    assign,
                    format!("an assignment is not a value; write `node!({right})`, or put options after a comma"),
                ))
            }
            other => Ok(Form::Source(other)),
        }
    }
}

/// Rejects the names the expansion keeps for itself, so a body cannot reach its internals.
fn reserved(tokens: TokenStream) -> syn::Result<()> {
    for tree in tokens {
        match tree {
            proc_macro2::TokenTree::Ident(ident) if is_internal(&ident) => {
                return Err(syn::Error::new(ident.span(), "names starting with `__lithia` are node!'s own"));
            }
            proc_macro2::TokenTree::Group(group) => reserved(group.stream())?,
            _ => {}
        }
    }
    Ok(())
}

/// Whether `ident` is one of the expansion's own names.
pub fn is_internal(ident: &Ident) -> bool {
    let name: String = ident.to_string();
    let name: &str = name.strip_prefix("r#").unwrap_or(&name);
    name.starts_with("__lithia") || name.starts_with("__LITHIA")
}
