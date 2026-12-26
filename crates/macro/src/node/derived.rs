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

use lithia_parsing::diagnostics::{PARAM, emit_of_a_unit_host};
use lithia_parsing::hosted::{DepPath, OutputSpec};
use lithia_parsing::syntax::{YieldScan, awaits, body_stmts, combine, never_completes, refuse_yield, ungroup_all};

use super::emitted_pieces::{
    Analysis, analyse, by_reference, capture_take, self_clone, session_begin, session_end, unpack,
};
use super::emitting::{node_token, own_token, returned_value_end, returns_nothing};
use super::hosted::{
    awaits_tokens, chroma_of, declarations, declarations_by_kind, never_pending, out_tokens, output_sub_graph,
    returned_kind, typed_value,
};
use super::keyed::{KeyArg, detectors, lookup_or_create};
use super::options::OptionChains;
use super::reads::DerefReads;
use super::target::{SubGraphTarget, unit_tail};
use super::{EmitTargets, LoweredEmits, lower_emits_expr, typed_future};
use crate::captures::{CaptureClass, RewriteSelf};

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

/// A derived node's dependencies: its parameters, the type checks of those written typed, the names that are
/// dependencies of their own, and the tokens that bind them (spec §4.1, §3.7 rule 7).
struct Dependencies {
    params: Vec<Ident>,
    checks: Vec<TokenStream>,
    plain_params: HashSet<String>,
    tokens: TokenStream,
}

/// Reads a closure's dependencies: plain identifiers and outputs' paths, each once (spec §4.1, §3.7 rule 7).
fn dependencies(
    closure: &ExprClosure,
    paths: &[DepPath],
    plain_params: Option<&Vec<String>>,
) -> syn::Result<Dependencies> {
    let lithia: TokenStream = crate::krate::lithia();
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
    let plain_params: HashSet<String> = match plain_params {
        Some(plain_params) => plain_params.iter().cloned().collect(),
        None => params.iter().map(Ident::to_string).collect(),
    };
    // Each handle is taken at its parameter, so an error that it cannot be read points there.
    let mut handles: Vec<TokenStream> = params
        .iter()
        .filter(|param: &&Ident| plain_params.contains(&param.to_string()))
        .map(|param: &Ident| {
            let lithia: TokenStream = crate::krate::lithia_at(param.span());
            quote_spanned!(param.span()=> #lithia::__private::node_handle_of(&#param))
        })
        .collect();
    for path in paths {
        let (handle, span): (TokenStream, Span) = path_handle(path);
        handles.push({
            let lithia: TokenStream = crate::krate::lithia_at(span);
            quote_spanned!(span=> #lithia::__private::node_handle_of(&#handle))
        });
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
    let tokens: TokenStream = quote! {
        let __lithia_deps: [#lithia::__private::NodeHandle; #count] = [#(#handles),*];
        #renames
    };
    Ok(Dependencies { params, checks, plain_params, tokens })
}

/// A derived node's body as its closure runs it: reads dereferenced, emits lowered, `self` renamed, and the
/// captures it takes, with whether it is async, `move` and never pending where it emits.
struct AnalysedBody {
    tokens: TokenStream,
    /// The body as written, an async block's own block where the body is one.
    written: Expr,
    is_async: bool,
    /// Whether nothing written says if it is async, so its value's type decides (spec §3.1).
    by_type: bool,
    moved: bool,
    /// What it emits (spec §3.6).
    emits: LoweredEmits,
    never: HashSet<String>,
    captured: Vec<Ident>,
    classes: Vec<CaptureClass>,
    self_class: Option<CaptureClass>,
}

/// The body a closure writes, an async block's own block where it is one, and whether it is async: written
/// `async |…|`, an async block, or a body that awaits (spec §3.1).
fn written_body(closure: &ExprClosure) -> (Expr, bool) {
    if closure.asyncness.is_some() {
        return ((*closure.body).clone(), true);
    }
    if let Expr::Async(block) = ungroup_all(&closure.body) {
        let block: syn::ExprBlock = syn::ExprBlock { attrs: Vec::new(), label: None, block: block.block.clone() };
        return (Expr::Block(block), true);
    }
    let awaited: bool = awaits(&closure.body).is_some();
    ((*closure.body).clone(), awaited)
}

/// Rewrites a closure's body for its node: `host` its own type, `outputs` those it emits to (spec §3.1, §3.7, §16).
#[allow(clippy::too_many_arguments)]
fn body(
    closure: &ExprClosure,
    deps: &Dependencies,
    paths: &[DepPath],
    host: Option<&Type>,
    held: bool,
    outputs: Option<&[OutputSpec]>,
    key: Option<&KeyArg>,
    target: &SubGraphTarget,
) -> syn::Result<AnalysedBody> {
    let (written, is_async): (Expr, bool) = written_body(closure);
    let moved: bool = closure.capture.is_some();
    refuse_yield(|scan: &mut YieldScan| scan.visit_expr(&written))?;
    let parenthesized: bool = matches!(ungroup_all(&written), Expr::Paren(_));
    // Where neither `async`, an async block nor an `.await` says, and no type is written, the value's type decides
    // whether the body is async; a body in parentheses keeps its value as it is (spec §3.1).
    let by_type: bool =
        !is_async && !parenthesized && host.is_none() && matches!(closure.output, syn::ReturnType::Default);
    // A body in parentheses, as a struct literal must be (spec §3.7), is spliced without them.
    let mut body: Expr = match ungroup_all(&written) {
        Expr::Paren(paren) => (*paren.expr).clone(),
        _ => written.clone(),
    };
    DerefReads::new(&deps.plain_params, paths).visit_expr_mut(&mut body);
    let never: HashSet<String> =
        if is_async { HashSet::new() } else { never_pending(&body_stmts(ungroup_all(&written))) };
    let no_node: Option<&'static str> = target.unit_host().then(|| emit_of_a_unit_host(false));
    let held: bool = held || host.is_some();
    let emits: LoweredEmits = lower_emits_expr(&mut body, &EmitTargets { outputs, held, no_node }, key)?;
    let Analysis { names: captured, classes, self_class }: Analysis = analyse(&written);
    if self_class.is_some() && !moved {
        RewriteSelf.visit_expr_mut(&mut body);
    }
    // An async body's value is its future's output, which the closure's type cannot name: it is
    // taken as the node's own type where it stands, so a mismatch points at it (spec §3.7).
    if let (Some(ty), true) = (typed_value_of(host, emits.node, &written), is_async) {
        typed_tail(&mut body, ty);
    }
    if target.unit_host()
        && let Expr::Block(block) = &mut body
    {
        unit_tail(&mut block.block.stmts);
    }
    // Spliced after the rebinding, so a one-expression block does not trip `unused_braces`.
    let tokens: TokenStream = match &body {
        Expr::Block(block) if block.attrs.is_empty() && block.label.is_none() => {
            let stmts: &[syn::Stmt] = &block.block.stmts;
            quote!(#(#stmts)*)
        }
        _ => body.to_token_stream(),
    };
    Ok(AnalysedBody { tokens, written, is_async, by_type, moved, emits, never, captured, classes, self_class })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn expand_derived(
    closure: &ExprClosure,
    site: &TokenStream,
    init: &TokenStream,
    chains: &OptionChains,
    key: Option<&KeyArg>,
    paths: &[DepPath],
    plain_params: Option<&Vec<String>>,
    host: Option<&Type>,
    outputs: Option<&[OutputSpec]>,
    holds: Option<&Expr>,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let deps: Dependencies = dependencies(closure, paths, plain_params)?;
    let body: AnalysedBody = body(closure, &deps, paths, host, holds.is_some(), outputs, key, target)?;
    let uses_self: bool = body.self_class.is_some();
    let probed: TokenStream = detectors(&body.captured, uses_self);
    let takes: Vec<TokenStream> = body
        .captured
        .iter()
        .zip(&body.classes)
        .map(|(ident, class): (&Ident, &CaptureClass)| {
            let dependency: bool = deps.params.iter().any(|param: &Ident| param == ident);
            capture_take(ident, class, body.moved, dependency)
        })
        .collect();
    let self_capture: TokenStream = match (&body.self_class, body.moved) {
        (Some(class), false) => self_clone(class),
        _ => TokenStream::new(),
    };
    let mut kept: Vec<Ident> = body.captured.clone();
    if uses_self && !body.moved {
        kept.push(format_ident!("__self"));
    }
    let (begin, end): (TokenStream, TokenStream) = (session_begin(), session_end());
    let create: TokenStream = if body.emits.node || (body.emits.any && !body.is_async) {
        let call: TokenStream =
            emitting_call(closure, &body, &kept, host, outputs, holds, init, &chains.creation, target);
        // An async body's captures live in one Arc, cloned once per run.
        let caps: TokenStream = match body.is_async {
            true => quote!(let __lithia_caps = ::std::sync::Arc::new((#(#kept,)*));),
            false => TokenStream::new(),
        };
        quote! {
            #begin
            #(#takes)*
            #self_capture
            #end
            #caps
            #call
        }
    } else if !body.is_async {
        let call: TokenStream = sync_call(closure, &body, &kept, host, outputs, holds, init, &chains.creation, target);
        quote! {
            #begin
            #(#takes)*
            #self_capture
            #end
            #call
        }
    } else {
        let call: TokenStream = async_call(closure, &body, &kept, host, outputs, init, &chains.creation, target);
        quote! {
            #begin
            #(#takes)*
            #self_capture
            #end
            let __lithia_caps = ::std::sync::Arc::new((#(#kept,)*));
            #call
        }
    };
    Ok(wrapped(create, site, &deps, key, chains, &probed))
}

/// The creation of a derived node, around `create`: a keyed node is looked up first, so a reclaimed one with equal
/// captures clones nothing (spec §4.7).
fn wrapped(
    create: TokenStream,
    site: &TokenStream,
    deps: &Dependencies,
    key: Option<&KeyArg>,
    chains: &OptionChains,
    probed: &TokenStream,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let Dependencies { checks, tokens: deps, .. }: &Dependencies = deps;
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
        {
            let reads: &TokenStream = &chains.reads;
            quote!(#lithia::__private::reclaim_derived(#key_ref, &__lithia_shape, &__lithia_deps, &__lithia_probes, #reads))
        },
        quote!(derived),
        &chains.reclaim,
        create,
    );
    let bind: &TokenStream = &chains.binding;
    quote! {{
        #site
        #deps
        #(#checks)*
        let __lithia_key = #key_value;
        #bind
        #probed
        #body
    }}
}

/// The creation call of a synchronous body: its captures live in the closure, which lives in one Arc; each run sees
/// them by reference, as every other body form does.
#[allow(clippy::too_many_arguments)]
fn sync_call(
    closure: &ExprClosure,
    body: &AnalysedBody,
    kept: &[Ident],
    host: Option<&Type>,
    outputs: Option<&[OutputSpec]>,
    holds: Option<&Expr>,
    init: &TokenStream,
    options: &TokenStream,
    target: &SubGraphTarget,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let rebind: TokenStream = by_reference(kept);
    let body_tokens: &TokenStream = &body.tokens;
    // The node's own type, `|…|: T`, is the closure's, so a body of another type is a mismatch at its value.
    let closure_tokens: TokenStream = match (&closure.output, host) {
        (syn::ReturnType::Type(arrow, ty), _) => quote!(move || #arrow #ty { #rebind #body_tokens }),
        (syn::ReturnType::Default, Some(ty)) => quote!(move || -> #ty { #rebind #body_tokens }),
        (syn::ReturnType::Default, None) => quote!(move || { #rebind #body_tokens }),
    };
    if body.by_type {
        return by_type_call(&closure_tokens, body, outputs, holds, init, options, target);
    }
    match outputs {
        Some(outputs) => {
            let tokens: TokenStream = out_tokens(outputs);
            let decls: TokenStream = declarations(outputs, &body.never);
            let sub_graph: TokenStream = output_sub_graph(outputs, false, target);
            quote! {
                #tokens
                let __lithia_host = #lithia::__private::derived_host(
                    &__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, #closure_tokens, #options, #decls,
                );
                #sub_graph
            }
        }
        None => quote! {
            #lithia::__private::derived(&__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, #closure_tokens, #options)
        },
    }
}

/// The creation call of a body that emits its node's own value itself, of either chroma: its emits fix the node's type,
/// where none is written, and what it returns, the node's type or nothing, says how its runs end (spec §3.6).
#[allow(clippy::too_many_arguments)]
fn emitting_call(
    closure: &ExprClosure,
    body: &AnalysedBody,
    kept: &[Ident],
    host: Option<&Type>,
    outputs: Option<&[OutputSpec]>,
    holds: Option<&Expr>,
    init: &TokenStream,
    options: &TokenStream,
    target: &SubGraphTarget,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let stmts: Vec<syn::Stmt> = body_stmts(ungroup_all(&body.written));
    let body_tokens: &TokenStream = &body.tokens;
    // What the body returns is of the type its arrow writes, or the node's, unless it plainly returns nothing.
    let returned: Option<&Type> = match &closure.output {
        syn::ReturnType::Type(_, ty) => Some(ty),
        syn::ReturnType::Default => typed_value_of(host, body.emits.node, &body.written),
    };
    let closure_tokens: TokenStream = if body.is_async {
        let unpacked: TokenStream = unpack(kept);
        let unit: Option<TokenStream> = never_completes(&stmts).then(|| quote!(()));
        let ty: Option<TokenStream> = returned.map(ToTokens::to_token_stream).or(unit);
        let future: TokenStream = typed_future(ty, quote!(async move { #unpacked #body_tokens }));
        quote!(move || {
            let __lithia_caps = ::std::sync::Arc::clone(&__lithia_caps);
            #future
        })
    } else {
        let rebind: TokenStream = by_reference(kept);
        let output: Option<TokenStream> = returned.map(|ty: &Type| quote!(-> #ty));
        quote!(move || #output { #rebind #body_tokens })
    };
    let marks: TokenStream = awaits_tokens(body.emits.awaits);
    let (own, out): (TokenStream, Ident) = (own_token(host, holds), node_token());
    let (outs, sub_graph): (TokenStream, TokenStream) = match outputs {
        Some(outputs) => (out_tokens(outputs), output_sub_graph(outputs, false, target)),
        None => (TokenStream::new(), quote!(__lithia_host)),
    };
    let decls: TokenStream = declarations_by_kind(outputs.unwrap_or_default(), &body.never);
    let span: Span = body.written.span();
    if !body.is_async {
        // A plain closure either way: its emits' values, and the value it returns, say whether its run awaits any.
        let returned_kind: TokenStream = match body.by_type {
            true => returned_kind(holds.is_some()),
            false => quote!(#lithia::__private::ReturnsValue),
        };
        let chroma: TokenStream = chroma_of(0..body.emits.awaits, quote!(__lithia_returned));
        let end: TokenStream = match body.emits.node {
            true => returned_value_end(&stmts, &quote!(__lithia_returned.__lithia_target(&__lithia_body, #out))),
            false => quote!(#lithia::__private::EndsWithItem),
        };
        let create: TokenStream = quote_spanned! {span=>
            #lithia::__private::derived_body(
                __lithia_chroma.__lithia_all_there(), &__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init,
                __lithia_returned.__lithia_ending(__lithia_body, __lithia_end, #out), #options, #decls,
            )
        };
        return quote! {
            #outs
            #own
            let __lithia_host = {
                #marks
                let __lithia_body = #lithia::__private::as_fn_body(#closure_tokens);
                let __lithia_returned = #returned_kind;
                let __lithia_chroma = #chroma;
                let __lithia_end = #end;
                #create
            };
            #sub_graph
        };
    }
    let end: TokenStream = returned_value_end(&stmts, &quote!(__lithia_kind.__lithia_returned(&__lithia_body, #out)));
    let create: TokenStream = quote_spanned! {span=>
        __lithia_kind.__lithia_derived_emitting(
            &__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, #out, (__lithia_body, __lithia_end), #options,
            #decls,
        )
    };
    quote! {
        #outs
        #own
        let __lithia_host = {
            #marks
            let __lithia_body = #lithia::__private::as_fn_body(#closure_tokens);
            let __lithia_kind = #lithia::__private::AwaitsReturnedFuture;
            let __lithia_end = #end;
            #create
        };
        #sub_graph
    }
}

/// The kind of a body nothing written says is async, by its value's type: a future to await, or any other value to
/// keep (spec §3.1).
fn body_kind() -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    quote! {{
        #[allow(unused_imports)]
        use #lithia::__private::{DerivedBodyViaFuture as _, DerivedBodyViaValue as _};
        (&&#lithia::__private::DerivedBodyTarget(&__lithia_body)).__lithia_body_kind()
    }}
}

/// The creation call of a body nothing written says is async: its closure's value is probed through layered
/// references, a future to await in an async body, any other value to keep in a synchronous one; a typed field's
/// type, `holds`, is taken first by a value whose type is still open (spec §3.1, §3.7, §4.5).
#[allow(clippy::too_many_arguments)]
fn by_type_call(
    closure_tokens: &TokenStream,
    body: &AnalysedBody,
    outputs: Option<&[OutputSpec]>,
    holds: Option<&Expr>,
    init: &TokenStream,
    options: &TokenStream,
    target: &SubGraphTarget,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    // Errors of the kind the value gives, as a future that is not `Send`, point at the body.
    let span: Span = body.written.span();
    let kind: TokenStream = match holds {
        Some(holds) => quote! {{
            #[allow(unused_imports)]
            use #lithia::__private::{
                TypedDerivedBodyViaFuture as _, TypedDerivedBodyViaOther as _, TypedDerivedBodyViaValue as _,
            };
            (&&&#lithia::__private::TypedDerivedBodyTarget(&__lithia_body, #holds)).__lithia_body_kind()
        }},
        None => body_kind(),
    };
    let probe: TokenStream = quote! {
        let __lithia_body = #lithia::__private::as_fn_body(#closure_tokens);
        let __lithia_kind = #kind;
    };
    match outputs {
        Some(outputs) => {
            let tokens: TokenStream = out_tokens(outputs);
            let decls: TokenStream = declarations_by_kind(outputs, &body.never);
            let sub_graph: TokenStream = output_sub_graph(outputs, false, target);
            let create: TokenStream = quote_spanned! {span=>
                __lithia_kind.__lithia_derived_host(
                    &__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, __lithia_body, #options, #decls,
                )
            };
            quote! {
                #tokens
                let __lithia_host = {
                    #probe
                    #create
                };
                #sub_graph
            }
        }
        None => {
            let create: TokenStream = quote_spanned! {span=>
                __lithia_kind.__lithia_derived(&__LITHIA_SITE, &__lithia_deps, &__lithia_captured, #init, __lithia_body, #options)
            };
            quote! {{
                #probe
                #create
            }}
        }
    }
}

/// The creation call of an async body, whose captures live in one Arc, cloned once per run.
#[allow(clippy::too_many_arguments)]
fn async_call(
    closure: &ExprClosure,
    body: &AnalysedBody,
    kept: &[Ident],
    host: Option<&Type>,
    outputs: Option<&[OutputSpec]>,
    init: &TokenStream,
    options: &TokenStream,
    target: &SubGraphTarget,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let unpacked: TokenStream = unpack(kept);
    let body_tokens: &TokenStream = &body.tokens;
    if let Some(outputs) = outputs {
        let ty: Option<TokenStream> = match host {
            Some(ty) => Some(ty.to_token_stream()),
            None => never_completes(&body_stmts(&body.written)).then(|| quote!(())),
        };
        let future: TokenStream = typed_future(ty, quote!(async move { #unpacked #body_tokens }));
        let tokens: TokenStream = out_tokens(outputs);
        let marks: TokenStream = awaits_tokens(body.emits.awaits);
        let decls: TokenStream = declarations(outputs, &HashSet::new());
        let sub_graph: TokenStream = output_sub_graph(outputs, false, target);
        return quote! {
            #tokens
            #marks
            let __lithia_host = #lithia::__private::derived_host_async(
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
        };
    }
    let ty: Option<TokenStream> = match (&closure.output, host) {
        (syn::ReturnType::Type(_, ty), _) => Some(ty.to_token_stream()),
        (syn::ReturnType::Default, Some(ty)) => Some(ty.to_token_stream()),
        (syn::ReturnType::Default, None) => never_completes(&body_stmts(&body.written)).then(|| quote!(())),
    };
    let future: TokenStream = typed_future(ty, quote!(async move { #unpacked #body_tokens }));
    quote! {
        #lithia::__private::derived_async(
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
}

/// The type the value a body returns is written to have, the node's own type `host`: none for a body that emits its
/// node's value itself and plainly returns nothing (spec §3.6, §3.7).
fn typed_value_of<'a>(host: Option<&'a Type>, emits_node: bool, written: &Expr) -> Option<&'a Type> {
    host.filter(|_: &&Type| !(emits_node && returns_nothing(&body_stmts(ungroup_all(written)))))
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
