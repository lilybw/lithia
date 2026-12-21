// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Source nodes: of a value, a function or a future, keyed or not, and of an async block (spec §3.1, §4.7).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote};
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, ExprAsync, Ident};

use lithia_parsing::hosted::OutputSpec;
use lithia_parsing::input::{NodeInput, OptionArg};
use lithia_parsing::syntax::{YieldScan, never_completes, scan_yields, ungroup_all, unparen_one};

use super::emit::{Analysis, analyse_block, by_reference, capture_take, self_clone, session_begin, session_end};
use super::hosted::{declarations, out_tokens, output_sub_graph};
use super::keyed::{KeyArg, lookup_or_create, probes};
use super::lower_emits;
use super::options::{Chains, Resolved};
use super::target::{Target, unit_tail};
use super::yields::{LowerYield, typed_future};
use crate::captures::{CaptureClass, RewriteSelf};

pub(super) fn expand_async_source(
    block: &ExprAsync,
    site: &TokenStream,
    init: &TokenStream,
    chains: &Chains,
    key: Option<&KeyArg>,
    outputs: Option<&[OutputSpec]>,
    target: &Target,
) -> syn::Result<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    let options: &TokenStream = &chains.create;
    let yielded: Option<Span> = scan_yields(|scan: &mut YieldScan| scan.visit_block(&block.block))?;
    let generator: bool = yielded.is_some();
    let moved: bool = block.capture.is_some();
    let mut body: syn::Block = block.block.clone();
    if generator {
        LowerYield.visit_block_mut(&mut body);
    }
    lower_emits(&mut body, outputs, yielded, key)?;
    let Analysis { names, classes, self_class }: Analysis = analyse_block(&block.block);
    let probed: TokenStream = probes(&names, self_class.is_some());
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
    let call: TokenStream = if let Some(outputs) = outputs {
        // A named type's source host-node holds `()`, which its block's output must be (spec §4.3).
        let ty: Option<TokenStream> = (target.is_named() || never_completes(&block.block.stmts)).then(|| quote!(()));
        let future: TokenStream = typed_future(ty, quote!(async move { #rebind #body_tokens }));
        let tokens: TokenStream = out_tokens(outputs);
        let decls: TokenStream = declarations(outputs, &HashSet::new(), true);
        let sub_graph: TokenStream = output_sub_graph(outputs, true, target);
        quote! {
            #tokens
            let __lithia_host = #lithia::__private::source_host_async(
                &__LITHIA_SITE,
                &__lithia_captured,
                #init,
                #future,
                #options,
                #decls,
            );
            #sub_graph
        }
    } else if generator {
        quote! {
            #lithia::__private::source_gen(
                &__LITHIA_SITE,
                &__lithia_captured,
                #init,
                move |__lithia_y: #lithia::__private::Yielder<_>| async move { #rebind #body_tokens },
                #options,
            )
        }
    } else {
        let ty: Option<TokenStream> = never_completes(&block.block.stmts).then(|| quote!(()));
        let future: TokenStream = typed_future(ty, quote!(async move { #rebind #body_tokens }));
        quote! {
            #lithia::__private::source_async(
                &__LITHIA_SITE,
                &__lithia_captured,
                #init,
                #future,
                #options,
            )
        }
    };
    let create: TokenStream = quote! {
        #begin
        #(#takes)*
        #self_capture
        #end
        #call
    };
    let Some(key) = key else {
        return Ok(quote! {{
            #site
            #create
        }});
    };
    let key_value: TokenStream = key.value();
    let key_ref: TokenStream = key.lookup();
    let body: TokenStream = lookup_or_create(
        quote!(#lithia::__private::reclaim_source_async(#key_ref, &__lithia_shape, &__lithia_probes)),
        quote!(source),
        &chains.same,
        create,
    );
    let bind: &TokenStream = &chains.bind;
    Ok(quote! {{
        #site
        let __lithia_key = #key_value;
        #bind
        #probed
        #body
    }})
}

/// A source node of a value, a function or a future, keyed or not: a bare name may be a function to call, any other
/// value a future to await, and a value in parentheses is taken as it is (spec §3.1, §4.7).
pub(super) fn expand_source(
    value: &Expr,
    key: Option<&KeyArg>,
    input: &NodeInput,
    resolved: &Resolved,
    site: &TokenStream,
    chains: &Chains,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let Chains { bind, create: options, same: same_options, .. }: &Chains = chains;
    // The value's type decides between a function and a future (spec §3.1).
    let probe: Option<TokenStream> = match ungroup_all(value) {
        Expr::Paren(_) => None,
        Expr::Path(_) => Some(quote!(#lithia::__private::Named)),
        _ => Some(quote!(#lithia::__private::LiteralCandidate)),
    };
    // A node given as the value keeps its own options, so giving it options is refused (spec §3.1); the name and the
    // type a field's node is given by its outer `node!` are none of them.
    let outer = |option: &OptionArg| -> bool { option.name == "__lithia_name" || option.name == "__lithia_holds" };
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
            let value: &Expr = unparen_one(value);
            quote! {{
                #site
                #lithia::__private::source(&__LITHIA_SITE, #value, #options)
            }}
        }
        None => {
            let init_arg: TokenStream = match &resolved.init {
                Some(init) => quote!(#lithia::__private::GivenInit(|| #init)),
                None => quote!(#lithia::__private::NoInit),
            };
            quote! {{
                #site
                let __lithia_raw = #value;
                #holds
                let __lithia_made = #kind.__lithia_make(__lithia_raw, #init_arg);
                __lithia_made.__lithia_source(&__LITHIA_SITE, #given, #options)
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
                quote!(#lithia::__private::source(&__LITHIA_SITE, __lithia_value, #options)),
            );
            quote! {{
                #site
                let __lithia_key = #key_value;
                #bind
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
