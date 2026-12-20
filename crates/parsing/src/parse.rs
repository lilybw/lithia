// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The input of `node!`: its value or closure and its options (spec §3.1, §3.2).

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::{ToTokens, quote};
use syn::parse::{Parse, ParseBuffer, ParseStream, discouraged::Speculative};
use syn::punctuated::Punctuated;
use syn::{Expr, ExprAsync, ExprClosure, Ident, Token, Type};

use crate::hosted::{
    DepPath, Derived, FieldSpec, Hosted, OutputSpec, closure_ahead, fields_ahead, no_visibility, parse_derived,
    parse_fields, parse_source_host, source_host_ahead,
};

/// One option in the braces after the value: `name: value`, or a bare `name` flag (spec §3.2).
pub struct OptionArg {
    /// The option's name.
    pub name: Ident,
    /// Its value, or `None` for a flag.
    pub value: Option<Expr>,
}

impl Parse for OptionArg {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        no_visibility(input)?;
        let Ok(name): syn::Result<Ident> = input.parse() else {
            return Err(input.error("expected an option, `name: value` or a flag such as `no_equals`"));
        };
        if input.peek(Token![:]) && !input.peek(Token![::]) {
            input.parse::<Token![:]>()?;
            return Ok(OptionArg { name, value: Some(input.parse()?) });
        }
        if assign_ahead(input) {
            let eq: Token![=] = input.parse()?;
            let value: Expr = input.parse()?;
            let spelled: String = spelling(&name, Some(&value));
            let message: String = format!("options in braces are written `name: value`, as `{spelled}`");
            return Err(syn::Error::new_spanned(quote!(#name #eq #value), message));
        }
        if !input.is_empty() && !input.peek(Token![,]) {
            return Err(input.error(format!("expected `:` and the value of `{name}`, or `,` after a flag")));
        }
        Ok(OptionArg { name, value: None })
    }
}

/// Whether the input continues with `=`, as in `name = value`, and not with `==` or `=>`.
pub(crate) fn assign_ahead(input: ParseStream<'_>) -> bool {
    input.peek(Token![=]) && !input.peek(Token![==]) && !input.peek(Token![=>])
}

/// How long a value an error spells out before it shortens it to `…`.
const SPELLED_VALUE: usize = 40;

/// An option as it is written in braces, `name: value` or `name`, for an error to show; a value
/// other than a short path, literal, field, call or macro of such is shown as `…`.
fn spelling(name: &Ident, value: Option<&Expr>) -> String {
    let Some(value): Option<&Expr> = value else { return name.to_string() };
    match tight(value.to_token_stream()) {
        Some(text) if text.chars().count() <= SPELLED_VALUE => format!("{name}: {text}"),
        _ => format!("{name}: …"),
    }
}

/// Tokens written as source writes them, where they are only paths, literals, fields, calls,
/// indexes, macros and prefixes `-` and `&`; `None` for any other tokens.
fn tight(tokens: TokenStream) -> Option<String> {
    let mut text: String = String::new();
    let mut word: bool = false;
    for tree in tokens {
        match tree {
            TokenTree::Ident(_) | TokenTree::Literal(_) if !word => text += &tree.to_string(),
            TokenTree::Punct(punct) if matches!(punct.as_char(), ':' | '.') => text.push(punct.as_char()),
            TokenTree::Punct(punct)
                if (punct.as_char() == '!') == word && matches!(punct.as_char(), '!' | '-' | '&') =>
            {
                text.push(punct.as_char());
            }
            TokenTree::Punct(punct) if punct.as_char() == ',' => text += ", ",
            TokenTree::Group(group) => {
                let (open, close): (&str, &str) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("", ""),
                    Delimiter::Brace => return None,
                };
                text += &format!("{open}{}{close}", tight(group.stream())?);
            }
            _ => return None,
        }
        word = text.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == ')' || c == ']' || c == '"');
    }
    Some(text)
}

/// The message for a second group of options, or anything after the group.
const NOT_LAST: &str = "options come last, in one group in braces";

/// The message for what is neither a group of options nor an option outside braces.
const EXPECTED: &str = "expected options in braces, `{ name: value, … }`; wrap tuple values in parentheses";

/// The options after the value: one group in braces, `{ name: value, … }`, after a comma and last;
/// options outside braces, `name = value` or a bare flag, are refused with their spelling in braces.
fn parse_options(input: ParseStream<'_>) -> syn::Result<Vec<OptionArg>> {
    let mut options: Option<Vec<OptionArg>> = None;
    let mut old: Vec<(TokenStream, String)> = Vec::new();
    let mut errors: Option<syn::Error> = None;
    while !input.is_empty() {
        input.parse::<Token![,]>()?;
        if input.is_empty() {
            break;
        }
        if input.peek(syn::token::Brace) {
            let content: ParseBuffer<'_>;
            let braces: syn::token::Brace = syn::braced!(content in input);
            let parsed: Punctuated<OptionArg, Token![,]> = Punctuated::parse_terminated(&content)?;
            if options.is_some() {
                combine(&mut errors, syn::Error::new(braces.span.join(), NOT_LAST));
                continue;
            }
            options = Some(parsed.into_iter().collect());
            continue;
        }
        let ahead: ParseBuffer<'_> = input.fork();
        let name: Option<Ident> = ahead.parse().ok();
        let old_form: bool = name.is_some() && (assign_ahead(&ahead) || ahead.is_empty() || ahead.peek(Token![,]));
        let Some(name): Option<Ident> = name.filter(|_: &Ident| old_form) else {
            combine(&mut errors, input.error(if options.is_some() { NOT_LAST } else { EXPECTED }));
            break;
        };
        input.advance_to(&ahead);
        if input.peek(Token![=]) {
            let eq: Token![=] = input.parse()?;
            let value: Expr = input.parse()?;
            old.push((quote!(#name #eq #value), spelling(&name, Some(&value))));
        } else {
            old.push((name.to_token_stream(), spelling(&name, None)));
        }
    }
    if !old.is_empty() {
        let tokens: TokenStream = old.iter().map(|(tokens, _): &(TokenStream, String)| tokens.clone()).collect();
        let spelled: Vec<&str> = old.iter().map(|(_, spelled): &(TokenStream, String)| spelled.as_str()).collect();
        let message: String = format!("write options in braces: `{{ {} }}`", spelled.join(", "));
        combine(&mut errors, syn::Error::new_spanned(tokens, message));
    }
    match errors {
        Some(errors) => Err(errors),
        None => Ok(options.unwrap_or_default()),
    }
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
    /// The node's own type, `|…|: T`, if written; its body's value is of it (spec §3.7).
    pub ty: Option<Type>,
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
        let mut ty: Option<Type> = None;
        let (value, hosted, paths): (Expr, Option<Hosted>, Vec<DepPath>) = if fields_ahead(input) {
            (syn::parse_quote!(()), Some(Hosted::Fields(parse_fields(input)?)), Vec::new())
        } else if closure_ahead(input) {
            let derived: Derived = parse_derived(input)?;
            plain = Some(derived.plain);
            ty = derived.host;
            (Expr::Closure(derived.closure), derived.outputs.map(Hosted::Derived), derived.paths)
        } else if source_host_ahead(input) {
            let (value, hosted): (Expr, Hosted) = parse_source_host(input)?;
            (value, Some(hosted), Vec::new())
        } else {
            (input.parse()?, None, Vec::new())
        };
        let options: Vec<OptionArg> = parse_options(input)?;
        Ok(NodeInput { value, hosted, paths, plain, ty, options, tokens })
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
                    format!(
                        "an assignment is not a value; write `node!({right})`, or put options in braces after a comma"
                    ),
                ))
            }
            other => Ok(Form::Source(other)),
        }
    }
}

/// The hidden options an outer `node!` gives the `node!`s it writes for its fields: a nested sub-graph's type, a
/// field's name and node path, and a typed field's type (spec §3.2, §4.3).
pub const HIDDEN_OPTIONS: [&str; 3] = ["__lithia_type", "__lithia_name", "__lithia_holds"];

/// Rejects the names the expansion keeps for itself, so a body cannot reach its internals; a hidden option passes
/// only where an expansion wrote it (spec §3.2, §4.6).
fn reserved(tokens: TokenStream) -> syn::Result<()> {
    for tree in tokens {
        match tree {
            proc_macro2::TokenTree::Ident(ident) if is_internal(&ident) && !expanded_option(&ident) => {
                return Err(syn::Error::new(ident.span(), "names starting with `__lithia` are node!'s own"));
            }
            proc_macro2::TokenTree::Group(group) => reserved(group.stream())?,
            _ => {}
        }
    }
    Ok(())
}

/// Whether `ident` is a hidden option an expansion wrote, which stands at no place of the user's code that spells
/// it: the source under its span, if any, is not the name itself, as it is wherever code or a `macro_rules!` writes it.
fn expanded_option(ident: &Ident) -> bool {
    let name: String = ident.to_string();
    HIDDEN_OPTIONS.contains(&name.as_str()) && ident.span().source_text().as_deref() != Some(name.as_str())
}

/// Whether `ident` is one of the expansion's own names.
pub fn is_internal(ident: &Ident) -> bool {
    let name: String = ident.to_string();
    let name: &str = name.strip_prefix("r#").unwrap_or(&name);
    name.starts_with("__lithia") || name.starts_with("__LITHIA")
}
