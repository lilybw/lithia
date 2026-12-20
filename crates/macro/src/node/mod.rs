// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Expansion of `node!` (spec §3.1, §3.2, §4); its input is parsed by lithia-parsing.

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, Ident, Type};

pub(crate) use lithia_parsing::NodeInput;
use lithia_parsing::{DepPath, Form, Hosted, Mismatch, Naming, OutputSpec, is_internal, ungrouped};

use crate::captures::Captures;

mod derived;
mod emit;
mod exits;
mod hosted;
mod keyed;
mod options;
mod reads;
mod source;
mod target;
mod yields;

use derived::{expand_derived, param_ident};
use emit::site;
use hosted::{LowerEmit, NoEmit, expand_fields, expand_source_host};
use keyed::KeyArg;
use options::{Chains, Resolved, resolve_options};
use source::{expand_async_source, expand_source};
use target::{Target, leaf_naming, target_of};

/// The full node path of `path`, its part after `module_path!()`: joined to it by `::`, or with nothing where `path`
/// has no item, as the fallback's `@L3C9` (spec §4.3).
pub(crate) fn full_path(path: &str) -> TokenStream {
    let joint: &str = if path.starts_with('@') { "" } else { "::" };
    quote!(::core::concat!(::core::module_path!(), #joint, #path))
}

/// The module `types!()` defines its types in, which `pub use self::lithia_types::*;` brings into its own
/// (spec §4.3).
pub(crate) const TYPES_MODULE: &str = "lithia_types";

/// Gives a call's naming from its input's tokens, read from its file, for a leaf if the flag says so; `Mismatch`
/// for a named sub-graph whose tokens are not the file's.
pub(crate) type NameOf = fn(&str, bool) -> Result<Naming, Mismatch>;

/// Gives the attributes lithia's ecosystem adds to a struct local to a call, which the crate's dependencies ask
/// for: those for every view, as the struct stands for its views too (spec §4.3).
pub(crate) type Ecosystem = fn() -> TokenStream;

/// Expands `input`; `name` gives its sub-graph type's naming from the input's tokens, if it makes one, and
/// `ecosystem` the attributes of a struct of its own.
pub(crate) fn expand(input: NodeInput, name: NameOf, ecosystem: Ecosystem) -> syn::Result<TokenStream> {
    let form: Form<'_> = input.form()?;
    let resolved: Resolved = resolve_options(&input, &form)?;
    // A leaf builds no type: its naming names its site, and checks a type its `let` names.
    let target: Target = match &input.hosted {
        Some(_) => target_of(&input, &resolved, name, ecosystem)?,
        None => Target::Local(leaf_naming(&input, &form, &resolved, name)?, TokenStream::new()),
    };
    // A named type's host-node holds `()` where its own type is not written (spec §4.3).
    let unit: Type = syn::parse_quote!(());
    let own_type: Option<&Type> = match target.checked(&input)? {
        true => input.ty.as_ref().or(Some(&unit)),
        false => input.ty.as_ref(),
    };
    let target: &Target = &target;
    let site: TokenStream = site(&input.tokens, target.naming());
    let chains: Chains = Chains::of(&resolved);
    // Without `init`, `K::default()`, or a compile error naming `init` when `K` has none (spec §4.4).
    let init: TokenStream = match &resolved.init {
        Some(init) => init.to_token_stream(),
        None => quote!(<_ as ::lithia::__private::InitDefault>::__lithia_init()),
    };
    let key: Option<&KeyArg> = resolved.key.as_ref();
    let expansion: TokenStream = match (form, key) {
        (Form::Source(value), key) => expand_source(value, key, &input, &resolved, &site, &chains),
        (Form::SourceHost(..) | Form::Fields(_), Some(key)) => {
            return Err(syn::Error::new_spanned(
                key.span_token(),
                "`key` does not apply to a node with outputs or fields yet",
            ));
        }
        (Form::SourceHost(outputs, block), None) => expand_source_host(outputs, block, &site, &chains, target)?,
        (Form::Fields(fields), None) => expand_fields(fields, &site, &chains, target)?,
        (Form::AsyncSource(block), key) => {
            let outputs: Option<&[OutputSpec]> = input.hosted.as_ref().and_then(Hosted::outputs);
            expand_async_source(block, &site, &init, &chains, key, outputs, target)?
        }
        (Form::Derived(closure), key) => {
            let outputs: Option<&[OutputSpec]> = input.hosted.as_ref().and_then(Hosted::outputs);
            let (paths, plain): (&[DepPath], Option<&Vec<String>>) = (&input.paths, input.plain.as_ref());
            expand_derived(closure, &site, &init, &chains, key, paths, plain, own_type, outputs, target)?
        }
    };
    Ok(hygienic(expansion))
}

/// A value without the parentheses that keep it as it is, which would only draw `unused_parens`.
fn unparenthesized(value: &Expr) -> &Expr {
    match ungrouped(value) {
        Expr::Paren(paren) => &paren.expr,
        _ => value,
    }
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
                let mut rebuilt: proc_macro2::Group =
                    proc_macro2::Group::new(group.delimiter(), hygienic(group.stream()));
                rebuilt.set_span(group.span());
                proc_macro2::TokenTree::Group(rebuilt)
            }
            other => other,
        })
        .collect()
}

/// Lowers a block body's emits to its outputs, or refuses an `emit` in a body without outputs, a
/// `yield` in one with outputs, and a key on one (spec §3.7).
fn lower_emits(
    body: &mut syn::Block,
    outputs: Option<&[OutputSpec]>,
    yielded: Option<Span>,
    key: Option<&KeyArg>,
) -> syn::Result<()> {
    let mut expr: Expr = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: body.clone() });
    lower_emits_expr(&mut expr, outputs, yielded, key)?;
    if let Expr::Block(block) = expr {
        *body = block.block;
    }
    Ok(())
}

/// `lower_emits` for an expression body.
fn lower_emits_expr(
    body: &mut Expr,
    outputs: Option<&[OutputSpec]>,
    yielded: Option<Span>,
    key: Option<&KeyArg>,
) -> syn::Result<()> {
    let Some(outputs) = outputs else {
        let mut scan: NoEmit = NoEmit(None);
        scan.visit_expr(body);
        return scan.0.map_or(Ok(()), Err);
    };
    if let Some(at) = yielded {
        return Err(syn::Error::new(at, "a body with outputs emits; `yield` is for a body without them"));
    }
    if let Some(key) = key {
        return Err(syn::Error::new_spanned(
            key.span_token(),
            "`key` does not apply to a node with outputs or fields yet",
        ));
    }
    let mut lower: LowerEmit<'_> = LowerEmit { outputs, errors: None };
    lower.visit_expr_mut(body);
    lower.errors.map_or(Ok(()), Err)
}

/// Records the identifiers a nested `node!` captures from the enclosing body (spec §4.2).
pub(crate) fn visit_captures(input: &NodeInput, captures: &mut Captures) {
    match (&input.hosted, &input.value) {
        (Some(Hosted::Fields(fields)), _) => {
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
        (Some(Hosted::Source(_, block)), _) => captures.expr(&syn::parse_quote!(#block)),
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
    for output in input.hosted.as_ref().and_then(Hosted::outputs).unwrap_or_default() {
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

/// Adds `error` to those found so far, so every error in the input is reported at once.
fn combine(errors: &mut Option<syn::Error>, error: syn::Error) {
    match errors {
        Some(errors) => errors.combine(error),
        None => *errors = Some(error),
    }
}

/// Where a body first yields, outside the closures, async blocks and items it holds.
fn first_yield(body: &Expr) -> Option<Span> {
    struct Find(Option<Span>);
    impl<'ast> Visit<'ast> for Find {
        fn visit_expr(&mut self, expr: &'ast Expr) {
            match expr {
                Expr::Yield(found) if self.0.is_none() => self.0 = Some(found.yield_token.span),
                Expr::Closure(_) | Expr::Async(_) => {}
                _ => syn::visit::visit_expr(self, expr),
            }
        }

        fn visit_item(&mut self, _: &'ast syn::Item) {}
    }
    let mut find: Find = Find(None);
    find.visit_expr(body);
    find.0
}
