// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-node forms: outputs, dependencies on outputs, and nodes of fields
//! ([spec §3.7](https://lilybw.com/lithia/spec/#37-outputs-and-fields)).

use std::borrow::Cow;
use std::collections::HashSet;

use proc_macro2::{Group, Span, TokenStream};
use quote::quote;
use syn::buffer::Cursor;
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseBuffer, ParseStream, Parser, discouraged::Speculative};
use syn::punctuated::Punctuated;
use syn::{Expr, ExprAsync, ExprClosure, Ident, Token, Type, Visibility};

use crate::diagnostics;
use crate::input::{OPTIONS, OptionArg, assign_ahead, refuse_assigned};
use crate::macros::is_node_macro;
use crate::syntax::{combine, named_ahead};

/// An error at `name` if it is `node` or `r#node`, which `what`, a field or an output, may not be named.
fn refuse_reserved(name: &Ident, what: &str) -> Option<syn::Error> {
    (name.unraw() == "node").then(|| syn::Error::new_spanned(name, diagnostics::reserved_name(what)))
}

/// What a dependency path reads of the node it names, after `.node`: its state or its error
/// ([spec §3.4](https://lilybw.com/lithia/spec/#34-state-and-error)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepPart {
    /// `.node.state()`.
    State,
    /// `.node.error()`.
    Error,
}

/// A dependency on a sub-node, `|b.c|`, however deep, on a node under another name, `|b as color|`, or on a node's
/// state or error, `|b.node.state()|` and `|b.c.node.error() as failure|` ([spec §3.4], [§3.7]).
///
/// [spec §3.4]: https://lilybw.com/lithia/spec/#34-state-and-error
/// [§3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
#[derive(Clone)]
pub struct DepPath {
    /// The handle's name, `b`.
    pub base: Ident,
    /// The sub-nodes' names after it, `c`; none where the path names the handle's own node.
    pub fields: Vec<Ident>,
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
        let fields: String = self.fields.iter().map(|field: &Ident| format!(".{field}")).collect();
        let part: &str = match self.part {
            Some((DepPart::State, _)) => ".node.state()",
            Some((DepPart::Error, _)) => ".node.error()",
            None => "",
        };
        format!("{}{fields}{part}", self.base)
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

/// What follows a dependency's handle: the sub-nodes' names, then the state or the error it reads of the last.
struct PathAfterHandle {
    /// The sub-nodes' names, as `DepPath::fields` has them.
    fields: Vec<Ident>,
    /// The state or the error, as `DepPath::part` has it.
    part: Option<(DepPart, Ident)>,
}

/// Reads a path from after its handle; an error's message where it ends in `node` itself, or goes on after the state
/// or the error.
fn path_after(input: ParseStream<'_>) -> Result<PathAfterHandle, &'static str> {
    let goes_on = |input: ParseStream<'_>| -> bool { input.peek(Token![.]) && !input.peek(Token![..]) };
    let mut fields: Vec<Ident> = Vec::new();
    while goes_on(input) {
        if let Some(part) = node_part(input) {
            return if goes_on(input) {
                Err(diagnostics::PARAM)
            } else {
                Ok(PathAfterHandle { fields, part: Some(part) })
            };
        }
        let _dot: Option<Token![.]> = input.parse().ok();
        let field: Ident = input.parse().map_err(|_: syn::Error| diagnostics::PARAM)?;
        if field == "node" {
            return Err(diagnostics::NODE_ITSELF);
        }
        fields.push(field);
    }
    Ok(PathAfterHandle { fields, part: None })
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
    /// Its `resilience: …`, if given.
    pub resilience: Option<Expr>,
    /// Its `disposed: …`, if given.
    pub disposed: Option<Expr>,
}

/// One field of a node of fields: `name: form { options }`, where the form is any of `node!`'s own, or
/// `name: Type = form { options }` ([spec §3.7](https://lilybw.com/lithia/spec/#37-outputs-and-fields)).
pub struct FieldSpec {
    /// Its visibility as a field of the sub-graph; `Inherited`, private, where none is written.
    pub vis: Visibility,
    /// The field's name.
    pub name: Ident,
    /// The type of its node's value, `name: Type = form`, if written.
    pub ty: Option<Type>,
    /// The input of the `node!` it stands for: its form, and after a comma its options, if any.
    pub form: TokenStream,
}

/// What a host-node form adds to the parsed input ([spec §3.7](https://lilybw.com/lithia/spec/#37-outputs-and-fields)).
pub enum HostForm {
    /// A derived node with outputs; its closure is the input's value.
    Derived(Vec<OutputSpec>),
    /// A source node with outputs and a body that runs when it is created.
    Source(Vec<OutputSpec>, syn::Block),
    /// A source node with outputs fed by an async block; the block is the input's value.
    AsyncSource(Vec<OutputSpec>),
    /// A node of fields.
    Fields(Vec<FieldSpec>),
}

impl HostForm {
    /// Its outputs, for a form that has them.
    pub fn outputs(&self) -> Option<&[OutputSpec]> {
        match self {
            HostForm::Derived(outputs) | HostForm::Source(outputs, _) | HostForm::AsyncSource(outputs) => Some(outputs),
            HostForm::Fields(_) => None,
        }
    }
}

/// Whether braces hold what only a struct literal can: `name: value` or `..base`.
fn struct_like(content: &ParseBuffer<'_>) -> bool {
    named_ahead(content) || content.peek(Token![..])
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

/// Whether the input starts a source host-node as a field's form: what isn't a list of outputs is a value, and so is
/// what could be both where the braces after it hold options, `(n) { no_equals }` (spec §3.7).
fn source_host_in_field_ahead(input: ParseStream<'_>) -> bool {
    source_host_ahead(input) && !value_in_parens_ahead(input)
}

/// Whether the input starts a field's value in parentheses and its options, rather than outputs and a body.
fn value_in_parens_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    let outputs: syn::Result<bool> = (|| {
        let content: ParseBuffer<'_>;
        syn::parenthesized!(content in ahead);
        Ok(content.is_empty() || output_ahead(&content))
    })();
    let Ok(outputs) = outputs else { return false };
    ahead.peek(syn::token::Brace) && (!outputs || options_ahead(&ahead))
}

/// Whether the input starts as an output does: a name, alone or before `,`, `: Type` or its options.
fn output_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    let visible: bool = matches!(ahead.parse(), Ok(vis) if !matches!(vis, Visibility::Inherited));
    let name: Option<Ident> = ahead.call(Ident::parse_any).ok();
    let is_a_literal: bool = ahead.peek(syn::token::Brace) && name.as_ref().is_some_and(names_a_type);
    let goes_on: bool = ahead.is_empty()
        || ahead.peek(Token![,])
        || (ahead.peek(Token![:]) && !ahead.peek(Token![::]))
        || (ahead.peek(syn::token::Brace) && !is_a_literal);
    visible || (name.is_some() && goes_on)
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

/// Whether the input continues with `: Type` and then `,`, braces or nothing, as a typed output does.
fn output_type_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    ahead.parse::<Token![:]>().is_ok()
        && ahead.parse::<Type>().is_ok()
        && (ahead.is_empty() || ahead.peek(Token![,]) || ahead.peek(syn::token::Brace))
}

/// A type after a colon, `: Type`, if one is written; `expected` is the error where none parses, and `::f()` is no type.
fn type_after_colon(input: ParseStream<'_>, expected: &str) -> syn::Result<Option<Type>> {
    if !input.peek(Token![:]) || input.peek(Token![::]) {
        return Ok(None);
    }
    input.parse::<Token![:]>()?;
    input.parse().map(Some).map_err(|error: syn::Error| syn::Error::new(error.span(), expected))
}

/// An output's type after its name, `: Type`, if one is written.
fn output_type(input: ParseStream<'_>) -> syn::Result<Option<Type>> {
    type_after_colon(input, "expected the output's type after `:`: `name: Type { init: … }`")
}

/// A visibility where none is taken, before a dependency or an option: refused, pointing at it.
pub(crate) fn no_visibility(input: ParseStream<'_>) -> syn::Result<()> {
    match input.parse::<Visibility>()? {
        Visibility::Inherited => Ok(()),
        vis => Err(syn::Error::new_spanned(vis, diagnostics::NO_VISIBILITY)),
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
pub(crate) struct DerivedInput {
    /// The closure, with each dependency's binding as a parameter.
    pub(super) closure: ExprClosure,
    pub(super) paths: Vec<DepPath>,
    /// The names written as plain parameters, each a dependency of its own.
    pub(super) plain_params: Vec<String>,
    pub(super) outputs: Option<Vec<OutputSpec>>,
    /// The node's own type, `|x|: T`, if written.
    pub(super) host: Option<Type>,
}

/// Whether the input continues with braces that hold options and nothing else: `{ no_equals }`.
fn options_ahead(input: ParseStream<'_>) -> bool {
    input.fork().parse::<Group>().is_ok_and(|group: Group| {
        !group.stream().is_empty() && options_of(&group).is_ok_and(|all: Options| known(&all))
    })
}

/// The options a group in braces holds.
type Options = Punctuated<OptionArg, Token![,]>;

/// Reads `group` as options.
fn options_of(group: &Group) -> syn::Result<Options> {
    Punctuated::parse_terminated.parse2(group.stream())
}

/// Whether `node!` has every one of `options`.
fn known(options: &Options) -> bool {
    options.iter().all(|option: &OptionArg| OPTIONS.contains(&option.name.to_string().as_str()))
}

/// Parses a derived node's closure; see `DerivedInput`. Braces after an expression that is the body of one `in_field` are
/// the field's options, and no struct literal's.
pub(super) fn parse_derived(input: ParseStream<'_>, in_field: bool) -> syn::Result<DerivedInput> {
    let asyncness: Option<Token![async]> = input.parse()?;
    let capture: Option<Token![move]> = input.parse()?;
    let open: Token![|] = input.parse()?;
    let mut plain: Vec<(Ident, Option<Type>)> = Vec::new();
    let mut paths: Vec<DepPath> = Vec::new();
    let mut errors: Option<syn::Error> = None;
    // Each dependency is written once, and each name `as` gives is one no other dependency goes by in the body.
    let mut written: HashSet<String> = HashSet::new();
    let mut given: HashSet<String> = HashSet::new();
    let mut handles: HashSet<String> = HashSet::new();
    while !input.peek(Token![|]) {
        if input.is_empty() {
            return Err(input.error("expected `|` after the dependencies"));
        }
        if let Err(error) = no_visibility(input) {
            combine(&mut errors, error);
        }
        let start: Span = input.span();
        let ahead: ParseBuffer<'_> = input.fork();
        let mut message: Cow<'_, str> = Cow::Borrowed(diagnostics::PARAM);
        let parsed: Option<()> = (|| -> Option<()> {
            let input: &ParseBuffer<'_> = &ahead;
            if !input.peek(Ident) {
                return None;
            }
            let base: Ident = input.parse().ok()?;
            let PathAfterHandle { fields, part }: PathAfterHandle =
                path_after(input).map_err(|error: &'static str| message = Cow::Borrowed(error)).ok()?;
            let rename: Option<Ident> = match input.parse::<Option<Token![as]>>().ok()? {
                Some(_) => Some(input.parse().ok()?),
                None => None,
            };
            let typed: bool = input.peek(Token![:]) && !input.peek(Token![::]);
            let plainly: bool = fields.is_empty() && part.is_none() && rename.is_none();
            if typed && !plainly {
                message = Cow::Borrowed(diagnostics::TYPED_PATH);
                return None;
            }
            let path: DepPath = DepPath { base, fields, part, rename };
            if !written.insert(path.key()) {
                return None;
            }
            let binding: String = path.binding().to_string();
            let bound_twice: bool = given.contains(&binding) || (path.rename.is_some() && handles.contains(&binding));
            if bound_twice {
                message = Cow::Owned(diagnostics::bound_twice(&binding));
                return None;
            }
            if path.rename.is_some() {
                given.insert(binding)
            } else {
                handles.insert(binding)
            };
            if plainly {
                let ty: Option<Type> = match typed {
                    true => {
                        input.parse::<Token![:]>().ok()?;
                        Some(input.parse().ok()?)
                    }
                    false => None,
                };
                if input.peek(Token![as]) {
                    message = Cow::Borrowed(diagnostics::TYPED_PATH);
                }
                plain.push((path.base, ty));
            } else {
                paths.push(path);
            }
            if input.peek(syn::token::Brace) {
                message = Cow::Borrowed(diagnostics::DEPENDENCY_OPTIONS);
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
        skip_parens(&ahead).is_ok() && ahead.peek(syn::token::Brace) && !(in_field && value_in_parens_ahead(input))
    } {
        let content: ParseBuffer<'_>;
        syn::parenthesized!(content in input);
        outputs = given_outputs(parse_outputs(&content, false)?);
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else if bare && single_output_ahead(input, in_field) {
        outputs = Some(vec![parse_single_output(input, host.is_some())?]);
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else if host.is_some() {
        // After the node's own type a block comes, as after `-> T`: an expression there may read
        // as more of the type, `T <a as B>::c()`, so it is refused rather than guessed.
        if !input.peek(syn::token::Brace) {
            return Err(input.error(diagnostics::HOST_BODY));
        }
        let ahead: ParseBuffer<'_> = input.fork();
        let content: ParseBuffer<'_>;
        syn::braced!(content in ahead);
        if struct_like(&content) {
            return Err(input.error(diagnostics::struct_literal(true)));
        }
        Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: input.parse()? })
    } else if in_field {
        input.call(Expr::parse_without_eager_brace)?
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
    let plain_params: Vec<String> = plain.iter().map(|(ident, _): &(Ident, Option<Type>)| ident.to_string()).collect();
    Ok(DerivedInput { closure, paths, plain_params, outputs, host })
}

/// The node's own type after its parameters, `|x|: T`, if one is written (spec §3.7); `|x| ::f()` is a body.
fn host_type(input: ParseStream<'_>) -> syn::Result<Option<Type>> {
    type_after_colon(input, "expected the node's own type after `:`: `|x|: T (a, b) { … }`")
}

/// Whether the input starts one output without parentheses, then its body: `out { … }`, `pub out: Type { init: 0 } { … }`.
/// Where a name and one group of options are all a field's body is, they are an expression and the field's options.
fn single_output_ahead(input: ParseStream<'_>, in_field: bool) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    let Ok(vis): syn::Result<Visibility> = ahead.parse() else { return false };
    if ahead.parse::<Ident>().is_err() {
        return false;
    }
    // No expression starts with a visibility, nor a name with a type.
    let only_an_output: bool = !matches!(vis, Visibility::Inherited) || output_type_ahead(&ahead);
    output_type(&ahead).is_ok()
        && ahead.peek(syn::token::Brace)
        && (only_an_output || !in_field || options_then_body_ahead(&ahead) || !options_ahead(&ahead))
}

/// Whether the input continues with an output's options and then its body, `{ init: 0 } { … }`.
fn options_then_body_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    let options: bool = options_ahead(&ahead) || named_group_ahead(&ahead);
    options && ahead.parse::<Group>().is_ok() && ahead.peek(syn::token::Brace) && !options_ahead(&ahead)
}

/// Whether the input continues with braces that hold what no body does: `{ name: value }`.
fn named_group_ahead(input: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = input.fork();
    let named: syn::Result<bool> = (|| {
        let content: ParseBuffer<'_>;
        syn::braced!(content in ahead);
        Ok(struct_like(&content))
    })();
    named.unwrap_or(false)
}

/// Reads one output written without parentheses, up to its body (spec §3.7).
fn parse_single_output(input: ParseStream<'_>, after_a_type: bool) -> syn::Result<OutputSpec> {
    let vis: Visibility = input.parse()?;
    let name: Ident = input.parse()?;
    let ty: Option<Type> = output_type(input)?;
    let has_options: bool = options_then_body_ahead(input);
    let bare_name: bool = matches!(vis, Visibility::Inherited) && ty.is_none();
    if bare_name && !has_options && named_group_ahead(input) {
        return Err(syn::Error::new_spanned(&name, diagnostics::struct_literal(after_a_type)));
    }
    if let Some(error) = refuse_reserved(&name, "output") {
        return Err(error);
    }
    let mut output: OutputSpec = OutputSpec::named(vis, name, ty);
    if has_options {
        output.parse_options(input)?;
    }
    Ok(output)
}

/// Whether an output list continues with `name: value` where a type would be, as fields given a body do.
fn field_in_outputs(content: ParseStream<'_>) -> bool {
    let ahead: ParseBuffer<'_> = content.fork();
    named_ahead(&ahead) && ahead.parse::<Ident>().is_ok() && !output_type_ahead(&ahead)
}

impl OutputSpec {
    /// An output without options.
    fn named(vis: Visibility, name: Ident, ty: Option<Type>) -> OutputSpec {
        OutputSpec { vis, name, ty, init: None, equals: None, no_equals: false, resilience: None, disposed: None }
    }

    /// Reads its options, in braces after its name and type.
    fn parse_options(&mut self, input: ParseStream<'_>) -> syn::Result<()> {
        let options: ParseBuffer<'_>;
        syn::braced!(options in input);
        let parsed: Punctuated<OutputOption, Token![,]> = Punctuated::parse_terminated(&options)?;
        let mut errors: Option<syn::Error> = None;
        for option in parsed {
            match (option.name.to_string().as_str(), option.value) {
                ("init", Some(value)) if self.init.is_none() => self.init = Some(value),
                ("equals", Some(value)) if self.equals.is_none() && !self.no_equals => self.equals = Some(value),
                ("resilience", Some(value)) if self.resilience.is_none() => self.resilience = Some(value),
                ("disposed", Some(value)) if self.disposed.is_none() => self.disposed = Some(value),
                ("no_equals", None) if self.equals.is_none() && !self.no_equals => self.no_equals = true,
                (name, _) => combine(
                    &mut errors,
                    syn::Error::new_spanned(
                        &option.name,
                        format!(
                            "`{name}` is not an output's option here; an output takes `init: …`, `resilience: …`, `disposed: …`, and `equals: …` or `no_equals`, once each"
                        ),
                    ),
                ),
            }
        }
        errors.map_or(Ok(()), Err)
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
        if content.peek(syn::token::Brace)
            && let Err(error) = spec.parse_options(content)
        {
            combine(&mut errors, error);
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
            refuse_assigned(input, &name)?;
            None
        };
        Ok(OutputOption { name, value })
    }
}

/// The outputs a list declares; an empty list declares none, so its node is the one without the list (spec §3.7).
fn given_outputs(outputs: Vec<OutputSpec>) -> Option<Vec<OutputSpec>> {
    (!outputs.is_empty()).then_some(outputs)
}

/// A source host-node: its outputs, then `async [move]` and the input's value, or a block; no `HostForm` for an empty
/// list, whose node is the one without it (spec §3.7).
pub(super) fn parse_source_host(input: ParseStream<'_>) -> syn::Result<(Expr, Option<HostForm>)> {
    let content: ParseBuffer<'_>;
    syn::parenthesized!(content in input);
    let outputs: Option<Vec<OutputSpec>> = given_outputs(parse_outputs(&content, true)?);
    if input.peek(Token![async]) {
        let block: ExprAsync = input.parse()?;
        return Ok((Expr::Async(block), outputs.map(HostForm::AsyncSource)));
    }
    let block: syn::Block = input.parse()?;
    let value: Expr = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: block.clone() });
    Ok((value, outputs.map(|outputs: Vec<OutputSpec>| HostForm::Source(outputs, block))))
}

/// A field's form, read as `node!` reads its own input: a derived node's closure, a source host-node or an expression,
/// then its options with no comma. Returns the input of the field's nested `node!` (spec §3.2, §3.7).
fn parse_field_form(input: ParseStream<'_>) -> syn::Result<TokenStream> {
    let begin: Cursor<'_> = input.cursor();
    let value: Expr = if closure_ahead(input) {
        Expr::Closure(parse_derived(input, true)?.closure)
    } else if source_host_in_field_ahead(input) {
        parse_source_host(input)?.0
    } else {
        input.call(Expr::parse_without_eager_brace)?
    };
    let end: Cursor<'_> = input.cursor();
    let mut form: TokenStream = TokenStream::new();
    let mut at: Cursor<'_> = begin;
    while at != end {
        let Some((tree, next)) = at.token_tree() else { break };
        form.extend([tree]);
        at = next;
    }
    if input.peek(syn::token::Brace) {
        let options: Group = parse_field_options(input, &value)?;
        form.extend(quote!(, #options));
    }
    Ok(form)
}

/// The options in braces after a field's `value`; an error for a struct literal, which goes in parentheses, for a
/// `node!`, which holds its own, and for a second group (spec §3.2, §4.6).
fn parse_field_options(input: ParseStream<'_>, value: &Expr) -> syn::Result<Group> {
    let group: Group = input.parse()?;
    if matches!(value, Expr::Macro(call) if is_node_macro(&call.mac.path)) {
        return Err(syn::Error::new(group.span(), diagnostics::OPTIONS_AFTER_NODE));
    }
    let options: syn::Result<Options> = options_of(&group);
    if let Some(literal) = last_path(value).filter(|path: &&syn::ExprPath| {
        path.path.segments.last().is_some_and(|last: &syn::PathSegment| names_a_type(&last.ident))
    }) && !options.as_ref().is_ok_and(|all: &Options| !all.is_empty() && known(all))
    {
        let message: String = diagnostics::struct_literal_in_field(&literal.path);
        return Err(syn::Error::new_spanned(quote!(#literal #group), message));
    }
    let options: Options = options?;
    if options.len() == 1
        && let Some(OptionArg { name, value: None }) = options.first()
        && name != "no_equals"
        && may_be_outputs(value)
    {
        return Err(syn::Error::new_spanned(name, diagnostics::option_or_body(&name.to_string())));
    }
    if input.peek(syn::token::Brace) {
        return Err(input.error(diagnostics::NOT_LAST));
    }
    Ok(group)
}

/// Whether `value`, before braces, could as well be outputs before a body: `(a)` or `(a, b)`, and after parameters `a`.
fn may_be_outputs(value: &Expr) -> bool {
    let is_a_name = |expr: &Expr| -> bool { matches!(expr, Expr::Path(path) if path.path.get_ident().is_some()) };
    match value {
        Expr::Closure(closure) => is_a_name(&closure.body) || may_be_outputs(&closure.body),
        Expr::Paren(inner) => is_a_name(&inner.expr),
        Expr::Tuple(tuple) => tuple.elems.iter().all(is_a_name),
        _ => false,
    }
}

/// The path `value` ends in, after which braces would make a struct literal: `Point` in `&Point` and in `|x| Point`.
fn last_path(value: &Expr) -> Option<&syn::ExprPath> {
    match value {
        Expr::Path(path) => Some(path),
        Expr::Closure(closure) => last_path(&closure.body),
        Expr::Binary(binary) => last_path(&binary.right),
        Expr::Reference(reference) => last_path(&reference.expr),
        Expr::Unary(unary) => last_path(&unary.expr),
        Expr::Range(range) => range.end.as_deref().and_then(last_path),
        _ => None,
    }
}

/// Whether `name` is written as a type is, `Point` or `T`, rather than as a variable or a constant.
fn names_a_type(name: &Ident) -> bool {
    let name: String = name.unraw().to_string();
    name.starts_with(char::is_uppercase) && (name.chars().count() == 1 || name.contains(char::is_lowercase))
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
