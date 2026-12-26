// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Expansion of `node!` (spec §3.1, §3.2, §4); its input is parsed by lithia-parsing.

use crate::captures::CaptureAnalyzer;
use derived::{expand_derived, param_ident};
use emitted_pieces::site;
use hosted::{EmitPlace, EmitScan, LowerEmit, OwnValue, bind_run, emitting_block, expand_fields, expand_source_host};
use keyed::KeyArg;
use lithia_parsing::diagnostics;
use lithia_parsing::hosted::{DepPath, HostForm, OutputSpec};
use lithia_parsing::input::{Form, is_internal};
use lithia_parsing::site::{Mismatch, Naming};
use lithia_parsing::syntax::{awaits, leaves, regrouped, ungroup_all};
use options::{OptionChains, ResolvedOptions, resolve_options};
use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use source::{expand_async_source, expand_source};
use std::collections::HashSet;
use syn::visit_mut::VisitMut;
use syn::{Expr, Ident, Type};
use target::{SubGraphTarget, leaf_naming, target_of};

pub(crate) use lithia_parsing::input::NodeInput;

mod derived;
mod emitted_pieces;
mod emitting;
mod hosted;
mod keyed;
mod options;
mod reads;
mod source;
mod target;

/// The full node path of `path`, its part after `module_path!()`: joined to it by `::`, or with nothing where `path`
/// has no item, as the fallback's `@L3C9` (spec §4.3).
pub(crate) fn full_path(path: &str) -> TokenStream {
    let joint: &str = if path.starts_with('@') { "" } else { "::" };
    quote!(::core::concat!(::core::module_path!(), #joint, #path))
}

/// Gives a call's naming from its input's tokens, read from its file, for a leaf if the flag says so; `Mismatch`
/// for a named sub-graph whose tokens are not the file's.
pub(crate) type NameOf = fn(&str, bool) -> Result<Naming, Mismatch>;

/// Gives the attributes lithia's ecosystem adds to a struct local to a call, which the crate's dependencies ask
/// for: those for every view, as the struct stands for its views too (spec §4.3).
pub(crate) type EcosystemAttributesFn = fn() -> TokenStream;

/// Expands `input`; `name` gives its sub-graph type's naming from the input's tokens, if it makes one, and
/// `ecosystem` the attributes of a struct of its own.
pub(crate) fn expand(input: NodeInput, name: NameOf, ecosystem: EcosystemAttributesFn) -> syn::Result<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    // A block that emits is a body, whose value is what it emits: a source host-node's, without outputs (spec §3.6).
    let form: Form<'_> = match input.form()? {
        Form::Source(value) => {
            emitting_block(value).map_or(Form::Source(value), |block: &syn::Block| Form::SourceHost(&[], block))
        }
        form => form,
    };
    // A source node's value or block that awaits is an async block, though no `async` marks it (spec §3.1).
    let awaiting: Option<syn::ExprAsync> = awaiting_block(&form)?;
    let form: Form<'_> = awaiting.as_ref().map_or(form, Form::AsyncSource);
    let resolved: ResolvedOptions = resolve_options(&input, &form)?;
    // A leaf builds no type: its naming names its site, and checks a type its `let` names.
    let target: SubGraphTarget = match &input.hosted {
        Some(_) => target_of(&input, &resolved, name, ecosystem)?,
        None => SubGraphTarget::Local(leaf_naming(&input, &form, &resolved, name)?, TokenStream::new()),
    };
    // A named type's host-node holds `()` where its own type is not written (spec §4.3).
    let unit: Type = syn::parse_quote!(());
    let own_type: Option<&Type> = match target.checked(&input)? {
        true => input.ty.as_ref().or(Some(&unit)),
        false => input.ty.as_ref(),
    };
    let target: &SubGraphTarget = &target;
    let site: TokenStream = site(&input.tokens, target.naming());
    let chains: OptionChains = OptionChains::of(&resolved);
    // Without `init`, `K::default()`, or a compile error naming `init` when `K` has none (spec §4.4).
    let init: TokenStream = match &resolved.init {
        Some(init) => init.to_token_stream(),
        None => quote!(<_ as #lithia::__private::InitDefault>::__lithia_init()),
    };
    let key: Option<&KeyArg> = resolved.key.as_ref();
    let expansion: TokenStream = match (form, key) {
        (Form::Source(value), key) => {
            // A value that is no block is no body, which alone emits (spec §3.6).
            if let Some(emit) = EmitScan::of(value).first {
                return Err(syn::Error::new_spanned(emit, diagnostics::EMIT_OUTSIDE_A_BODY));
            }
            expand_source(value, key, &input, &resolved, &site, &chains)
        }
        (Form::SourceHost([], _), Some(key)) => {
            return Err(syn::Error::new_spanned(key.span_token(), diagnostics::KEY_ON_AN_EMITTING_BLOCK));
        }
        (Form::SourceHost(..) | Form::Fields(_), Some(key)) => {
            return Err(key_beside_sub_nodes(key));
        }
        (Form::SourceHost(outputs, block), None) => {
            let own: OwnValue<'_> = OwnValue { init: resolved.init.as_ref(), holds: resolved.holds.as_ref() };
            expand_source_host(outputs, block, &site, own, &chains, target)?
        }
        (Form::Fields(fields), None) => expand_fields(fields, &site, &chains, target)?,
        (Form::AsyncSource(block), key) => {
            let outputs: Option<&[OutputSpec]> = input.hosted.as_ref().and_then(HostForm::outputs);
            let holds: Option<&Expr> = resolved.holds.as_ref();
            expand_async_source(block, &site, &init, &chains, key, outputs, holds, target)?
        }
        (Form::Derived(closure), key) => {
            let outputs: Option<&[OutputSpec]> = input.hosted.as_ref().and_then(HostForm::outputs);
            let (paths, plain): (&[DepPath], Option<&Vec<String>>) = (&input.paths, input.plain_params.as_ref());
            let holds: Option<&Expr> = resolved.holds.as_ref();
            expand_derived(closure, &site, &init, &chains, key, paths, plain, own_type, outputs, holds, target)?
        }
    };
    Ok(hygienic(expansion))
}

/// The async block a source node's value or block that awaits stands for; an error for a value that leaves the function
/// around `node!`, whose value stands in the node's block (spec §3.1).
fn awaiting_block(form: &Form<'_>) -> syn::Result<Option<syn::ExprAsync>> {
    let (code, block): (Expr, syn::Block) = match form {
        Form::Source(value) => {
            if let Some(at) = leaves(value) {
                return Err(syn::Error::new(at, diagnostics::LEAVES_THE_DECLARATION));
            }
            let block: syn::Block = match ungroup_all(value) {
                Expr::Block(body) if body.label.is_none() && body.attrs.is_empty() => body.block.clone(),
                _ => syn::parse_quote!({ #value }),
            };
            ((*value).clone(), block)
        }
        Form::SourceHost(_, block) => (
            Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: (*block).clone() }),
            (*block).clone(),
        ),
        _ => return Ok(None),
    };
    let Some(at) = awaits(&code) else { return Ok(None) };
    Ok(Some(syn::parse_quote_spanned!(at=> async #block)))
}

/// Gives the expansion's own names mixed-site hygiene where they stand: the user's code, which
/// cannot write them, cannot reach them either, and every use the expansion makes still does.
fn hygienic(tokens: TokenStream) -> TokenStream {
    tokens
        .into_iter()
        .map(|tree: proc_macro2::TokenTree| match tree {
            proc_macro2::TokenTree::Ident(mut ident) if is_internal(&ident) => {
                ident.set_span(Span::mixed_site().located_at(ident.span()));
                proc_macro2::TokenTree::Ident(ident)
            }
            proc_macro2::TokenTree::Group(group) => {
                proc_macro2::TokenTree::Group(regrouped(&group, hygienic(group.stream())))
            }
            other => other,
        })
        .collect()
}

/// Wraps a body's future so its output is `ty`, when one is known.
fn typed_future(ty: Option<TokenStream>, future: TokenStream) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    match ty {
        Some(ty) => quote!(#lithia::__private::output::<#ty, _>(#future)),
        None => future,
    }
}

/// What a body's emits may write: its node's `outputs`, and its own value, whose type is known where it is `held`,
/// unless `no_node` says why not; and where they stand (spec §3.6, §3.7).
struct EmitTargets<'a> {
    outputs: Option<&'a [OutputSpec]>,
    held: bool,
    no_node: Option<&'static str>,
    place: EmitPlace,
}

/// What lowering a body's emits found: whether it emits, whether its node's own value, and how many of its emits say
/// whether it waits.
#[derive(Clone, Copy, Default)]
struct LoweredEmits {
    any: bool,
    node: bool,
    waits: usize,
}

/// The error for a `key` on a node with outputs or fields.
fn key_beside_sub_nodes(key: &KeyArg) -> syn::Error {
    syn::Error::new_spanned(key.span_token(), "`key` does not apply to a node with outputs or fields yet")
}

/// Lowers a block body's emits, or refuses one its node does not take and a key on a node with outputs (spec §3.7);
/// what it found.
fn lower_emits(body: &mut syn::Block, targets: &EmitTargets<'_>, key: Option<&KeyArg>) -> syn::Result<LoweredEmits> {
    let mut expr: Expr = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: body.clone() });
    let lowered: LoweredEmits = lower_emits_expr(&mut expr, targets, key)?;
    if let Expr::Block(block) = expr {
        *body = block.block;
    }
    Ok(lowered)
}

/// `lower_emits` for an expression body.
fn lower_emits_expr(body: &mut Expr, targets: &EmitTargets<'_>, key: Option<&KeyArg>) -> syn::Result<LoweredEmits> {
    let &EmitTargets { outputs, held, no_node, place }: &EmitTargets<'_> = targets;
    if let (Some(_), Some(key)) = (outputs, key) {
        return Err(key_beside_sub_nodes(key));
    }
    let scan: EmitScan = EmitScan::of(body);
    // A body that emits nothing is left as it is written.
    if scan.first.is_none() {
        return Ok(LoweredEmits::default());
    }
    let mut lower: LowerEmit<'_> = LowerEmit::new(outputs.unwrap_or_default(), held, no_node, place);
    lower.visit_expr_mut(body);
    let waits: usize = lower.waits;
    if let Some(errors) = lower.errors {
        return Err(errors);
    }
    match body {
        Expr::Block(block) if block.attrs.is_empty() && block.label.is_none() => bind_run(&mut block.block.stmts),
        body => {
            let mut block: syn::Block = syn::parse_quote!({ #body });
            bind_run(&mut block.stmts);
            *body = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block });
        }
    }
    Ok(LoweredEmits { any: true, node: scan.node, waits })
}

/// Records the identifiers a nested `node!` captures from the enclosing body (spec §4.2).
pub(crate) fn visit_captures(input: &NodeInput, captures: &mut CaptureAnalyzer) {
    match (&input.hosted, &input.value) {
        (Some(HostForm::Fields(fields)), _) => {
            // Each field is a nested `node!`, read again as one, that sees the fields before it as a
            // later `let` sees an earlier one, so their names are not captured (spec §3.7).
            captures.push();
            for field in fields {
                if let Ok(nested) = syn::parse2::<NodeInput>(field.form.clone()) {
                    visit_captures(&nested, captures);
                }
                captures.bind(&field.name);
            }
            captures.pop();
        }
        (Some(HostForm::Source(_, block)), _) => captures.expr(&syn::parse_quote!(#block)),
        (_, Expr::Closure(closure)) => {
            // A renamed output is a name the body gives it; its host-node is what it captures.
            let renamed: HashSet<String> =
                input.paths.iter().filter_map(|path: &DepPath| path.rename.as_ref().map(Ident::to_string)).collect();
            for param in &closure.inputs {
                if let Some(ident) = param_ident(param)
                    && !renamed.contains(&ident.to_string())
                {
                    captures.read_ident(ident);
                }
            }
            for path in &input.paths {
                captures.read_ident(&path.base);
            }
            captures.expr(&closure.body);
        }
        (_, other) => captures.expr(other),
    }
    for output in input.hosted.as_ref().and_then(HostForm::outputs).unwrap_or_default() {
        for value in [&output.init, &output.equals].into_iter().flatten() {
            captures.expr(value);
        }
    }
    for option in &input.options {
        let Some(value) = &option.value else { continue };
        match (option.name == "key", value) {
            // A key closure's parameters name variables of the enclosing scope.
            (true, Expr::Closure(closure)) => {
                for param in &closure.inputs {
                    if let Some(ident) = param_ident(param) {
                        captures.read_ident(ident);
                    }
                }
                captures.expr(&closure.body);
            }
            _ => captures.expr(value),
        }
    }
}
