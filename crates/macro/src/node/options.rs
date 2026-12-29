// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Validating options into the chains a creation passes on (spec §3.2).

use std::collections::HashSet;

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Expr, Ident};

use lithia_parsing::input::{Form, HIDDEN_OPTIONS, NodeInput, OPTIONS, OptionArg};
use lithia_parsing::site::Naming;
use lithia_parsing::syntax::{combine, ungroup_all};

use super::hosted::EmitScan;
use super::keyed::KeyArg;

/// Whether `name` is an option no doc shows: `__layer`, for crates built on lithia, or one an outer `node!` alone gives a
/// field's node (spec §3.2, §4.3).
fn is_hidden(name: &str) -> bool {
    name == "__layer" || HIDDEN_OPTIONS.contains(&name)
}

/// Validated options, as token streams ready for the expansion.
pub(super) struct ResolvedOptions {
    pub(super) init: Option<Expr>,
    /// The `Policies` of the node: its `batches`, `resilience` and `disposed` options.
    pub(super) shape: TokenStream,
    /// `.equals(…)`, or nothing.
    pub(super) equals: TokenStream,
    /// What picks the comparator by type when neither `equals` nor `no_equals` is given (spec §6.4).
    pub(super) implicit: TokenStream,
    pub(super) key: Option<KeyArg>,
    /// A layer's settings, applied to the options (spec §7.6; not for `node!`'s users).
    pub(super) layer: Option<Expr>,
    /// The named type a nested sub-graph builds, as its path from the call's module (spec §4.3).
    pub(super) named: Option<syn::Path>,
    /// The name and node path of a nested sub-graph of an unnamed one, its outer's with its field's (spec §4.3).
    pub(super) naming: Option<Naming>,
    /// The type a typed field writes, as `PhantomData::<T>`, which its value takes where its type is open (spec §3.7).
    pub(super) holds: Option<Expr>,
    /// Whether the node is an output of its outer node, whose field it is written as (spec §3.7).
    pub(super) output: bool,
}

/// What picks the comparator by type, for a node or an output given neither `equals` nor `no_equals` (spec §6.4).
pub(super) fn implicit_comparator() -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    quote!(|__lithia_p: #lithia::__private::DefaultComparator<_>| {
        #[allow(unused_imports)]
        use #lithia::__private::{ImplicitViaEq as _, ImplicitViaNone as _};
        (&&__lithia_p).__lithia_implicit()
    })
}

/// The `Policies` `shape` with the option `name` set to `value`, inside which the option's constants, and only its own,
/// resolve.
pub(super) fn with_policy(shape: &TokenStream, name: &Ident, value: &Expr) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    quote!(#shape.#name({
        #[allow(unused_imports)]
        use #lithia::#name::*;
        #value
    }))
}

pub(super) fn resolve_options(input: &NodeInput, form: &Form<'_>) -> syn::Result<ResolvedOptions> {
    let lithia: TokenStream = crate::krate::lithia();
    let mut seen: HashSet<String> = HashSet::new();
    let mut init: Option<Expr> = None;
    let mut shape: TokenStream = quote!(#lithia::__private::Policies::new());
    let mut equals: TokenStream = TokenStream::new();
    let mut key: Option<KeyArg> = None;
    let mut shared_key: Option<KeyArg> = None;
    let mut layer: Option<Expr> = None;
    let mut named: Option<syn::Path> = None;
    let mut naming: Option<Naming> = None;
    let mut holds: Option<Expr> = None;
    let mut output: bool = false;
    // A value written as a field takes what the output it is short for takes (spec §3.7).
    let field_value: bool = matches!(form, Form::Source(_) | Form::AsyncSource(_))
        && input.options.iter().any(|option: &OptionArg| option.name == "__lithia_field");
    let mut implicit: TokenStream = implicit_comparator();
    let mut errors: Option<syn::Error> = None;
    for option in &input.options {
        let name: String = option.name.to_string();
        if !OPTIONS.contains(&name.as_str()) && !is_hidden(&name) {
            combine(
                &mut errors,
                syn::Error::new_spanned(
                    &option.name,
                    format!("unknown option `{name}`; expected one of {}", OPTIONS.join(", ")),
                ),
            );
            continue;
        }
        if !seen.insert(name.clone()) {
            combine(&mut errors, syn::Error::new_spanned(&option.name, format!("option `{name}` is given twice")));
            continue;
        }
        let value: &Expr = match (&option.value, name.as_str()) {
            (None, "no_equals") => {
                if seen.contains("equals") {
                    combine(
                        &mut errors,
                        syn::Error::new_spanned(&option.name, "`no_equals` and `equals` exclude each other"),
                    );
                }
                implicit = quote!(#lithia::__private::no_implicit);
                continue;
            }
            (Some(_), "no_equals") => {
                combine(&mut errors, syn::Error::new_spanned(&option.name, "`no_equals` takes no value"));
                continue;
            }
            (None, _) => {
                combine(
                    &mut errors,
                    syn::Error::new_spanned(&option.name, format!("`{name}` needs a value: `{name}: …`")),
                );
                continue;
            }
            (Some(value), _) => value,
        };
        match name.as_str() {
            "init" => {
                // A value in parentheses is taken as it is, and a literal, tuple, array, struct or range
                // is neither a function nor a future, so each is ready (spec §3.1).
                if let Form::Source(value) = form
                    && matches!(
                        ungroup_all(value),
                        Expr::Paren(_)
                            | Expr::Tuple(_)
                            | Expr::Lit(_)
                            | Expr::Array(_)
                            | Expr::Struct(_)
                            | Expr::Range(_)
                            | Expr::Repeat(_)
                    )
                {
                    combine(&mut errors, value_there_at_creation(&option.name));
                    continue;
                }
                // Whether a source node's block that emits takes `init`, its values' types say (spec §3.7 rule 5).
                let emits: bool =
                    matches!(form, Form::SourceHost(_, block) if EmitScan::of_block(block).first.is_some());
                if matches!(form, Form::SourceHost(..) | Form::Fields(_)) && !emits {
                    combine(&mut errors, value_there_at_creation(&option.name));
                    continue;
                }
                init = Some(value.clone());
            }
            "equals" => {
                if seen.contains("no_equals") {
                    combine(
                        &mut errors,
                        syn::Error::new_spanned(&option.name, "`no_equals` and `equals` exclude each other"),
                    );
                }
                equals = quote!(.equals(#value));
                implicit = quote!(#lithia::__private::no_implicit);
            }
            "batches" | "resilience" | "disposed" => {
                let taken: bool = match name.as_str() {
                    "disposed" => true,
                    "resilience" => field_value || matches!(form, Form::Derived(_)),
                    _ => matches!(form, Form::Derived(_)),
                };
                if !taken {
                    combine(
                        &mut errors,
                        syn::Error::new_spanned(
                            &option.name,
                            format!("`{name}` applies to derived nodes only; a source node has no parents"),
                        ),
                    );
                    continue;
                }
                shape = with_policy(&shape, &option.name, value);
            }
            "__layer" => layer = Some(value.clone()),
            "__lithia_type" => match value {
                Expr::Path(path) if path.qself.is_none() => named = Some(path.path.clone()),
                _ => combine(&mut errors, syn::Error::new_spanned(value, "`__lithia_type` takes a type's path")),
            },
            "__lithia_field" => {}
            "__lithia_output" => output = true,
            "__lithia_holds" => holds = Some(value.clone()),
            "__lithia_name" => match name_and_path(value) {
                Some(given) => naming = Some(given),
                None => {
                    combine(&mut errors, syn::Error::new_spanned(value, "`__lithia_name` takes a name and a node path"))
                }
            },
            "__lithia_key" => shared_key = Some(KeyArg::Shared(value.clone())),
            "key" => match KeyArg::parse(value) {
                Ok(parsed) => key = Some(parsed),
                Err(error) => combine(&mut errors, error),
            },
            _ => unreachable!(),
        }
    }
    // A field's own key says for that field alone; without one it follows its store's (spec §4.7).
    let key: Option<KeyArg> = key.or(shared_key);
    match errors {
        Some(errors) => Err(errors),
        None => Ok(ResolvedOptions { init, shape, equals, implicit, key, layer, named, naming, holds, output }),
    }
}

/// The error at an `init`, named `name`, of a node that could never show it.
fn value_there_at_creation(name: &Ident) -> syn::Error {
    let message: &str =
        "`init` applies to nodes and outputs that may be pending; this one has its value when it is created";
    syn::Error::new_spanned(name, message)
}

/// The naming `__lithia_name: ("Name", "make@pos.size")` gives.
fn name_and_path(value: &Expr) -> Option<Naming> {
    let Expr::Tuple(pair) = value else { return None };
    let text = |expr: &Expr| -> Option<String> {
        match expr {
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) => Some(text.value()),
            _ => None,
        }
    };
    match pair.elems.iter().collect::<Vec<&Expr>>().as_slice() {
        [name, path] => Some(Naming { name: text(name)?, path: text(path)?, named: None }),
        _ => None,
    }
}

impl ResolvedOptions {
    /// Without `init`, `K::default()`, or a compile error naming `init` where `K` has none (spec §4.4).
    pub(super) fn init_or_default(&self) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        match &self.init {
            Some(init) => quote!(#init),
            None => quote!(<_ as #lithia::__private::InitDefault>::__lithia_init()),
        }
    }
}

/// The options chains of a creation: `creation` for a new node, `reclaim` for a reclaimed one; a keyed
/// creation evaluates its policies once, in `binding`, before the lookup.
pub(super) struct OptionChains {
    pub(super) binding: TokenStream,
    pub(super) creation: TokenStream,
    pub(super) reclaim: TokenStream,
    /// The masks a keyed node's layer gives, which its lookup compares: `None` without a layer.
    pub(super) reads: TokenStream,
}

impl OptionChains {
    pub(super) fn of(resolved: &ResolvedOptions) -> OptionChains {
        let lithia: TokenStream = crate::krate::lithia();
        let ResolvedOptions { shape, equals, implicit, key, layer, .. }: &ResolvedOptions = resolved;
        let wrap = |options: TokenStream| -> TokenStream {
            match layer {
                Some(layer) => quote!(#lithia::__private::layer(#options, #layer)),
                None => options,
            }
        };
        // Each chain ends a constructor's arguments: the options, then the comparator picked by type.
        match key {
            None => OptionChains {
                binding: TokenStream::new(),
                creation: {
                    let options: TokenStream = wrap(quote!(#lithia::__private::Options::new(#shape) #equals));
                    quote!(#options, #implicit)
                },
                reclaim: TokenStream::new(),
                reads: quote!(::core::option::Option::None),
            },
            // A keyed node's layer is bound once, and called for the masks its lookup compares before its options
            // are built (spec §7.6, Access; §10.1, Keyed nodes).
            Some(_) if layer.is_some() => {
                let options: TokenStream = quote! {
                    #lithia::__private::layer(#lithia::__private::Options::new(__lithia_shape) #equals, __lithia_layer)
                };
                OptionChains {
                    binding: quote! {
                        let __lithia_shape: #lithia::__private::Policies = #shape;
                        let __lithia_layer = #layer;
                        let __lithia_reads = #lithia::__private::layer_reads(__lithia_shape, &__lithia_layer);
                    },
                    creation: quote!(#options.keyed(__lithia_reclaim, __lithia_key, __lithia_inputs), #implicit),
                    reclaim: quote!(#options, #implicit),
                    reads: quote!(::core::option::Option::as_deref(&__lithia_reads)),
                }
            }
            Some(_) => {
                let options: TokenStream = wrap(quote!(#lithia::__private::Options::new(__lithia_shape) #equals));
                OptionChains {
                    binding: quote!(let __lithia_shape: #lithia::__private::Policies = #shape;),
                    creation: quote!(#options.keyed(__lithia_reclaim, __lithia_key, __lithia_inputs), #implicit),
                    reclaim: quote!(#options, #implicit),
                    reads: quote!(::core::option::Option::None),
                }
            }
        }
    }
}
