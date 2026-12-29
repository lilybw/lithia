// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The `key` option and the change detectors a keyed creation compares (spec §4.7).

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Expr, Ident};

use lithia_parsing::hosted::OutputSpec;

use super::derived::param_ident;
use super::hosted::out_token;

/// The `key` option: an expression, or a closure whose parameters name variables in scope.
pub(super) enum KeyArg {
    Expr(Expr),
    Closure {
        params: Vec<Ident>,
        body: Expr,
    },
    /// The name an outer node of fields bound its key to, shared by all its nodes.
    Shared(Expr),
}

impl KeyArg {
    pub(super) fn parse(value: &Expr) -> syn::Result<KeyArg> {
        let Expr::Closure(closure) = value else {
            return Ok(KeyArg::Expr(value.clone()));
        };
        if closure.asyncness.is_some() || closure.capture.is_some() {
            return Err(syn::Error::new_spanned(
                closure,
                "a `key` closure names variables in scope and runs at once; write it without `async` or `move`",
            ));
        }
        let mut params: Vec<Ident> = Vec::new();
        for input in &closure.inputs {
            let Some(ident) = param_ident(input) else {
                return Err(syn::Error::new_spanned(
                    input,
                    "`key` parameters name variables in scope by plain identifiers, each once",
                ));
            };
            if params.contains(ident) {
                return Err(syn::Error::new_spanned(
                    input,
                    "`key` parameters name variables in scope by plain identifiers, each once",
                ));
            }
            params.push(ident.clone());
        }
        Ok(KeyArg::Closure { params, body: (*closure.body).clone() })
    }

    /// The key looked up by reference.
    pub(super) fn lookup(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        quote!(&#lithia::__private::KeyLookupArg::new(&__LITHIA_SITE, &__lithia_key))
    }

    /// The key's value, wrapped where it is written so a key that is not `NodeKey` is named
    /// there once: the expression, or the closure's body with each parameter bound by reference.
    pub(super) fn value(&self) -> TokenStream {
        match self {
            KeyArg::Expr(expr) => {
                let lithia: TokenStream = crate::krate::lithia_at(expr.span());
                quote_spanned!(expr.span()=> #lithia::__private::KeyArg::new(#expr))
            }
            KeyArg::Shared(name) => {
                let lithia: TokenStream = crate::krate::lithia();
                quote!(#lithia::__private::KeyArg::new(::std::sync::Arc::clone(&#name)))
            }
            KeyArg::Closure { params, body } => {
                let wrap: TokenStream = {
                    let lithia: TokenStream = crate::krate::lithia_at(body.span());
                    quote_spanned!(body.span()=> #lithia::__private::KeyArg::new)
                };
                quote! {{
                    #(
                        #[allow(unused_variables, clippy::shadow_reuse, clippy::shadow_same, clippy::shadow_unrelated)]
                        let #params = &#params;
                    )*
                    #wrap(#body)
                }}
            }
        }
    }
}

/// Binds the change detector of one capture, taken by reference before anything is cloned or moved.
/// A handle counts by the value it holds where the maker's own code uses it, `evaluated`, and by its node otherwise.
fn detector_binding(probe: &Ident, value: TokenStream, evaluated: bool) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let handles: Ident = format_ident!("{}", if evaluated { "ByHeldValue" } else { "ByNode" });
    quote! {
        let #probe = {
            #[allow(unused_imports)]
            use #lithia::__private::{
                MethodResolutionCapture as _, DetectViaArc as _, DetectViaEq as _, DetectViaHandle as _,
                DetectViaOpaque as _,
            };
            (&&&&#lithia::__private::DetectTarget(
                (#value).__lithia_capture_ref(), #lithia::__private::HandleComparison::#handles,
            )).__lithia_probe()
        };
    }
}

/// Binds a change detector for every capture of a keyed node, `self` included, into `__lithia_probes`; `evaluated` are
/// those its maker's own code uses, where the node has no body (spec §4.7).
pub(super) fn detectors(names: &[Ident], uses_self: bool, evaluated: &HashSet<String>) -> TokenStream {
    detectors_beside(None, names, uses_self, evaluated)
}

/// `detectors`, after one for `first`, which counts by its value.
fn detectors_beside(
    first: Option<TokenStream>,
    names: &[Ident],
    uses_self: bool,
    evaluated: &HashSet<String>,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let mut bindings: Vec<TokenStream> = Vec::new();
    let mut refs: Vec<Ident> = Vec::new();
    if let Some(first) = first {
        let probe: Ident = format_ident!("__lithia_p_first");
        bindings.push(detector_binding(&probe, first, true));
        refs.push(probe);
    }
    for (index, name) in names.iter().enumerate() {
        let probe: Ident = format_ident!("__lithia_p{}", index);
        bindings.push(detector_binding(&probe, quote!(#name), evaluated.contains(&name.to_string())));
        refs.push(probe);
    }
    if uses_self {
        let probe: Ident = format_ident!("__lithia_p_self");
        bindings.push(detector_binding(&probe, quote!(self), evaluated.contains("self")));
        refs.push(probe);
    }
    let count: usize = refs.len();
    quote! {
        #(#bindings)*
        let __lithia_probes: [&dyn #lithia::__private::KeyedChangeDetector; #count] = [#(&#refs),*];
    }
}

/// What the load that the block's expression numbered `written` gives is compared by with the one given before: which
/// expression it is, and `names` as they are where this stands, a handle by the value it holds where it is `evaluated`
/// (spec §4.7).
pub(super) fn inputs_of(written: u32, names: &[Ident], uses_self: bool, evaluated: &HashSet<String>) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let probed: TokenStream = detectors_beside(Some(quote!(#written)), names, uses_self, evaluated);
    quote!({
        #probed
        #lithia::__private::CapturedComparisonInputs::of(&__lithia_probes)
    })
}

/// Binds what a keyed source node made by each run of its maker takes: its key, its options, what `detectors` compare
/// and the node found, before its value is evaluated, which may consume what it captures (spec §4.7).
pub(super) fn looked_up_first(
    key: &KeyArg,
    binding: &TokenStream,
    detectors: &TokenStream,
    shapes: &TokenStream,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let (value, lookup): (TokenStream, TokenStream) = (key.value(), key.lookup());
    quote! {
        let __lithia_key = #value;
        #binding
        #detectors
        let __lithia_reclaim =
            #lithia::__private::reclaim_source(#lookup, &__lithia_shape, #shapes, &__lithia_probes);
        let __lithia_inputs = #lithia::__private::CapturedComparisonInputs::of(&__lithia_probes);
    }
}

/// Wraps a creation in the lookup by key, which `__lithia_shape` joins: an equal reclaimed node is
/// returned with the comparators of `same_options` and `outputs`, otherwise `create` runs (spec §4.7).
pub(super) fn lookup_or_create(
    lookup: TokenStream,
    same: TokenStream,
    same_options: &TokenStream,
    outputs: &[OutputSpec],
    create: TokenStream,
) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let output_equals = outputs.iter().enumerate().filter_map(|(index, output): (usize, &OutputSpec)| {
        let token: Ident = out_token(index);
        output.equals.as_ref().map(|equals: &Expr| quote!(__lithia_node.output_equals(#token, #equals);))
    });
    // The creation is checked first, so the value types are known where the comparators are.
    quote! {
        let __lithia_reclaim = #lookup;
        match __lithia_reclaim {
            __lithia_reclaim @ (#lithia::__private::KeyedLookupOutcome::ReclaimChanged(_) | #lithia::__private::KeyedLookupOutcome::CreateFresh) => {
                let __lithia_inputs: #lithia::__private::CapturedComparisonInputs = #lithia::__private::CapturedComparisonInputs::of(&__lithia_probes);
                #create
            }
            #lithia::__private::KeyedLookupOutcome::ReclaimUnchanged(__lithia_node) => {
                #(#output_equals)*
                __lithia_node.#same(#same_options)
            }
        }
    }
}
