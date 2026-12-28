// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Source nodes: of a value, a function or a future, keyed or not, and of an async block (spec §3.1, §4.7).

use proc_macro2::TokenStream;
use quote::{ToTokens, format_ident, quote};
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, ExprAsync, Ident};

use lithia_parsing::diagnostics;
use lithia_parsing::hosted::OutputSpec;
use lithia_parsing::input::{HIDDEN_OPTIONS, NodeInput, OptionArg};
use lithia_parsing::syntax::{YieldScan, body_stmts, never_completes, refuse_yield, ungroup_all, unparen_one};

use super::creation::Creation;
use super::emitted_pieces::{
    Analysis, analyse_block, by_reference, capture_take, self_clone, session_begin, session_end,
};
use super::emitting::{node_token, own_token, returned_value_end};
use super::hosted::{awaits_tokens, declarations};
use super::keyed::{KeyArg, detectors, lookup_or_create};
use super::options::{OptionChains, ResolvedOptions};
use super::returned::await_returned_futures;
use super::target::{SubGraphTarget, unit_tail};
use super::{EmitTargets, LoweredEmits, lower_emits, typed_future};
use crate::captures::{CaptureClass, RewriteSelf};

/// A source node fed by an async block, keyed or not, a host-node where it has `outputs` (spec §3.6, §3.7, §8).
pub(super) fn expand_async_source(
    block: &ExprAsync,
    site: &TokenStream,
    resolved: &ResolvedOptions,
    chains: &OptionChains,
    outputs: Option<&[OutputSpec]>,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    // The type a typed field gives a body that emits its node's own value itself (spec §3.7).
    let holds: Option<&Expr> = resolved.holds.as_ref();
    let init: TokenStream = resolved.init_or_default();
    let options: &TokenStream = &chains.creation;
    refuse_yield(|scan: &mut YieldScan| scan.visit_block(&block.block))?;
    let moved: bool = block.capture.is_some();
    let mut body: syn::Block = block.block.clone();
    let no_node: Option<&'static str> = target.is_named().then(|| diagnostics::emit_of_a_unit_host(true));
    let targets: EmitTargets<'_> = EmitTargets { outputs, held: holds.is_some(), no_node };
    let emits: LoweredEmits = lower_emits(&mut body, &targets)?;
    // What the block returns is its node's value, awaited where it is a future (spec §3.1).
    if !target.is_named() && !target.unit_host() {
        let mut returned: Expr = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block: body });
        await_returned_futures(&mut returned, None, holds, true);
        body = syn::Block { brace_token: block.block.brace_token, stmts: body_stmts(&returned) };
    }
    let Analysis { names, classes, self_class }: Analysis = analyse_block(&block.block);
    let probed: TokenStream = detectors(&names, self_class.is_some());
    let self_class: Option<CaptureClass> = self_class.filter(|_: &CaptureClass| !moved);
    let uses_self: bool = self_class.is_some();
    let takes: Vec<TokenStream> = names
        .iter()
        .zip(&classes)
        .map(|(ident, class): (&Ident, &CaptureClass)| capture_take(ident, class, moved, false))
        .collect();
    let self_capture: TokenStream = self_class.as_ref().map(self_clone).unwrap_or_default();
    // The block's statements are spliced after the rebinding, so a one-expression block does not trip `unused_braces`.
    if uses_self {
        RewriteSelf.visit_block_mut(&mut body);
    }
    if outputs.is_some() && target.unit_host() {
        unit_tail(&mut body.stmts);
    }
    let stmts: &[syn::Stmt] = &body.stmts;
    let body_tokens: TokenStream = quote!(#(#stmts)*);
    // A block without `move` sees its clones by reference, as every body does; a `move` block runs
    // once and owns what it moved in, so it can consume it.
    let mut shared: Vec<Ident> = if moved { Vec::new() } else { names };
    if uses_self {
        shared.push(format_ident!("__self"));
    }
    let rebind: TokenStream = by_reference(&shared);
    let begin: TokenStream = session_begin();
    let end: TokenStream = session_end();
    // A named type's source host-node holds `()`, which its block's output must be (spec §4.3).
    let ty: Option<TokenStream> = (target.is_named() || never_completes(&block.block.stmts)).then(|| quote!(()));
    let future: TokenStream = typed_future(ty, quote!(async move { #rebind #body_tokens }));
    let decls: TokenStream = declarations(outputs.unwrap_or_default());
    let out: Ident = node_token();
    let runs: TokenStream = if emits.any || outputs.is_some() {
        let end: TokenStream = match emits.node {
            true => {
                let returned: TokenStream = quote!(#lithia::__private::block_returned(&__lithia_block, #out));
                returned_value_end(&block.block.stmts, &returned)
            }
            // What it returns is its node's value (spec §3.6).
            false => quote!(#lithia::__private::EndsWithItem),
        };
        quote!({
            let __lithia_end = #end;
            #lithia::__private::EmittingBlock(__lithia_block, __lithia_end, #out)
        })
    } else {
        quote!(#lithia::__private::AwaitedValue(__lithia_block))
    };
    // A plain block's future alone says the type of its value.
    let own: Option<TokenStream> = (emits.any || outputs.is_some()).then(|| own_token(None, holds));
    let marks: TokenStream = awaits_tokens(emits.awaits);
    let made: TokenStream = match resolved.field() {
        Some(implicit) => {
            quote!(#lithia::__private::field_value(&__LITHIA_SITE, __lithia_captured, #init, #runs, #implicit))
        }
        None => quote!(#lithia::__private::source(
            &__LITHIA_SITE, &__lithia_captured, ::core::option::Option::Some(#init), #runs, #options, #decls,
        )),
    };
    let call: TokenStream = quote! {
        #own
        #marks
        let __lithia_block = #future;
        #made
    };
    let create: TokenStream = quote! {
        #begin
        #(#takes)*
        #self_capture
        #end
        #call
    };
    let creation: Creation<'_> =
        Creation { site, dependencies: TokenStream::new(), detectors: probed, source: true, outputs, create };
    Ok(creation.expand(resolved.key.as_ref(), chains, target))
}

/// A source node of a value, a function or a future, keyed or not: a bare name may be a function to call, any other
/// value a future to await, and a value in parentheses is taken as it is (spec §3.1, §4.7).
pub(super) fn expand_source(
    value: &Expr,
    key: Option<&KeyArg>,
    input: &NodeInput,
    resolved: &ResolvedOptions,
    site: &TokenStream,
    chains: &OptionChains,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let OptionChains { binding, creation: options, reclaim: same_options, .. }: &OptionChains = chains;
    // The value's type decides between a function and a future (spec §3.1).
    let probe: Option<TokenStream> = match ungroup_all(value) {
        Expr::Paren(_) => None,
        Expr::Path(_) => Some(quote!(#lithia::__private::BareNameCandidate)),
        _ => Some(quote!(#lithia::__private::LiteralCandidate)),
    };
    // A node given as the value keeps its own options, so giving it options is refused (spec §3.1); the name and the
    // type a field's node is given by its outer `node!` are none of them.
    let outer = |option: &OptionArg| -> bool { HIDDEN_OPTIONS.iter().any(|hidden: &&str| option.name == hidden) };
    let given: TokenStream = if input.options.iter().all(outer) {
        quote!(#lithia::__private::NoOptions)
    } else {
        quote!(#lithia::__private::GivenOptions)
    };
    let kind: TokenStream = quote! {{
        #[allow(unused_imports)]
        use #lithia::__private::{
            SourceValueRetrieverViaAwait as _, SourceValueRetrieverViaCall as _, SourceValueRetrieverViaCallAwait as _,
            SourceValueRetrieverViaNode as _, SourceValueRetrieverViaLiteral as _,
        };
        (&&&&&#probe(&__lithia_raw)).__lithia_kind()
    }};
    // A typed field's value takes the type its field writes where its own is still open, before `kind` reads it, so
    // `z: String = "z".into()` infers it; a function, a future or a node keeps its own (spec §3.7).
    let holds: TokenStream = match &resolved.holds {
        Some(holds) => quote! {{
            #[allow(unused_imports)]
            use #lithia::__private::{FieldInferenceOther as _, FieldInferenceSame as _};
            (&&#lithia::__private::FieldInferenceTarget(&__lithia_raw, #holds)).__lithia_holds();
        }},
        None => TokenStream::new(),
    };
    match key {
        None if probe.is_none() => {
            let value: TokenStream = unparen_one(value).to_token_stream();
            let plain: TokenStream = match resolved.field() {
                Some(implicit) => quote!(#lithia::__private::field_value(
                    &__LITHIA_SITE, #lithia::__private::Captured::default(), #value, (), #implicit,
                )),
                None => source_of(&value, options),
            };
            quote! {{
                #site
                #plain
            }}
        }
        None => {
            let init_arg: TokenStream = match &resolved.init {
                Some(init) => quote!(#lithia::__private::GivenInit(|| #init)),
                None => quote!(#lithia::__private::NoInit),
            };
            let made: TokenStream = match resolved.field() {
                Some(implicit) => quote!(__lithia_field_value(&__LITHIA_SITE, #implicit)),
                None => quote!(__lithia_source(&__LITHIA_SITE, #given, #options)),
            };
            quote! {{
                #site
                let __lithia_raw = #value;
                #holds
                let __lithia_made = #kind.__lithia_make(__lithia_raw, #init_arg);
                __lithia_made.#made
            }}
        }
        Some(key) => {
            let value: TokenStream = match &probe {
                Some(_) => quote!({
                    let __lithia_raw = #value;
                    #holds
                    #lithia::__private::HasKeyableSource::__lithia_keyed(#kind, __lithia_raw)
                }),
                None => unparen_one(value).to_token_stream(),
            };
            let key_value: TokenStream = key.value();
            let key_ref: TokenStream = key.lookup();
            let body: TokenStream = lookup_or_create(
                quote!(#lithia::__private::reclaim_source(#key_ref, &__lithia_shape, &__lithia_probe)),
                quote!(source),
                same_options,
                &[],
                source_of(&quote!(__lithia_value), options),
            );
            quote! {{
                #site
                let __lithia_key = #key_value;
                #binding
                let __lithia_value = #value;
                let __lithia_probe = {
                    #[allow(unused_imports)]
                    use #lithia::__private::{
                        DetectViaArc as _, DetectViaEq as _, DetectViaHandle as _, DetectViaOpaque as _,
                    };
                    (&&&&#lithia::__private::DetectTarget(&__lithia_value)).__lithia_probe()
                };
                let __lithia_probes: [&dyn #lithia::__private::KeyedChangeDetector; 0] = [];
                #body
            }}
        }
    }
}

/// The creation call of a source node that holds `value` and runs nothing.
pub(super) fn source_of(value: &TokenStream, options: &TokenStream) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    quote! {
        #lithia::__private::source(
            &__LITHIA_SITE,
            &#lithia::__private::Captured::default(),
            ::core::option::Option::Some(#value),
            (),
            #options,
            (),
        )
    }
}
