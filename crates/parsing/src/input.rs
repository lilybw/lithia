// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The input of `node!`: its value or closure and its options ([spec §3.1](https://lilybw.com/lithia/spec/#31-node),
//! [§3.2](https://lilybw.com/lithia/spec/#32-options)).

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::parse::{Parse, ParseBuffer, ParseStream, discouraged::Speculative};
use syn::punctuated::Punctuated;
use syn::{Expr, ExprAsync, ExprClosure, Ident, Token, Type};

use crate::diagnostics;
use crate::hosted::{
    DepPath, DerivedInput, FieldSpec, HostForm, OutputSpec, closure_ahead, fields_ahead, no_visibility, parse_derived,
    parse_fields, parse_source_host, source_host_ahead,
};
use crate::syntax::{combine, plain, spell, ungroup_all};

/// The options `node!` takes ([spec §3.2](https://lilybw.com/lithia/spec/#32-options)).
pub const OPTIONS: [&str; 7] = ["init", "equals", "no_equals", "key", "batches", "resilience", "disposed"];

/// One option in the braces after the value: `name: value`, or a bare `name` flag
/// ([spec §3.2](https://lilybw.com/lithia/spec/#32-options)).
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
        refuse_assigned(input, &name)?;
        if !input.is_empty() && !input.peek(Token![,]) {
            return Err(input.error(format!("expected `:` and the value of `{name}`, or `,` after a flag")));
        }
        Ok(OptionArg { name, value: None })
    }
}

/// An error for an option in braces written `name = value`, a node's or an output's, which shows it as `name: value`.
pub(crate) fn refuse_assigned(input: ParseStream<'_>, name: &Ident) -> syn::Result<()> {
    if !assign_ahead(input) {
        return Ok(());
    }
    let eq: Token![=] = input.parse()?;
    let value: Expr = input.parse()?;
    let spelled: String = spelling(name, Some(&value));
    let message: String = format!("options in braces are written `name: value`, as `{spelled}`");
    Err(syn::Error::new_spanned(quote!(#name #eq #value), message))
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
    let tokens: TokenStream = value.to_token_stream();
    match plain(tokens.clone()).then(|| spell(tokens)) {
        Some(text) if text.chars().count() <= SPELLED_VALUE => format!("{name}: {text}"),
        _ => format!("{name}: …"),
    }
}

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
                combine(&mut errors, syn::Error::new(braces.span.join(), diagnostics::NOT_LAST));
                continue;
            }
            options = Some(parsed.into_iter().collect());
            continue;
        }
        let ahead: ParseBuffer<'_> = input.fork();
        let name: Option<Ident> = ahead.parse().ok();
        let old_form: bool = name.is_some() && (assign_ahead(&ahead) || ahead.is_empty() || ahead.peek(Token![,]));
        let Some(name): Option<Ident> = name.filter(|_: &Ident| old_form) else {
            combine(
                &mut errors,
                input.error(if options.is_some() { diagnostics::NOT_LAST } else { diagnostics::EXPECTED }),
            );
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

/// The parsed input of `node!`: a value or closure, then options; a host-node's outputs or fields, and a closure's
/// dependencies on outputs, beside them ([spec §3.7](https://lilybw.com/lithia/spec/#37-outputs-and-fields)).
pub struct NodeInput {
    /// The value or closure: `()` for a node of fields, a source host-node's block or async block.
    pub value: Expr,
    /// What a host-node form adds: its outputs or fields.
    pub hosted: Option<HostForm>,
    /// A closure's dependencies on outputs, in the order written.
    pub paths: Vec<DepPath>,
    /// A closure's plain parameters, where its parameters may also bind outputs' paths.
    pub plain_params: Option<Vec<String>>,
    /// The node's own type, `|…|: T`, if written; its body's value is of it
    /// ([spec §3.7](https://lilybw.com/lithia/spec/#37-outputs-and-fields)).
    pub ty: Option<Type>,
    /// The options after the value, in the order written.
    pub options: Vec<OptionArg>,
    /// The whole input as text, for the site an expansion records.
    pub tokens: String,
}

impl Parse for NodeInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        reserved(input.cursor().token_stream())?;
        let whole: TokenStream = input.cursor().token_stream();
        let mut plain_params: Option<Vec<String>> = None;
        let mut ty: Option<Type> = None;
        let (value, hosted, paths): (Expr, Option<HostForm>, Vec<DepPath>) = if fields_ahead(input) {
            (syn::parse_quote!(()), Some(HostForm::Fields(parse_fields(input)?)), Vec::new())
        } else if closure_ahead(input) {
            let derived: DerivedInput = parse_derived(input, false)?;
            plain_params = Some(derived.plain_params);
            ty = derived.host;
            (Expr::Closure(derived.closure), derived.outputs.map(HostForm::Derived), derived.paths)
        } else if source_host_ahead(input) {
            let (value, hosted): (Expr, Option<HostForm>) = parse_source_host(input)?;
            (value, hosted, Vec::new())
        } else {
            (input.parse()?, None, Vec::new())
        };
        let after_the_value: TokenStream = input.cursor().token_stream();
        let options: Vec<OptionArg> = parse_options(input)?;
        let tokens: String = as_written(whole, after_the_value, &options).to_string();
        Ok(NodeInput { value, hosted, paths, plain_params, ty, options, tokens })
    }
}

/// The input `whole` without the options an outer `node!` adds to a field's; `after_the_value` is where its options
/// start ([spec §4.3](https://lilybw.com/lithia/spec/#43-site)).
fn as_written(whole: TokenStream, after_the_value: TokenStream, options: &[OptionArg]) -> TokenStream {
    let added = |option: &OptionArg| -> bool { HIDDEN_OPTIONS.iter().any(|hidden: &&str| option.name == hidden) };
    if !options.iter().any(added) {
        return whole;
    }
    let of_the_value: usize = whole.clone().into_iter().count() - after_the_value.into_iter().count();
    let value: TokenStream = whole.into_iter().take(of_the_value).collect();
    let written: Vec<TokenStream> = options
        .iter()
        .filter(|option: &&OptionArg| !added(option))
        .map(|OptionArg { name, value }: &OptionArg| match value {
            Some(value) => quote!(#name: #value),
            None => quote!(#name),
        })
        .collect();
    if written.is_empty() { value } else { quote!(#value, { #(#written),* }) }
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
            Some(HostForm::Source(outputs, block)) => return Ok(Form::SourceHost(outputs, block)),
            Some(HostForm::Fields(fields)) => return Ok(Form::Fields(fields)),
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
                    return Err(syn::Error::new_spanned(attr, diagnostics::DROPPED_ATTRIBUTE));
                }
                // A body that is an async block is an async body, as `async |…|` writes it (spec §3.1).
                if let Expr::Async(block) = ungroup_all(&closure.body)
                    && let Some(attr) = block.attrs.first()
                {
                    return Err(syn::Error::new_spanned(attr, diagnostics::DROPPED_ATTRIBUTE));
                }
                Ok(Form::Derived(closure))
            }
            Expr::Async(block) => match block.attrs.first() {
                Some(attr) => Err(syn::Error::new_spanned(attr, diagnostics::DROPPED_ATTRIBUTE)),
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
/// field's name and node path, a typed field's type, that it is a field's value and whether its outer node has it as an
/// output, and the key it shares with it ([spec §3.2], [§4.3]).
///
/// [spec §3.2]: https://lilybw.com/lithia/spec/#32-options
/// [§4.3]: https://lilybw.com/lithia/spec/#43-site
pub const HIDDEN_OPTIONS: [&str; 6] =
    ["__lithia_type", "__lithia_name", "__lithia_holds", "__lithia_field", "__lithia_output", "__lithia_key"];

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
