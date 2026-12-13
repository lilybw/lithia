// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes: outputs and `emit`, dependencies on outputs, and nodes of fields (spec §3.7).

use syn::buffer::Cursor;
use syn::parse::{ParseBuffer, discouraged::Speculative};
use syn::punctuated::Punctuated;

use super::*;

/// The message for a parameter that is neither a plain identifier nor an output's path.
pub(super) const PARAM: &str = "dependencies are named by plain identifiers or outputs' paths, each once";

/// A dependency on an output, `|b.c|` or `|b.c as color|`.
#[derive(Clone)]
pub(crate) struct DepPath {
    pub(super) base: Ident,
    pub(super) field: Ident,
    pub(super) rename: Option<Ident>,
}

impl DepPath {
    /// The name the body knows the dependency by: the rename, or the host-node's.
    pub(super) fn binding(&self) -> &Ident {
        self.rename.as_ref().unwrap_or(&self.base)
    }
}

/// One output: its name and the options in braces after it.
pub(crate) struct OutputSpec {
    pub(super) name: Ident,
    pub(super) init: Option<Expr>,
    pub(super) equals: Option<Expr>,
    pub(super) no_equals: bool,
}

/// One field of a node of fields: `name: form`, where the form is any of `node!`'s own (spec §3.7).
pub(crate) struct FieldSpec {
    pub(super) name: Ident,
    /// The form's tokens, which a nested `node!` reads again.
    pub(super) form: TokenStream,
}

/// What a host-node form adds to the parsed input (spec §3.7).
pub(crate) enum Hosted {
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
    pub(super) fn outputs(&self) -> Option<&[OutputSpec]> {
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

/// The internal name of output `index`'s token.
pub(super) fn out_token(index: usize) -> Ident {
    format_ident!("__lithia_out_{}", index)
}

/// Replaces each `emit { o: v, … }` with the calls that emit its values (spec §3.7 rule 2).
pub(super) struct LowerEmit<'a> {
    pub(super) outputs: &'a [OutputSpec],
    pub(super) errors: Option<syn::Error>,
}

impl LowerEmit<'_> {
    fn index(&self, name: &Ident) -> Option<usize> {
        self.outputs.iter().position(|output: &OutputSpec| output.name == *name)
    }

    fn names(&self) -> String {
        self.outputs.iter().map(|output: &OutputSpec| format!("`{}`", output.name)).collect::<Vec<String>>().join(", ")
    }
}

/// Whether `expr` is an `emit { … }`.
pub(super) fn as_emit(expr: &Expr) -> Option<&syn::ExprStruct> {
    match expr {
        Expr::Struct(lit) if lit.qself.is_none() && lit.path.is_ident("emit") => Some(lit),
        _ => None,
    }
}

impl VisitMut for LowerEmit<'_> {
    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        if is_node_macro(mac) {
            return;
        }
        mac.tokens = emits_in_tokens(mac.tokens.clone(), &mut |mut expr: Expr| -> Expr {
            self.visit_expr_mut(&mut expr);
            expr
        });
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        let Some(lit) = as_emit(expr) else {
            syn::visit_mut::visit_expr_mut(self, expr);
            return;
        };
        let mut lit: syn::ExprStruct = lit.clone();
        if let Some(rest) = &lit.rest {
            combine(
                &mut self.errors,
                syn::Error::new_spanned(rest, "`emit` names the outputs it writes; it takes no `..`"),
            );
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut calls: Vec<TokenStream> = Vec::new();
        for field in &mut lit.fields {
            syn::visit_mut::visit_expr_mut(self, &mut field.expr);
            let syn::Member::Named(name) = &field.member else {
                combine(&mut self.errors, syn::Error::new_spanned(&field.member, "`emit` names outputs"));
                continue;
            };
            let Some(index) = self.index(name) else {
                let names: String = self.names();
                combine(
                    &mut self.errors,
                    syn::Error::new_spanned(
                        name,
                        format!("`{name}` is not an output of this node; its outputs are {names}"),
                    ),
                );
                continue;
            };
            if !seen.insert(name.to_string()) {
                combine(&mut self.errors, syn::Error::new_spanned(name, format!("output `{name}` is named twice")));
                continue;
            }
            let token: Ident = out_token(index);
            let value: &Expr = &field.expr;
            calls.push(quote_spanned!(name.span()=> ::lithia::__private::emit(#token, #value)));
        }
        *expr = syn::parse_quote!({ #(#calls;)* });
    }
}

/// Finds an `emit` in a body that declares no outputs.
pub(super) struct NoEmit(pub(super) Option<syn::Error>);

impl<'ast> Visit<'ast> for NoEmit {
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if is_node_macro(mac) {
            return;
        }
        emits_in_tokens(mac.tokens.clone(), &mut |expr: Expr| -> Expr {
            self.visit_expr(&expr);
            expr
        });
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Some(lit) = as_emit(expr) {
            combine(
                &mut self.0,
                syn::Error::new_spanned(
                    &lit.path,
                    "`emit` writes a node's outputs and works only in the body of a node! that declares them",
                ),
            );
        }
        syn::visit::visit_expr(self, expr);
    }
}

/// Whether a statement may leave the body early: `return`, `?`, `break` or `continue`, outside
/// the closures, async blocks and items it holds.
struct Exits(bool);

impl<'ast> Visit<'ast> for Exits {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Return(_) | Expr::Try(_) | Expr::Break(_) | Expr::Continue(_) => self.0 = true,
            Expr::Closure(_) | Expr::Async(_) => {}
            _ => syn::visit::visit_expr(self, expr),
        }
    }

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    /// A macro may leave early: one of the standard library's or `tracing`'s that do not, unless
    /// its tokens hold `?`, `return`, `break` or `continue`; any other always.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let name: String =
            mac.path.segments.last().map(|segment: &syn::PathSegment| segment.ident.to_string()).unwrap_or_default();
        if !STAYS.contains(&name.as_str()) || leaves(mac.tokens.clone()) {
            self.0 = true;
        }
    }
}

/// Macros that never leave the body they are in, though their arguments may.
const STAYS: &[&str] = &[
    "println",
    "print",
    "eprintln",
    "eprint",
    "format",
    "format_args",
    "write",
    "writeln",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "vec",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "matches",
    "concat",
    "stringify",
    "line",
    "column",
    "file",
    "module_path",
    "cfg",
    "env",
    "option_env",
    "include_str",
    "include_bytes",
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "event",
    "span",
    "trace_span",
    "debug_span",
    "info_span",
    "warn_span",
    "error_span",
];

/// Whether tokens hold `?`, `return`, `break` or `continue`, outside closures' bodies or not.
fn leaves(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|tree: proc_macro2::TokenTree| match tree {
        proc_macro2::TokenTree::Punct(punct) => punct.as_char() == '?',
        proc_macro2::TokenTree::Ident(ident) => ident == "return" || ident == "break" || ident == "continue",
        proc_macro2::TokenTree::Group(group) => leaves(group.stream()),
        proc_macro2::TokenTree::Literal(_) => false,
    })
}

/// Whether `mac` is a `node!`, whose emits are its own.
fn is_node_macro(mac: &syn::Macro) -> bool {
    mac.path.segments.last().is_some_and(|segment: &syn::PathSegment| segment.ident == "node")
}

/// Finds or rewrites each `emit { … }` in a macro's tokens, as `select!`'s arms hold them, past any
/// nested `node!`; `f` gets each as an expression and returns its replacement.
fn emits_in_tokens(tokens: TokenStream, f: &mut dyn FnMut(Expr) -> Expr) -> TokenStream {
    let trees: Vec<proc_macro2::TokenTree> = tokens.into_iter().collect();
    let mut out: TokenStream = TokenStream::new();
    let mut i: usize = 0;
    while i < trees.len() {
        let bang: bool = matches!(trees.get(i + 1), Some(proc_macro2::TokenTree::Punct(p)) if p.as_char() == '!');
        let brace: Option<&proc_macro2::Group> = match trees.get(i + 1) {
            Some(proc_macro2::TokenTree::Group(group)) if group.delimiter() == proc_macro2::Delimiter::Brace => {
                Some(group)
            }
            _ => None,
        };
        match &trees[i] {
            proc_macro2::TokenTree::Ident(ident) if ident == "node" && bang => {
                let end: usize = (i + 3).min(trees.len());
                out.extend(trees[i..end].iter().cloned());
                i = end;
                continue;
            }
            proc_macro2::TokenTree::Ident(ident) if ident == "emit" && brace.is_some() => {
                let tokens: TokenStream = quote!(#ident #brace);
                match syn::parse2::<Expr>(tokens.clone()) {
                    Ok(expr) => out.extend(f(expr).to_token_stream()),
                    Err(_) => out.extend(tokens),
                }
                i += 2;
                continue;
            }
            proc_macro2::TokenTree::Group(group) => {
                let mut rebuilt: proc_macro2::Group =
                    proc_macro2::Group::new(group.delimiter(), emits_in_tokens(group.stream(), f));
                rebuilt.set_span(group.span());
                out.extend([proc_macro2::TokenTree::Group(rebuilt)]);
            }
            other => out.extend([other.clone()]),
        }
        i += 1;
    }
    out
}

/// The outputs a synchronous body emits at its top level before anything could leave it early:
/// those are never pending (spec §3.7 rule 5).
pub(super) fn never_pending(stmts: &[syn::Stmt]) -> HashSet<String> {
    let mut found: HashSet<String> = HashSet::new();
    for stmt in stmts {
        let expr: Option<&Expr> = match stmt {
            syn::Stmt::Expr(expr, _) => Some(expr),
            _ => None,
        };
        if let Some(lit) = expr.and_then(as_emit) {
            let mut exits: Exits = Exits(false);
            for field in &lit.fields {
                exits.visit_expr(&field.expr);
            }
            if exits.0 {
                break;
            }
            for field in &lit.fields {
                if let syn::Member::Named(name) = &field.member {
                    found.insert(name.to_string());
                }
            }
            continue;
        }
        let mut exits: Exits = Exits(false);
        exits.visit_stmt(stmt);
        if exits.0 {
            break;
        }
    }
    found
}

/// The statements of a block body, or none for another expression.
pub(super) fn top_stmts(body: &Expr) -> Vec<syn::Stmt> {
    match ungrouped(body) {
        Expr::Block(block) => block.block.stmts.clone(),
        _ => Vec::new(),
    }
}

/// Declares each output's token, `Out::new(i)`, before the body that emits to it.
pub(super) fn out_tokens(outputs: &[OutputSpec]) -> TokenStream {
    let tokens: Vec<TokenStream> = outputs
        .iter()
        .enumerate()
        .map(|(index, output): (usize, &OutputSpec)| -> TokenStream {
            let token: Ident = out_token(index);
            let at: u32 = index as u32;
            quote_spanned!(output.name.span()=> let #token = ::lithia::__private::Out::new(#at);)
        })
        .collect();
    quote!(#(#tokens)*)
}

/// A closure making the outputs' declarations, called after the body's emits fix their types;
/// `init_needed` unless the body runs at creation and emits the never-pending ones then.
pub(super) fn declarations(outputs: &[OutputSpec], never: &HashSet<String>, init_needed: bool) -> TokenStream {
    let decls: Vec<TokenStream> = outputs
        .iter()
        .enumerate()
        .map(|(index, output): (usize, &OutputSpec)| -> TokenStream {
            let token: Ident = out_token(index);
            let name: &Ident = &output.name;
            let never_pending: bool = never.contains(&name.to_string());
            let init: TokenStream = match (&output.init, never_pending && !init_needed) {
                (Some(init), _) => quote!(::core::option::Option::Some(#init)),
                (None, true) => quote!(::core::option::Option::None),
                (None, false) => quote_spanned!(name.span()=>
                    ::core::option::Option::Some(<_ as ::lithia::__private::OutputDefault>::__lithia_output_init())
                ),
            };
            let equals: TokenStream = match &output.equals {
                Some(equals) => quote!(.equals(#equals)),
                None => TokenStream::new(),
            };
            let implicit: TokenStream = if output.equals.is_some() || output.no_equals {
                quote!(::lithia::__private::no_implicit)
            } else {
                quote!(|__lithia_p: ::lithia::__private::Implicit<_>| {
                    #[allow(unused_imports)]
                    use ::lithia::__private::{ImplicitViaEq as _, ImplicitViaNone as _};
                    (&&__lithia_p).__lithia_implicit()
                })
            };
            quote! {
                ::lithia::__private::output_decl(
                    #token,
                    #init,
                    #never_pending,
                    ::lithia::__private::Options::new(::lithia::__private::Shape::new()) #equals,
                    #implicit,
                )
            }
        })
        .collect();
    quote!(|| -> ::std::vec::Vec<::lithia::__private::OutputDecl> { ::std::vec![#(#decls),*] })
}

/// The sub-nodes struct and the sub-graph of `__lithia_host`, whose fields `names` hold `values`. The
/// struct is generic over its handles' types, so `accessor()` and `setter()` map them (spec §3.7).
fn sub_graph_of(names: &[&Ident], values: &[TokenStream]) -> TokenStream {
    let params: Vec<Ident> = (0..names.len()).map(|i: usize| format_ident!("__lithia_T{}", i)).collect();
    let handle: TokenStream =
        quote!(::lithia::Readable + ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static);
    quote! {
        #[allow(non_camel_case_types)]
        struct __lithia_Subs<#(#params),*> {
            #(pub #names: #params,)*
        }
        impl<#(#params: ::core::clone::Clone),*> ::core::clone::Clone for __lithia_Subs<#(#params),*> {
            fn clone(&self) -> Self {
                __lithia_Subs { #(#names: ::core::clone::Clone::clone(&self.#names),)* }
            }
        }
        impl<#(#params: #handle),*> ::lithia::__private::SubNodes for __lithia_Subs<#(#params),*> {
            fn __lithia_move_dep(&self, read_only: bool) {
                #(::lithia::Readable::__lithia_move_dep(&self.#names, read_only);)*
            }
            fn __lithia_field(&self) {
                #(::lithia::__private::field_of(&self.#names);)*
            }
        }
        impl<#(#params: ::lithia::__private::View),*> ::lithia::__private::SubViews for __lithia_Subs<#(#params),*> {
            type Accessors = __lithia_Subs<#(<#params as ::lithia::__private::View>::Accessor),*>;
            type Setters = __lithia_Subs<#(<#params as ::lithia::__private::View>::Setter),*>;
            fn accessors(&self) -> Self::Accessors {
                __lithia_Subs { #(#names: ::lithia::__private::View::accessor_view(&self.#names),)* }
            }
            fn setters(&self) -> Self::Setters {
                __lithia_Subs { #(#names: ::lithia::__private::View::setter_view(&self.#names),)* }
            }
        }
        let __lithia_subs = __lithia_Subs { #(#names: #values,)* };
        ::lithia::__private::sub_graph(__lithia_host, __lithia_subs)
    }
}

/// The sub-graph of a host-node with outputs, its handles from `out` (`derived_out` or `source_out`).
pub(super) fn output_sub_graph(outputs: &[OutputSpec], source: bool) -> TokenStream {
    let names: Vec<&Ident> = outputs.iter().map(|output: &OutputSpec| &output.name).collect();
    let out: TokenStream = if source { quote!(source_out) } else { quote!(derived_out) };
    let values: Vec<TokenStream> = (0..outputs.len())
        .map(|index: usize| {
            let token: Ident = out_token(index);
            quote!(::lithia::__private::#out(&__lithia_host, #token))
        })
        .collect();
    sub_graph_of(&names, &values)
}

/// Expands a source host-node whose body runs when it is created (spec §3.7 rule 4).
pub(super) fn expand_source_host(
    outputs: &[OutputSpec],
    block: &syn::Block,
    site: &TokenStream,
    chains: &Chains,
) -> syn::Result<TokenStream> {
    let options: &TokenStream = &chains.create;
    // A body with outputs emits, as the derived and async forms check too (spec §4.6).
    scan_yields(|scan: &mut YieldScan| scan.visit_block(block))?;
    let whole: Expr = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: block.clone() });
    if let Some(at) = first_yield(&whole) {
        return Err(syn::Error::new(at, "a body with outputs emits; `yield` is for a body without them"));
    }
    let mut body: syn::Block = block.clone();
    let never: HashSet<String> = never_pending(&block.stmts);
    let mut lower: LowerEmit<'_> = LowerEmit { outputs, errors: None };
    lower.visit_block_mut(&mut body);
    if let Some(errors) = lower.errors {
        return Err(errors);
    }
    let tokens: TokenStream = out_tokens(outputs);
    let decls: TokenStream = declarations(outputs, &never, false);
    let sub_graph: TokenStream = output_sub_graph(outputs, true);
    let stmts: &[syn::Stmt] = &body.stmts;
    Ok(quote! {{
        #site
        #tokens
        let __lithia_host = ::lithia::__private::source_host(&__LITHIA_SITE, || { #(#stmts)* }, #options, #decls);
        #sub_graph
    }})
}

/// Expands a node of fields: each field `node!(value)` in order, seeing those before it, and a
/// host-node of `()` holding the node's options (spec §3.7).
pub(super) fn expand_fields(fields: &[FieldSpec], site: &TokenStream, chains: &Chains) -> TokenStream {
    let options: &TokenStream = &chains.create;
    let lets: Vec<TokenStream> = fields
        .iter()
        .map(|field: &FieldSpec| -> TokenStream {
            let name: &Ident = &field.name;
            let form: &TokenStream = &field.form;
            quote_spanned!(name.span()=> let #name = ::lithia::node!(#form);)
        })
        .collect();
    let names: Vec<&Ident> = fields.iter().map(|field: &FieldSpec| &field.name).collect();
    let values: Vec<TokenStream> = names.iter().map(|name: &&Ident| quote!(#name)).collect();
    let sub_graph: TokenStream = sub_graph_of(&names, &values);
    quote! {{
        #site
        #(#lets)*
        let __lithia_host = ::lithia::__private::source(&__LITHIA_SITE, (), #options);
        #sub_graph
    }}
}
