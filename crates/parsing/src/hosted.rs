// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-node forms: outputs, dependencies on outputs, and nodes of fields (spec §3.7).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::buffer::Cursor;
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseBuffer, ParseStream, discouraged::Speculative};
use syn::punctuated::Punctuated;
use syn::{Expr, ExprAsync, ExprClosure, Ident, Token, Type, Visibility};

use crate::input::assign_ahead;
use crate::syntax::combine;

/// The message for a parameter that is neither a plain identifier nor an output's path, nor a node's state or error.
pub const PARAM: &str = "dependencies are named by plain identifiers, outputs' paths, and a node's \
                         `.node.state()` or `.node.error()`, each once";

/// The message for a dependency on a handle's `node` itself, `|b.node|`.
const NODE_ITSELF: &str = "a handle's `node` is the node itself: depend on the handle for its value, or on \
                           `.node.state()` or `.node.error()` after it for its state or its error";

/// The message for a visibility on what is no field or output: a dependency or an option.
pub const NO_VISIBILITY: &str = "only fields and outputs take a visibility";

/// The message for a field or an output named `node`, which every handle reserves for its node (spec §3.3, §4.6);
/// `what` is `"field"` or `"output"`. `reserved_name("field")` ends "rename this field".
pub fn reserved_name(what: &str) -> String {
    format!("lithia reserves `node` for access to a node's state, error and value: rename this {what}")
}

/// An error at `name` if it is `node` or `r#node`, which `what`, a field or an output, may not be named.
fn refuse_reserved(name: &Ident, what: &str) -> Option<syn::Error> {
    (name.unraw() == "node").then(|| syn::Error::new_spanned(name, reserved_name(what)))
}

/// The message for a type on a dependency on an output, `|b.c: T|`.
const TYPED_PATH: &str = "a dependency on an output takes no type; it has the output's";

/// What a dependency path reads of the node it names, after `.node`: its state or its error (spec §3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepPart {
    /// `.node.state()`.
    State,
    /// `.node.error()`.
    Error,
}

/// A dependency on an output, `|b.c|` or `|b.c as color|`, or on a node's state or error, as written in Rust:
/// `|b.node.state()|`, `|b.c.node.error() as failure|` (spec §3.4, §3.7).
#[derive(Clone)]
pub struct DepPath {
    /// The handle's name, `b`.
    pub base: Ident,
    /// The output's name, `c`, if the path names one.
    pub field: Option<Ident>,
    /// The state or the error it reads, with the method's name as written, if it reads one.
    pub part: Option<(DepPart, Ident)>,
    /// The name given with `as`, if any.
    pub rename: Option<Ident>,
}

impl DepPath {
    /// The name the body knows the dependency by: the rename, or the handle's.
    pub fn binding(&self) -> &Ident {
        self.rename.as_ref().unwrap_or(&self.base)
    }

    /// The path as written, without its rename: `b.c`, `b.node.state()`.
    pub fn key(&self) -> String {
        let field: String = self.field.as_ref().map(|field: &Ident| format!(".{field}")).unwrap_or_default();
        let part: &str = match self.part {
            Some((DepPart::State, _)) => ".node.state()",
            Some((DepPart::Error, _)) => ".node.error()",
            None => "",
        };
        format!("{}{field}{part}", self.base)
    }
}

/// `.node.state()` or `.node.error()` ahead, after a dependency's handle; the part and the method's name.
fn node_part(input: ParseStream<'_>) -> Option<(DepPart, Ident)> {
    let ahead: ParseBuffer<'_> = input.fork();
    let parsed = |ahead: ParseStream<'_>| -> syn::Result<Option<(DepPart, Ident)>> {
        ahead.parse::<Token![.]>()?;
        let node: Ident = ahead.parse()?;
        if node != "node" || !ahead.peek(Token![.]) {
            return Ok(None);
        }
        ahead.parse::<Token![.]>()?;
        let method: Ident = ahead.parse()?;
        let part: DepPart = match method.to_string().as_str() {
            "state" => DepPart::State,
            "error" => DepPart::Error,
            _ => return Ok(None),
        };
        let args: ParseBuffer<'_>;
        syn::parenthesized!(args in ahead);
        Ok(args.is_empty().then_some((part, method)))
    };
    let part: (DepPart, Ident) = parsed(&ahead).ok().flatten()?;
    input.advance_to(&ahead);
    Some(part)
}

/// One output: its visibility, name and type, and the options in braces after it.
pub struct OutputSpec {
    /// Its visibility as a field of the sub-graph; `Inherited`, private, where none is written.
    pub vis: Visibility,
    /// The output's name.
    pub name: Ident,
    /// Its type, `name: Type`, if written; the body's emits infer it otherwise.
    pub ty: Option<Type>,
    /// Its `init: …`, if given.
    pub init: Option<Expr>,
    /// Its `equals: …`, if given.
    pub equals: Option<Expr>,
    /// Whether it is given `no_equals`.
    pub no_equals: bool,
}

/// One field of a node of fields: `name: form`, where the form is any of `node!`'s own, or
/// `name: Type = form` (spec §3.7).
pub struct FieldSpec {
    /// Its visibility as a field of the sub-graph; `Inherited`, private, where none is written.
    pub vis: Visibility,
    /// The field's name.
    pub name: Ident,
    /// The type of its node's value, `name: Type = form`, if written.
    pub ty: Option<Type>,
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

/// Whether the input starts a node of fields: `name: value`, after any visibility.
pub(super) fn fields_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    ahead.parse::<Visibility>().is_ok() && named_ahead(&ahead)
}

/// Whether the input starts `name:`, and not `name::`.
fn named_ahead(input: ParseStream<'_>) -> bool {
    input.peek(Ident) && input.peek2(Token![:]) && !input.peek2(Token![::])
}

/// Whether the input continues with `: Type` and then `,`, braces or nothing, as a typed output does.
fn output_type_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    ahead.parse::<Token![:]>().is_ok()
        && ahead.parse::<Type>().is_ok()
        && (ahead.is_empty() || ahead.peek(Token![,]) || ahead.peek(syn::token::Brace))
}

/// An output's type after its name, `: Type`, if one is written.
fn output_type(input: ParseStream<'_>) -> syn::Result<Option<Type>> {
    if !input.peek(Token![:]) || input.peek(Token![::]) {
        return Ok(None);
    }
    input.parse::<Token![:]>()?;
    match input.parse() {
        Ok(ty) => Ok(Some(ty)),
        Err(error) => {
            Err(syn::Error::new(error.span(), "expected the output's type after `:`: `name: Type { init: … }`"))
        }
    }
}

/// A visibility where none is taken, before a dependency or an option: refused, pointing at it.
pub(crate) fn no_visibility(input: ParseStream<'_>) -> syn::Result<()> {
    match input.parse::<Visibility>()? {
        Visibility::Inherited => Ok(()),
        vis => Err(syn::Error::new_spanned(vis, NO_VISIBILITY)),
    }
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
    /// The node's own type, `|x|: T`, if written.
    pub(super) host: Option<Type>,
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
        if let Err(error) = no_visibility(input) {
            combine(&mut errors, error);
        }
        let start: Span = input.span();
        let ahead: ParseBuffer<'_> = input.fork();
        let mut message: &str = PARAM;
        let parsed: Option<()> = (|| -> Option<()> {
            let input: &ParseBuffer<'_> = &ahead;
            if !input.peek(Ident) {
                return None;
            }
            let base: Ident = input.parse().ok()?;
            if input.peek(Token![.]) && !input.peek(Token![..]) {
                let mut part: Option<(DepPart, Ident)> = node_part(input);
                let mut field: Option<Ident> = None;
                if part.is_none() {
                    input.parse::<Token![.]>().ok()?;
                    let named: Ident = input.parse().ok()?;
                    part = node_part(input);
                    if named == "node" && part.is_none() {
                        message = NODE_ITSELF;
                        return None;
                    }
                    field = Some(named);
                }
                if input.peek(Token![.]) {
                    return None;
                }
                let rename: Option<Ident> = if input.peek(Token![as]) {
                    input.parse::<Token![as]>().ok()?;
                    Some(input.parse().ok()?)
                } else {
                    None
                };
                if input.peek(Token![:]) && !input.peek(Token![::]) {
                    message = TYPED_PATH;
                    return None;
                }
                let path: DepPath = DepPath { base, field, part, rename };
                if !names.insert(path.key())
                    || path.rename.as_ref().is_some_and(|r: &Ident| !names.insert(r.to_string()))
                {
                    return None;
                }
                paths.push(path);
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
                    syn::Error::new(start, message)
                } else {
                    syn::Error::new_spanned(taken, message)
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
    let host: Option<Type> = match output {
        syn::ReturnType::Default => host_type(input)?,
        syn::ReturnType::Type(..) => None,
    };
    // Outputs follow the parameters, or the node's own type after them; never `-> T`.
    let bare: bool = matches!(output, syn::ReturnType::Default);
    let mut outputs: Option<Vec<OutputSpec>> = None;
    let body: Expr = if bare && input.peek(syn::token::Paren) && {
        let ahead: ParseBuffer<'_> = input.fork();
        skip_parens(&ahead).is_ok() && ahead.peek(syn::token::Brace)
    } {
        let content: ParseBuffer<'_>;
        syn::parenthesized!(content in input);
        outputs = Some(parse_outputs(&content, false)?);
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else if bare && input.peek(Ident) && input.peek2(syn::token::Brace) {
        let ahead: ParseBuffer<'_> = input.fork();
        let name: Ident = ahead.parse()?;
        let content: ParseBuffer<'_>;
        syn::braced!(content in ahead);
        if struct_like(&content) {
            return Err(syn::Error::new_spanned(&name, struct_literal(host.is_some())));
        }
        let name: Ident = input.parse()?;
        if let Some(error) = refuse_reserved(&name, "output") {
            return Err(error);
        }
        outputs = Some(vec![OutputSpec::named(Visibility::Inherited, name, None)]);
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else if bare && single_output_ahead(input) {
        // `|x| pub name: Type { … }`: a visibility or a type makes it an output, as no expression starts so.
        let vis: Visibility = input.parse()?;
        let name: Ident = input.parse()?;
        if let Some(error) = refuse_reserved(&name, "output") {
            return Err(error);
        }
        let ty: Option<Type> = output_type(input)?;
        outputs = Some(vec![OutputSpec::named(vis, name, ty)]);
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else if host.is_some() {
        // After the node's own type a block comes, as after `-> T`: an expression there may read
        // as more of the type, `T <a as B>::c()`, so it is refused rather than guessed.
        if !input.peek(syn::token::Brace) {
            return Err(input.error(HOST_BODY));
        }
        let ahead: ParseBuffer<'_> = input.fork();
        let content: ParseBuffer<'_>;
        syn::braced!(content in ahead);
        if struct_like(&content) {
            return Err(input.error(struct_literal(true)));
        }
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
    Ok(Derived { closure, paths, plain, outputs, host })
}

/// The message for what follows the node's own type and is neither outputs and a block nor a block.
const HOST_BODY: &str =
    "after the node's own type come its outputs and a block, or a block: `|x|: T (a, b) { … }`, `|x|: T { … }`";

/// The message for a struct literal written as a body; `typed` after the node's own type.
fn struct_literal(typed: bool) -> &'static str {
    if typed {
        "a struct literal returned from a body is written in its block: `|x|: T { Name { … } }`"
    } else {
        "a struct literal returned from a body is written in parentheses: `|x| (name { … })`"
    }
}

/// The node's own type after its parameters, `|x|: T`, if one is written (spec §3.7); `|x| ::f()` is a body.
fn host_type(input: ParseStream<'_>) -> syn::Result<Option<Type>> {
    if !input.peek(Token![:]) || input.peek(Token![::]) {
        return Ok(None);
    }
    input.parse::<Token![:]>()?;
    match input.parse() {
        Ok(ty) => Ok(Some(ty)),
        Err(error) => {
            Err(syn::Error::new(error.span(), "expected the node's own type after `:`: `|x|: T (a, b) { … }`"))
        }
    }
}

/// Whether the input starts one output with a visibility or a type, then its body: `pub name: Type { … }`.
fn single_output_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    let Ok(vis): syn::Result<Visibility> = ahead.parse() else { return false };
    if ahead.parse::<Ident>().is_err() {
        return false;
    }
    let typed: bool = output_type_ahead(&ahead);
    (typed || !matches!(vis, Visibility::Inherited)) && output_type(&ahead).is_ok() && ahead.peek(syn::token::Brace)
}

/// Whether an output list continues with `name: value` where a type would be, as fields given a body do.
fn field_in_outputs(content: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = content.fork();
    named_ahead(&ahead) && ahead.parse::<Ident>().is_ok() && !output_type_ahead(&ahead)
}

impl OutputSpec {
    /// An output without options.
    fn named(vis: Visibility, name: Ident, ty: Option<Type>) -> OutputSpec {
        OutputSpec { vis, name, ty, init: None, equals: None, no_equals: false }
    }
}

/// A list of outputs, `a, pub b: u32 { init: 0 }`; `in_source` where `name: value` means fields given a body.
pub(super) fn parse_outputs(content: ParseStream<'_>, in_source: bool) -> syn::Result<Vec<OutputSpec>> {
    let mut outputs: Vec<OutputSpec> = Vec::new();
    let mut errors: Option<syn::Error> = None;
    let mut names: HashSet<String> = HashSet::new();
    while !content.is_empty() {
        let vis: Visibility = content.parse()?;
        if in_source && field_in_outputs(content) {
            return Err(content.error(
                "a node of fields has no body of its own; declare outputs to give it one: `node!((a, b) { … })`",
            ));
        }
        let name: Ident = match content.parse() {
            Ok(name) => name,
            Err(_) => return Err(content.error("expected an output's name, its options in braces: `name { init: … }`")),
        };
        // `r#high` and `high` are one name, as a struct's fields are.
        let plain: Ident = name.unraw();
        if let Some(error) = refuse_reserved(&name, "output") {
            combine(&mut errors, error);
        } else if !names.insert(plain.to_string()) {
            combine(&mut errors, syn::Error::new_spanned(&name, format!("output `{plain}` is named twice")));
        }
        let ty: Option<Type> = output_type(content)?;
        let mut spec: OutputSpec = OutputSpec::named(vis, name, ty);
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
        no_visibility(input)?;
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

/// A field's type, `Type =`, where a type parses and a top-level `=` follows it; `x: a = b` is typed.
fn field_type(input: ParseStream<'_>) -> syn::Result<Option<Type>> {
    let ahead: ParseBuffer<'_> = input.fork();
    let typed: Option<Type> = ahead.parse::<Type>().ok().filter(|_: &Type| assign_ahead(&ahead));
    if typed.is_some() {
        input.advance_to(&ahead);
        input.parse::<Token![=]>()?;
    }
    Ok(typed)
}

/// The fields of a node of fields, up to its options.
pub(super) fn parse_fields(input: ParseStream<'_>) -> syn::Result<Vec<FieldSpec>> {
    let mut fields: Vec<FieldSpec> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    let mut errors: Option<syn::Error> = None;
    loop {
        let vis: Visibility = input.parse()?;
        let name: Ident = input.parse()?;
        input.parse::<Token![:]>()?;
        let ty: Option<Type> = field_type(input)?;
        let form: TokenStream = parse_field_form(input)?;
        let plain: Ident = name.unraw();
        if let Some(error) = refuse_reserved(&name, "field") {
            combine(&mut errors, error);
        } else if !names.insert(plain.to_string()) {
            combine(&mut errors, syn::Error::new_spanned(&name, format!("field `{plain}` is named twice")));
        }
        fields.push(FieldSpec { vis, name, ty, form });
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
