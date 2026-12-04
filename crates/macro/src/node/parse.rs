// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The input of `node!`: its value or closure and its options (spec §3.1, §3.2).

use super::*;
use syn::Block;
use syn::parse::ParseBuffer;
use syn::parse::Parser;
use syn::parse::discouraged::Speculative;

/// One `name = value` option, or a bare `name` flag.
pub(crate) struct OptionArg {
    pub(super) name: Ident,
    pub(super) value: Option<Expr>,
}

pub(crate) struct OutputDecl {
    pub(super) name: Ident,
    pub(super) initial: Option<Expr>,
    pub(super) options: Vec<OptionArg>,
}

pub(crate) enum BundleForm {
    Source { outputs: Vec<OutputDecl>, body: Option<Block> },
    Derived { asyncness: bool, moved: bool, params: Vec<Pat>, outputs: Vec<OutputDecl>, body: Block },
}

/// The parsed input of `node!`: a value or closure, then options.
pub(crate) struct NodeInput {
    pub(super) value: Expr,
    pub(super) options: Vec<OptionArg>,
    pub(super) tokens: String,
    pub(super) bundle: Option<BundleForm>,
}

impl Parse for NodeInput {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let raw: TokenStream = input.cursor().token_stream();
        reserved(raw.clone())?;
        let tokens: String = raw.to_string();
        let rewritten: TokenStream = rewrite_emit_arrows(flatten_invisible_groups(raw));
        let mut parsed: NodeInput = parse_node_input.parse2(rewritten)?;
        let _: TokenStream = input.parse()?;
        parsed.tokens = tokens;
        Ok(parsed)
    }
}

fn flatten_invisible_groups(tokens: TokenStream) -> TokenStream {
    use proc_macro2::{Delimiter, Group, TokenTree};

    let mut flattened: TokenStream = TokenStream::new();
    for tree in tokens {
        match tree {
            TokenTree::Group(group) if group.delimiter() == Delimiter::None => {
                flattened.extend(flatten_invisible_groups(group.stream()));
            }
            TokenTree::Group(group) => {
                let mut rebuilt: Group = Group::new(group.delimiter(), flatten_invisible_groups(group.stream()));
                rebuilt.set_span(group.span());
                flattened.extend([TokenTree::Group(rebuilt)]);
            }
            other => flattened.extend([other]),
        }
    }
    flattened
}

fn parse_node_input(input: ParseStream<'_>) -> syn::Result<NodeInput> {
    if let Some(bundle) = parse_bundle_form(input)? {
        let options: Vec<OptionArg> = parse_options(input)?;
        return Ok(NodeInput {
            value: Expr::Verbatim(TokenStream::new()),
            options,
            tokens: String::new(),
            bundle: Some(bundle),
        });
    }

    let value: Expr = input.parse()?;
    let options: Vec<OptionArg> = parse_options(input)?;
    Ok(NodeInput { value, options, tokens: String::new(), bundle: None })
}

fn parse_options(input: ParseStream<'_>) -> syn::Result<Vec<OptionArg>> {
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
    Ok(options)
}

fn parse_bundle_form(input: ParseStream<'_>) -> syn::Result<Option<BundleForm>> {
    if input.peek(Ident) && input.peek2(Token![:]) && !input.peek2(Token![::]) {
        return Ok(Some(BundleForm::Source { outputs: parse_output_sequence(input, true)?, body: None }));
    }

    let ahead: ParseBuffer<'_> = input.fork();
    if matches!(parse_closure_header(&ahead), Ok(Some(_))) && ahead.peek(syn::token::Paren) {
        let outputs: Option<Vec<OutputDecl>> = probe_output_group(&ahead)?;
        if outputs.is_some() && ahead.peek(syn::token::Brace) {
            let (asyncness, moved, params): (bool, bool, Vec<Pat>) =
                parse_closure_header(input)?.expect("closure header was parsed by the lookahead");
            let outputs: Vec<OutputDecl> =
                parse_output_group(input)?.expect("output group was parsed by the lookahead");
            let body: Block = input.parse()?;
            return Ok(Some(BundleForm::Derived { asyncness, moved, params, outputs, body }));
        }
    }

    if input.peek(syn::token::Paren) {
        let ahead: ParseBuffer<'_> = input.fork();
        let content: ParseBuffer<'_>;
        syn::parenthesized!(content in &ahead);
        let has_body: bool = ahead.peek(syn::token::Brace);
        let has_shorthand_init: bool = content.peek(Ident) && content.peek2(Token![:]);
        if has_body && looks_like_output_group(&content) {
            let outputs: Vec<OutputDecl> =
                parse_output_group(input)?.expect("output group was checked by the lookahead");
            let body: Block = input.parse()?;
            return Ok(Some(BundleForm::Source { outputs, body: Some(body) }));
        }
        if has_shorthand_init {
            let outputs: Vec<OutputDecl> =
                parse_output_group(input)?.expect("output group was checked by the lookahead");
            return Ok(Some(BundleForm::Source { outputs, body: None }));
        }
    }
    Ok(None)
}

fn parse_closure_header(input: ParseStream<'_>) -> syn::Result<Option<(bool, bool, Vec<Pat>)>> {
    let asyncness: bool = if input.peek(Token![async]) {
        input.parse::<Token![async]>()?;
        true
    } else {
        false
    };
    let moved: bool = if input.peek(Token![move]) {
        input.parse::<Token![move]>()?;
        true
    } else {
        false
    };
    if !input.peek(Token![|]) {
        return Ok(None);
    }
    input.parse::<Token![|]>()?;
    let mut params: Vec<Pat> = Vec::new();
    while !input.peek(Token![|]) {
        params.push(input.call(Pat::parse_single)?);
        if input.peek(Token![|]) {
            break;
        }
        input.parse::<Token![,]>()?;
        if input.peek(Token![|]) {
            break;
        }
    }
    input.parse::<Token![|]>()?;
    Ok(Some((asyncness, moved, params)))
}

fn probe_output_group(input: ParseStream<'_>) -> syn::Result<Option<Vec<OutputDecl>>> {
    let ahead: ParseBuffer<'_> = input.fork();
    let content: ParseBuffer<'_>;
    syn::parenthesized!(content in &ahead);
    if !looks_like_output_group(&content) {
        return Ok(None);
    }
    let outputs: Vec<OutputDecl> = parse_output_sequence(&content, false)?;
    if !content.is_empty() {
        return Ok(None);
    }
    input.advance_to(&ahead);
    Ok(Some(outputs))
}

fn looks_like_output_group(input: ParseStream<'_>) -> bool {
    input.peek(Ident)
        && (input.peek2(Token![:]) || input.peek2(syn::token::Brace) || input.peek2(Token![,]) || input.is_empty())
}

fn parse_output_group(input: ParseStream<'_>) -> syn::Result<Option<Vec<OutputDecl>>> {
    if !input.peek(syn::token::Paren) {
        return Ok(None);
    }
    let content: ParseBuffer<'_>;
    syn::parenthesized!(content in input);
    Ok(Some(parse_output_sequence(&content, false)?))
}

fn parse_output_sequence(input: ParseStream<'_>, stop_at_options: bool) -> syn::Result<Vec<OutputDecl>> {
    let mut outputs: Vec<OutputDecl> = Vec::new();
    while !input.is_empty() {
        outputs.push(parse_output(input)?);
        if input.is_empty() {
            break;
        }
        let ahead: ParseStream<'_> = &input.fork();
        if !ahead.peek(Token![,]) {
            return Err(input.error("expected `,` between outputs"));
        }
        ahead.parse::<Token![,]>()?;
        if ahead.is_empty() {
            input.parse::<Token![,]>()?;
            break;
        }
        if stop_at_options && !looks_like_output_start(ahead) {
            break;
        }
        input.parse::<Token![,]>()?;
    }
    Ok(outputs)
}

fn looks_like_output_start(input: ParseStream<'_>) -> bool {
    input.peek(Ident) && (input.peek2(Token![:]) || input.peek2(syn::token::Brace))
}

fn parse_output(input: ParseStream<'_>) -> syn::Result<OutputDecl> {
    let name: Ident = input.parse()?;
    let initial: Option<Expr> = if input.peek(Token![:]) {
        input.parse::<Token![:]>()?;
        Some(input.parse()?)
    } else {
        None
    };
    let options: Vec<OptionArg> = if input.peek(syn::token::Brace) {
        let content: ParseBuffer<'_>;
        syn::braced!(content in input);
        let mut options: Vec<OptionArg> = Vec::new();
        while !content.is_empty() {
            let name: Ident = content.parse()?;
            let value: Option<Expr> = if content.peek(Token![:]) {
                content.parse::<Token![:]>()?;
                Some(content.parse()?)
            } else {
                None
            };
            options.push(OptionArg { name, value });
            if content.is_empty() {
                break;
            }
            content.parse::<Token![,]>()?;
        }
        options
    } else {
        Vec::new()
    };
    Ok(OutputDecl { name, initial, options })
}

fn rewrite_emit_arrows(tokens: TokenStream) -> TokenStream {
    use proc_macro2::{Delimiter, Group, Punct, Spacing, TokenTree};

    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut rewritten: TokenStream = TokenStream::new();
    let mut index: usize = 0;
    while index < trees.len() {
        let is_arrow_emit: bool = index + 3 < trees.len()
            && matches!(&trees[index], TokenTree::Ident(ident) if ident == "emit")
            && matches!(&trees[index + 1], TokenTree::Ident(_))
            && matches!(&trees[index + 2], TokenTree::Punct(punct) if punct.as_char() == '<')
            && matches!(&trees[index + 3], TokenTree::Punct(punct) if punct.as_char() == '-');
        if is_arrow_emit {
            let TokenTree::Ident(emit) = &trees[index] else { unreachable!() };
            let TokenTree::Ident(output) = &trees[index + 1] else { unreachable!() };
            let mut end: usize = index + 4;
            while end < trees.len() && !matches!(&trees[end], TokenTree::Punct(punct) if punct.as_char() == ';') {
                end += 1;
            }
            if end == index + 4 {
                rewritten.extend(trees[index..index + 4].iter().cloned());
                index += 4;
                continue;
            }
            let mut fields: TokenStream = TokenStream::new();
            fields.extend([TokenTree::Ident(output.clone()), TokenTree::Punct(Punct::new(':', Spacing::Alone))]);
            fields.extend(rewrite_emit_arrows(trees[index + 4..end].iter().cloned().collect()));
            let mut group: Group = Group::new(Delimiter::Brace, fields);
            group.set_span(emit.span());
            rewritten.extend([TokenTree::Ident(emit.clone()), TokenTree::Group(group)]);
            if end < trees.len() {
                rewritten.extend([trees[end].clone()]);
                end += 1;
            }
            index = end;
            continue;
        }

        match &trees[index] {
            TokenTree::Group(group) => {
                let is_macro_body: bool =
                    index > 0 && matches!(&trees[index - 1], TokenTree::Punct(punct) if punct.as_char() == '!');
                let mut rebuilt: Group = if is_macro_body {
                    group.clone()
                } else {
                    Group::new(group.delimiter(), rewrite_emit_arrows(group.stream()))
                };
                rebuilt.set_span(group.span());
                rewritten.extend([TokenTree::Group(rebuilt)]);
            }
            tree => rewritten.extend([tree.clone()]),
        }
        index += 1;
    }
    rewritten
}

/// Attributes on a body's closure or block, which the expansion does not carry over.
const DROPPED_ATTRIBUTE: &str =
    "node! does not carry attributes on its closure or block over; put them on the enclosing statement";

/// Adds `error` to those found so far, so every error in the input is reported at once.
pub(super) fn combine(errors: &mut Option<syn::Error>, error: syn::Error) {
    match errors {
        Some(errors) => errors.combine(error),
        None => *errors = Some(error),
    }
}

/// An expression without the invisible group a `macro_rules!` fragment arrives in.
pub(super) fn ungrouped(expr: &Expr) -> &Expr {
    match expr {
        Expr::Group(group) => ungrouped(&group.expr),
        other => other,
    }
}

/// What `node!` creates.
pub(super) enum Form<'a> {
    Source(&'a Expr),
    AsyncSource(&'a ExprAsync),
    Derived(&'a ExprClosure),
}

impl NodeInput {
    pub(super) fn form(&self) -> syn::Result<Form<'_>> {
        if self.bundle.is_some() {
            return Err(syn::Error::new(proc_macro2::Span::call_site(), "named-output nodes have no scalar form"));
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

    /// Records the identifiers a nested `node!` captures from the enclosing body (spec §4.2).
    pub(crate) fn visit_captures(&self, captures: &mut Captures) {
        if let Some(bundle) = &self.bundle {
            match bundle {
                BundleForm::Source { outputs, body } => {
                    for output in outputs {
                        if let Some(initial) = &output.initial {
                            captures.expr(initial);
                        }
                        for option in &output.options {
                            if let Some(value) = &option.value {
                                captures.expr(value);
                            }
                        }
                    }
                    if let Some(body) = body {
                        let bindings: Vec<Ident> =
                            outputs.iter().map(|output: &OutputDecl| output.name.clone()).collect();
                        captures.block_with_bindings(body, &bindings);
                    }
                }
                BundleForm::Derived { params, outputs, body, .. } => {
                    for param in params {
                        if let Some(ident) = param_ident(param) {
                            captures.read_ident(ident);
                        }
                    }
                    for output in outputs {
                        if let Some(initial) = &output.initial {
                            captures.expr(initial);
                        }
                        for option in &output.options {
                            if let Some(value) = &option.value {
                                captures.expr(value);
                            }
                        }
                    }
                    captures.block(body);
                }
            }
        } else {
            match &self.value {
                Expr::Closure(closure) => {
                    for input in &closure.inputs {
                        if let Some(ident) = param_ident(input) {
                            captures.read_ident(ident);
                        }
                    }
                    captures.expr(&closure.body);
                }
                other => captures.expr(other),
            }
        }
        for option in &self.options {
            let Some(value) = &option.value else { continue };
            match (option.name == "key", value) {
                // A key closure's parameters name variables of the enclosing scope.
                (true, Expr::Closure(closure)) => {
                    for input in &closure.inputs {
                        if let Some(ident) = param_ident(input) {
                            captures.read_ident(ident);
                        }
                    }
                    captures.expr(&closure.body);
                }
                _ => captures.expr(value),
            }
        }
    }
}

/// The identifier of a plain parameter, `name` or `name: Type`.
pub(super) fn param_ident(pat: &Pat) -> Option<&Ident> {
    match pat {
        Pat::Ident(binding) if binding.by_ref.is_none() && binding.mutability.is_none() && binding.subpat.is_none() => {
            Some(&binding.ident)
        }
        Pat::Type(typed) => param_ident(&typed.pat),
        _ => None,
    }
}

pub(super) fn param_type(pat: &Pat) -> Option<&Type> {
    match pat {
        Pat::Type(typed) => Some(&typed.ty),
        _ => None,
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
pub(super) fn is_internal(ident: &Ident) -> bool {
    let name: String = ident.to_string();
    let name: &str = name.strip_prefix("r#").unwrap_or(&name);
    name.starts_with("__lithia") || name.starts_with("__LITHIA")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_node_forms_still_parse() {
        for input in ["0", "Vec::new()", "|a| *a.get()", "|a| { *a.get() }", "async { 1 }"] {
            syn::parse_str::<NodeInput>(input).unwrap_or_else(|error: syn::Error| panic!("{input}: {error}"));
        }
        for input in ["node!(0)", "node!(|a| *a.get())"] {
            let expression: Expr = syn::parse_str(input).unwrap();
            let Expr::Macro(mac) = expression else { panic!("{input}") };
            syn::parse2::<NodeInput>(mac.mac.tokens.clone())
                .unwrap_or_else(|error: syn::Error| panic!("{input}: {error}"));
        }
    }

    #[test]
    fn named_output_forms_parse() {
        for input in [
            "left: 1, right: 2",
            "(left: 1, right: 2)",
            "(left: 1, right: 2) { emit { left: 3 }; }",
            "|source| (left { init: 0 }, right { init: 1 }) { emit { left: *source.get() }; }",
        ] {
            let parsed: NodeInput =
                syn::parse_str(input).unwrap_or_else(|error: syn::Error| panic!("{input}: {error}"));
            assert!(parsed.bundle.is_some(), "{input}");
        }
    }
}
