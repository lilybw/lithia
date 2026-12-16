// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-node forms: outputs, dependencies on outputs, and nodes of fields (spec §3.7).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::buffer::Cursor;
use syn::parse::{Parse, ParseBuffer, ParseStream, discouraged::Speculative};
use syn::punctuated::Punctuated;
use syn::{Expr, ExprAsync, ExprClosure, Ident, Token, Type};

use crate::parse::combine;

/// The message for a parameter that is neither a plain identifier nor an output's path.
pub const PARAM: &str = "dependencies are named by plain identifiers or outputs' paths, each once";

/// A dependency on an output, `|b.c|` or `|b.c as color|`.
#[derive(Clone)]
pub struct DepPath {
    /// The host-node's name, `b`.
    pub base: Ident,
    /// The output's name, `c`.
    pub field: Ident,
    /// The name given with `as`, if any.
    pub rename: Option<Ident>,
}

impl DepPath {
    /// The name the body knows the dependency by: the rename, or the host-node's.
    pub fn binding(&self) -> &Ident {
        self.rename.as_ref().unwrap_or(&self.base)
    }
}

/// One output: its name and the options in braces after it.
pub struct OutputSpec {
    /// The output's name.
    pub name: Ident,
    /// Its `init: …`, if given.
    pub init: Option<Expr>,
    /// Its `equals: …`, if given.
    pub equals: Option<Expr>,
    /// Whether it is given `no_equals`.
    pub no_equals: bool,
}

/// One field of a node of fields: `name: form`, where the form is any of `node!`'s own (spec §3.7).
pub struct FieldSpec {
    /// The field's name.
    pub name: Ident,
    /// The form's tokens, which a nested `node!` reads again.
    pub form: TokenStream,
}

/// What a host-node form adds to the parsed input (spec §3.7).
pub enum Hosted {
    /// A derived node with outputs; its closure is the input's value.
    Derived(Vec<OutputSpec>),
    /// A source node with outputs and a body that runs when it is created.
    Source(Vec<OutputSpec>, syn::Block),
    /// A source node with outputs fed by an async block; the block is the input's value.
    AsyncSource(Vec<OutputSpec>),
    /// A node of fields.
    Fields(Vec<FieldSpec>),
}

impl Hosted {
    /// Its outputs, for a form that has them.
    pub fn outputs(&self) -> Option<&[OutputSpec]> {
        match self {
            Hosted::Derived(outputs) | Hosted::Source(outputs, _) | Hosted::AsyncSource(outputs) => Some(outputs),
            Hosted::Fields(_) => None,
        }
    }
}

/// Whether braces hold what only a struct literal can: `name: value` or `..base`.
fn struct_like(content: &ParseBuffer<'_>) -> bool {
    (content.peek(Ident) && content.peek2(Token![:]) && !content.peek2(Token![::])) || content.peek(Token![..])
}

/// Whether the input starts a closure this parser reads: `|`, `move |`, `async |` or `async move |`.
pub(super) fn closure_ahead(input: ParseStream<'_>) -> bool {
    let bar = |ahead: ParseStream<'_>| -> bool { ahead.peek(Token![|]) && !ahead.peek(Token![||]) };
    if bar(input) {
        return true;
    }
    let ahead: ParseBuffer<'_> = input.fork();
    let _: Option<Token![async]> = ahead.parse().ok().flatten();
    let _: Option<Token![move]> = ahead.parse().ok().flatten();
    (input.peek(Token![async]) || input.peek(Token![move])) && bar(&ahead)
}

/// Whether the input starts a source host-node: outputs in parentheses, then a block or `async`.
pub(super) fn source_host_ahead(input: ParseStream<'_>) -> bool {
    if !input.peek(syn::token::Paren) {
        return false;
    }
    let ahead: ParseBuffer<'_> = input.fork();
    skip_parens(&ahead).is_ok() && (ahead.peek(syn::token::Brace) || ahead.peek(Token![async]))
}

/// Moves past a group in parentheses.
fn skip_parens(input: ParseStream<'_>) -> syn::Result<()> {
    let _content: ParseBuffer<'_>;
    syn::parenthesized!(_content in input);
    Ok(())
}

/// Whether the input starts a node of fields: `name: value`.
pub(super) fn fields_ahead(input: ParseStream<'_>) -> bool {
    input.peek(Ident) && input.peek2(Token![:]) && !input.peek2(Token![::])
}

/// Takes what a bad parameter holds, up to the next `,` or `|` at this level.
fn skip_param(input: ParseStream<'_>) -> syn::Result<TokenStream> {
    let mut taken: TokenStream = TokenStream::new();
    while !input.is_empty() && !input.peek(Token![,]) && !input.peek(Token![|]) {
        taken.extend([input.parse::<proc_macro2::TokenTree>()?]);
    }
    Ok(taken)
}

/// A derived node's closure, read by hand so its parameters may be outputs' paths.
pub(crate) struct Derived {
    /// The closure, with each dependency's binding as a parameter.
    pub(super) closure: ExprClosure,
    pub(super) paths: Vec<DepPath>,
    /// The names written as plain parameters, each a dependency of its own.
    pub(super) plain: Vec<String>,
    pub(super) outputs: Option<Vec<OutputSpec>>,
}

/// Parses a derived node's closure; see `Derived`.
pub(super) fn parse_derived(input: ParseStream<'_>) -> syn::Result<Derived> {
    let asyncness: Option<Token![async]> = input.parse()?;
    let capture: Option<Token![move]> = input.parse()?;
    let open: Token![|] = input.parse()?;
    let mut plain: Vec<(Ident, Option<Type>)> = Vec::new();
    let mut paths: Vec<DepPath> = Vec::new();
    let mut errors: Option<syn::Error> = None;
    let mut names: HashSet<String> = HashSet::new();
    while !input.peek(Token![|]) {
        if input.is_empty() {
            return Err(input.error("expected `|` after the dependencies"));
        }
        let start: Span = input.span();
        let ahead: ParseBuffer<'_> = input.fork();
        let parsed: Option<()> = (|| -> Option<()> {
            let input: &ParseBuffer<'_> = &ahead;
            if !input.peek(Ident) {
                return None;
            }
            let base: Ident = input.parse().ok()?;
            if input.peek(Token![.]) && !input.peek(Token![..]) {
                input.parse::<Token![.]>().ok()?;
                let field: Ident = input.parse().ok()?;
                if input.peek(Token![.]) {
                    return None;
                }
                let rename: Option<Ident> = if input.peek(Token![as]) {
                    input.parse::<Token![as]>().ok()?;
                    Some(input.parse().ok()?)
                } else {
                    None
                };
                let key: String = format!("{base}.{field}");
                if !names.insert(key) || rename.as_ref().is_some_and(|r: &Ident| !names.insert(r.to_string())) {
                    return None;
                }
                paths.push(DepPath { base, field, rename });
            } else {
                let ty: Option<Type> = if input.peek(Token![:]) && !input.peek(Token![::]) {
                    input.parse::<Token![:]>().ok()?;
                    Some(input.parse().ok()?)
                } else {
                    None
                };
                if !names.insert(base.to_string()) {
                    return None;
                }
                plain.push((base, ty));
            }
            (input.peek(Token![,]) || input.peek(Token![|])).then_some(())
        })();
        match parsed {
            Some(()) => input.advance_to(&ahead),
            None => {
                let taken: TokenStream = skip_param(input)?;
                let error: syn::Error = if taken.is_empty() {
                    syn::Error::new(start, PARAM)
                } else {
                    syn::Error::new_spanned(taken, PARAM)
                };
                combine(&mut errors, error);
            }
        }
        if input.peek(Token![,]) {
            input.parse::<Token![,]>()?;
        }
    }
    let close: Token![|] = input.parse()?;
    if let Some(errors) = errors {
        return Err(errors);
    }
    let output: syn::ReturnType = if input.peek(Token![->]) { input.parse()? } else { syn::ReturnType::Default };
    let mut outputs: Option<Vec<OutputSpec>> = None;
    let body: Expr = if matches!(output, syn::ReturnType::Default) && input.peek(syn::token::Paren) && {
        let ahead: ParseBuffer<'_> = input.fork();
        skip_parens(&ahead).is_ok() && ahead.peek(syn::token::Brace)
    } {
        let content: ParseBuffer<'_>;
        syn::parenthesized!(content in input);
        outputs = Some(parse_outputs(&content, false)?);
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else if matches!(output, syn::ReturnType::Default) && input.peek(Ident) && input.peek2(syn::token::Brace) {
        let ahead: ParseBuffer<'_> = input.fork();
        let name: Ident = ahead.parse()?;
        let content: ParseBuffer<'_>;
        syn::braced!(content in ahead);
        if struct_like(&content) {
            return Err(syn::Error::new_spanned(
                &name,
                "a struct literal returned from a body is written in parentheses: `|x| (name { … })`",
            ));
        }
        let name: Ident = input.parse()?;
        outputs = Some(vec![OutputSpec { name, init: None, equals: None, no_equals: false }]);
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else {
        input.parse()?
    };
    let mut bindings: Vec<TokenStream> = Vec::new();
    let mut bound: HashSet<String> = HashSet::new();
    for (ident, ty) in &plain {
        bound.insert(ident.to_string());
        bindings.push(match ty {
            Some(ty) => quote!(#ident: #ty),
            None => quote!(#ident),
        });
    }
    for path in &paths {
        let binding: &Ident = path.binding();
        if bound.insert(binding.to_string()) {
            bindings.push(quote!(#binding));
        }
    }
    let closure: ExprClosure = syn::parse2(quote!(#asyncness #capture #open #(#bindings),* #close #output #body))?;
    let plain: Vec<String> = plain.iter().map(|(ident, _): &(Ident, Option<Type>)| ident.to_string()).collect();
    Ok(Derived { closure, paths, plain, outputs })
}

/// A list of outputs, `a, b { init: 0 }`; `in_source` where `name: value` means fields given a body.
pub(super) fn parse_outputs(content: ParseStream<'_>, in_source: bool) -> syn::Result<Vec<OutputSpec>> {
    let mut outputs: Vec<OutputSpec> = Vec::new();
    let mut errors: Option<syn::Error> = None;
    let mut names: HashSet<String> = HashSet::new();
    while !content.is_empty() {
        if fields_ahead(content) && in_source {
            return Err(content.error(
                "a node of fields has no body of its own; declare outputs to give it one: `node!((a, b) { … })`",
            ));
        }
        let name: Ident = match content.parse() {
            Ok(name) => name,
            Err(_) => return Err(content.error("expected an output's name, its options in braces: `name { init: … }`")),
        };
        if !names.insert(name.to_string()) {
            combine(&mut errors, syn::Error::new_spanned(&name, format!("output `{name}` is named twice")));
        }
        let mut spec: OutputSpec = OutputSpec { name, init: None, equals: None, no_equals: false };
        if content.peek(syn::token::Brace) {
            let options: ParseBuffer<'_>;
            syn::braced!(options in content);
            let parsed: Punctuated<OutputOption, Token![,]> = Punctuated::parse_terminated(&options)?;
            for option in parsed {
                match (option.name.to_string().as_str(), option.value) {
                    ("init", Some(value)) if spec.init.is_none() => spec.init = Some(value),
                    ("equals", Some(value)) if spec.equals.is_none() && !spec.no_equals => spec.equals = Some(value),
                    ("no_equals", None) if spec.equals.is_none() && !spec.no_equals => spec.no_equals = true,
                    (name, _) => combine(
                        &mut errors,
                        syn::Error::new_spanned(
                            &option.name,
                            format!(
                                "`{name}` is not an output's option here; an output takes `init: …`, and `equals: …` or `no_equals`, once each"
                            ),
                        ),
                    ),
                }
            }
        }
        outputs.push(spec);
        if content.is_empty() {
            break;
        }
        content.parse::<Token![,]>()?;
    }
    match errors {
        Some(errors) => Err(errors),
        None => Ok(outputs),
    }
}

/// One option of an output: `name: value`, or a bare flag.
struct OutputOption {
    name: Ident,
    value: Option<Expr>,
}

impl Parse for OutputOption {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        let value: Option<Expr> = if input.peek(Token![:]) {
            input.parse::<Token![:]>()?;
            Some(input.parse()?)
        } else {
            None
        };
        Ok(OutputOption { name, value })
    }
}

/// A source host-node: its outputs, then `async [move]` and the input's value, or a block.
pub(super) fn parse_source_host(input: ParseStream<'_>) -> syn::Result<(Expr, Hosted)> {
    let content: ParseBuffer<'_>;
    syn::parenthesized!(content in input);
    let outputs: Vec<OutputSpec> = parse_outputs(&content, true)?;
    if input.peek(Token![async]) {
        let block: ExprAsync = input.parse()?;
        return Ok((Expr::Async(block), Hosted::AsyncSource(outputs)));
    }
    let block: syn::Block = input.parse()?;
    let value: Expr = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: block.clone() });
    Ok((value, Hosted::Source(outputs, block)))
}

/// A field's form, read as `node!` reads its own input but without options: a derived node's closure,
/// a source host-node or an expression. Returns its tokens for the field's nested `node!` (spec §3.7).
fn parse_field_form(input: ParseStream<'_>) -> syn::Result<TokenStream> {
    let begin: Cursor<'_> = input.cursor();
    if closure_ahead(input) {
        parse_derived(input)?;
    } else if source_host_ahead(input) {
        parse_source_host(input)?;
    } else {
        input.parse::<Expr>()?;
    }
    let end: Cursor<'_> = input.cursor();
    let mut form: TokenStream = TokenStream::new();
    let mut at: Cursor<'_> = begin;
    while at != end {
        let Some((tree, next)) = at.token_tree() else { break };
        form.extend([tree]);
        at = next;
    }
    Ok(form)
}

/// The fields of a node of fields, up to its options.
pub(super) fn parse_fields(input: ParseStream<'_>) -> syn::Result<Vec<FieldSpec>> {
    let mut fields: Vec<FieldSpec> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    let mut errors: Option<syn::Error> = None;
    loop {
        let name: Ident = input.parse()?;
        input.parse::<Token![:]>()?;
        let form: TokenStream = parse_field_form(input)?;
        if !names.insert(name.to_string()) {
            combine(&mut errors, syn::Error::new_spanned(&name, format!("field `{name}` is named twice")));
        }
        fields.push(FieldSpec { name, form });
        if !input.peek(Token![,]) {
            break;
        }
        let ahead: ParseBuffer<'_> = input.fork();
        ahead.parse::<Token![,]>()?;
        if !fields_ahead(&ahead) {
            break;
        }
        input.parse::<Token![,]>()?;
    }
    match errors {
        Some(errors) => Err(errors),
        None => Ok(fields),
    }
}
