// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Derived nodes: their dependencies, reads and captures, and the closure each body form runs (spec §3.1, §4.1).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, ExprClosure, Ident, Pat, Type};

use lithia_parsing::{DepPath, OutputSpec, PARAM, ungrouped};

use super::emit::{Analysis, analyse, by_reference, capture_take, self_clone, session_begin, session_end, unpack};
use super::exits::never_completes;
use super::hosted::{declarations, never_pending, out_tokens, output_sub_graph, top_stmts, typed_value};
use super::keyed::{KeyArg, lookup_or_create, probes};
use super::options::Chains;
use super::reads::DerefReads;
use super::target::{Target, unit_tail};
use super::yields::{LowerYield, YieldScan, body_stmts, scan_yields, typed_future};
use super::{combine, first_yield, lower_emits_expr};
use crate::captures::{Class, RewriteSelf};

/// The handle a dependency path names, as the body would write it, and the span an error about it points at: `b.c`,
/// or `b.node.state()` and `b.c.node.error()`, a reader (spec §3.4, §3.7 rule 7).
fn path_handle(path: &DepPath) -> (TokenStream, Span) {
    let base: &Ident = &path.base;
    let node: TokenStream = match &path.field {
        Some(field) => quote_spanned!(field.span()=> #base.#field),
        None => quote!(#base),
    };
    match &path.part {
        Some((_, method)) => (quote_spanned!(method.span()=> #node.node.#method()), method.span()),
        None => (node, path.field.as_ref().map_or(base.span(), Ident::span)),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn expand_derived(
    closure: &ExprClosure,
    site: &TokenStream,
    init: &TokenStream,
    chains: &Chains,
    key: Option<&KeyArg>,
    paths: &[DepPath],
    plain: Option<&Vec<String>>,
    host: Option<&Type>,
    outputs: Option<&[OutputSpec]>,
    target: &Target,
) -> syn::Result<TokenStream> {
    let options: &TokenStream = &chains.create;
    // Dependencies: plain identifiers and outputs' paths, each once (spec §4.1, §3.7 rule 7).
    let mut params: Vec<Ident> = Vec::new();
    let mut checks: Vec<TokenStream> = Vec::new();
    let mut names: HashSet<String> = HashSet::new();
    let mut errors: Option<syn::Error> = None;
    for input in &closure.inputs {
        let named: Option<&Ident> = param_ident(input).filter(|ident: &&Ident| names.insert(ident.to_string()));
        let Some(ident) = named else {
            combine(&mut errors, syn::Error::new_spanned(input, PARAM));
            continue;
        };
        if let Some(ty) = param_type(input) {
            checks.push(quote_spanned!(ty.span()=> let _: &#ty = &#ident;));
        }
        params.push(ident.clone());
    }
    if let Some(errors) = errors {
        return Err(errors);
    }
    // A parameter that only binds outputs' paths is no dependency of its own; each path is one, and
    // a name written plain as well is one too (spec §3.7 rule 7).
    let plain: HashSet<String> = match plain {
        Some(plain) => plain.iter().cloned().collect(),
        None => params.iter().map(Ident::to_string).collect(),
    };
    // Each handle is taken at its parameter, so an error that it cannot be read points there.
    let mut handles: Vec<TokenStream> = params
        .iter()
        .filter(|param: &&Ident| plain.contains(&param.to_string()))
        .map(|param: &Ident| quote_spanned!(param.span()=> ::lithia::__private::node_ref(&#param)))
        .collect();
    for path in paths {
        let (handle, span): (TokenStream, Span) = path_handle(path);
        handles.push(quote_spanned!(span=> ::lithia::__private::node_ref(&#handle)));
    }
    let count: usize = handles.len();
    // A renamed output, state or error is a handle of its own, which a `move` body may take over (spec §3.4,
    // §3.7 rule 7). All are bound at once after the dependencies, so a new name may be any dependency's, `|b.c as b|`.
    let (names, values): (Vec<&Ident>, Vec<TokenStream>) = paths
        .iter()
        .filter_map(|path: &DepPath| -> Option<(&Ident, TokenStream)> {
            let rename: &Ident = path.rename.as_ref()?;
            let (handle, _): (TokenStream, Span) = path_handle(path);
            // A state's or an error's reader is made anew; an output's handle is cloned.
            let value: TokenStream = match path.part {
                Some(_) => quote_spanned!(rename.span()=> #handle),
                None => quote_spanned!(rename.span()=> ::core::clone::Clone::clone(&#handle)),
            };
            Some((rename, value))
        })
        .unzip();
    let renames: TokenStream =
        if names.is_empty() { TokenStream::new() } else { quote!(let (#(#names,)*) = (#(#values,)*);) };
    let deps: TokenStream = quote! {
        let __lithia_deps: [::lithia::__private::NodeHandle; #count] = [#(#handles),*];
        #renames
    };

    let is_async: bool = closure.asyncness.is_some();
    let moved: bool = closure.capture.is_some();
    let generator: bool = scan_yields(|scan: &mut YieldScan| scan.visit_expr(&closure.body))?;
    // A body in parentheses, as a struct literal must be (spec §3.7), is spliced without them.
    let mut body: Expr = match ungrouped(&closure.body) {
        Expr::Paren(paren) => (*paren.expr).clone(),
        _ => (*closure.body).clone(),
    };
    DerefReads::new(&plain, paths).visit_expr_mut(&mut body);
    if generator {
        LowerYield.visit_expr_mut(&mut body);
    }
    let never: HashSet<String> =
        if is_async || generator { HashSet::new() } else { never_pending(&top_stmts(&closure.body)) };
    lower_emits_expr(&mut body, outputs, first_yield(&closure.body), key)?;

    let Analysis { names: captured, classes, self_class }: Analysis = analyse(&closure.body);
    let uses_self: bool = self_class.is_some();
    let probed: TokenStream = probes(&captured, uses_self);
    // A keyed node is looked up first, so a reclaimed one with equal captures clones nothing.
    let wrap = |create: TokenStream| -> TokenStream {
        let Some(key) = key else {
            return quote! {{
                #site
                #deps
                #(#checks)*
                #create
            }};
        };
        let key_value: TokenStream = key.value();
        let key_ref: TokenStream = key.lookup();
        let body: TokenStream = lookup_or_create(
            quote!(::lithia::__private::reclaim_derived(#key_ref, &__lithia_shape, &__lithia_deps, &__lithia_probes)),
            quote!(derived),
            &chains.same,
            create,
        );
        let bind: &TokenStream = &chains.bind;
        quote! {{
            #site
            #deps
            #(#checks)*
            let __lithia_key = #key_value;
            #bind
            #probed
            #body
        }}
    };
    let takes: Vec<TokenStream> = captured
        .iter()
        .zip(&classes)
        .map(|(ident, class): (&Ident, &Class)| {
            let dependency: bool = params.iter().any(|param: &Ident| param == ident);
            capture_take(ident, class, moved, dependency)
        })
        .collect();
    let begin: TokenStream = session_begin();
    let end: TokenStream = session_end();
    if uses_self && !moved {
        RewriteSelf.visit_expr_mut(&mut body);
    }
    // An async body's value is its future's output, which the closure's type cannot name: it is
    // taken as the node's own type where it stands, so a mismatch points at it (spec §3.7).
    if let (Some(ty), true, false) = (host, is_async, generator) {
        typed_tail(&mut body, ty);
    }
    if target.unit_host()
        && let Expr::Block(block) = &mut body
    {
        unit_tail(&mut block.block.stmts);
    }
    let mut body_tokens: TokenStream = body.to_token_stream();
    {
        // Spliced after the rebinding, so a one-expression block does not trip `unused_braces`.
        if let Expr::Block(block) = &body
            && block.attrs.is_empty()
            && block.label.is_none()
        {
            let stmts: &[syn::Stmt] = &block.block.stmts;
            body_tokens = quote!(#(#stmts)*);
        }
    }
    let self_capture: TokenStream = match (&self_class, moved) {
        (Some(class), false) => self_clone(class),
        _ => TokenStream::new(),
    };

    if !is_async && !generator {
        // Synchronous body: captures live in the closure, which lives in one Arc; each run sees
        // them by reference, as every other body form does.
        let mut shared: Vec<Ident> = captured;
        if uses_self && !moved {
            shared.push(format_ident!("__self"));
        }
        let rebind: TokenStream = by_reference(&shared);
        // The node's own type, `|…|: T`, is the closure's, so a body of another type is a mismatch at its value.
        let closure_tokens: TokenStream = match (&closure.output, host) {
            (syn::ReturnType::Type(arrow, ty), _) => quote!(move || #arrow #ty { #rebind #body_tokens }),
            (syn::ReturnType::Default, Some(ty)) => quote!(move || -> #ty { #rebind #body_tokens }),
            (syn::ReturnType::Default, None) => quote!(move || { #rebind #body_tokens }),
        };
        let call: TokenStream = match outputs {
            Some(outputs) => {
                let tokens: TokenStream = out_tokens(outputs);
                let decls: TokenStream = declarations(outputs, &never, true);
                let sub_graph: TokenStream = output_sub_graph(outputs, false, target);
                quote! {
                    #tokens
                    let __lithia_host = ::lithia::__private::derived_host(
                        &__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, #closure_tokens, #options, #decls,
                    );
                    #sub_graph
                }
            }
            None => quote! {
                ::lithia::__private::derived(&__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, #closure_tokens, #options)
            },
        };
        return Ok(wrap(quote! {
            #begin
            #(#takes)*
            #self_capture
            #end
            #call
        }));
    }

    // Async bodies and generators: captures live in one Arc, cloned once per run.
    let mut kept: Vec<Ident> = captured;
    if uses_self && !moved {
        kept.push(format_ident!("__self"));
    }
    let unpacked: TokenStream = unpack(&kept);
    let call: TokenStream = if generator {
        // A generator's `-> T`, or its own type `: T`, is the type of its items.
        let item: TokenStream = match (&closure.output, host) {
            (syn::ReturnType::Type(_, ty), _) => ty.to_token_stream(),
            (syn::ReturnType::Default, Some(ty)) => ty.to_token_stream(),
            (syn::ReturnType::Default, None) => quote!(_),
        };
        quote! {
            ::lithia::__private::derived_gen(
                &__LITHIA_SITE,
                &__lithia_deps,
                &__lithia_captured,
                #init,
                move |__lithia_y: ::lithia::__private::Yielder<#item>| {
                    let __lithia_caps = ::std::sync::Arc::clone(&__lithia_caps);
                    async move {
                        #unpacked
                        #body_tokens
                    }
                },
                #options,
            )
        }
    } else if let Some(outputs) = outputs {
        let ty: Option<TokenStream> = match host {
            Some(ty) => Some(ty.to_token_stream()),
            None => never_completes(&body_stmts(&closure.body)).then(|| quote!(())),
        };
        let future: TokenStream = typed_future(ty, quote!(async move { #unpacked #body_tokens }));
        let tokens: TokenStream = out_tokens(outputs);
        let decls: TokenStream = declarations(outputs, &HashSet::new(), true);
        let sub_graph: TokenStream = output_sub_graph(outputs, false, target);
        quote! {
            #tokens
            let __lithia_host = ::lithia::__private::derived_host_async(
                &__LITHIA_SITE,
                &__lithia_deps,
                &__lithia_captured,
                #init,
                move || {
                    let __lithia_caps = ::std::sync::Arc::clone(&__lithia_caps);
                    #future
                },
                #options,
                #decls,
            );
            #sub_graph
        }
    } else {
        let ty: Option<TokenStream> = match (&closure.output, host) {
            (syn::ReturnType::Type(_, ty), _) => Some(ty.to_token_stream()),
            (syn::ReturnType::Default, Some(ty)) => Some(ty.to_token_stream()),
            (syn::ReturnType::Default, None) => never_completes(&body_stmts(&closure.body)).then(|| quote!(())),
        };
        let future: TokenStream = typed_future(ty, quote!(async move { #unpacked #body_tokens }));
        quote! {
            ::lithia::__private::derived_async(
                &__LITHIA_SITE,
                &__lithia_deps,
                &__lithia_captured,
                #init,
                move || {
                    let __lithia_caps = ::std::sync::Arc::clone(&__lithia_caps);
                    #future
                },
                #options,
            )
        }
    };
    Ok(wrap(quote! {
        #begin
        #(#takes)*
        #self_capture
        #end
        let __lithia_caps = ::std::sync::Arc::new((#(#kept,)*));
        #call
    }))
}

/// Takes the value a block body ends in as `ty`, as a typed output takes its emits.
fn typed_tail(body: &mut Expr, ty: &Type) {
    if let Expr::Block(block) = body
        && let Some(syn::Stmt::Expr(tail, None)) = block.block.stmts.last_mut()
    {
        *tail = Expr::Verbatim(typed_value(Some(ty), tail));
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

/// The type of a parameter written `name: Type`.
fn param_type(pat: &Pat) -> Option<&Type> {
    match pat {
        Pat::Type(typed) => Some(&typed.ty),
        _ => None,
    }
}
