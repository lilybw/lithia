// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Named outputs lowered to one event node and ordinary derived output nodes.

use super::*;
use std::collections::HashMap;
use syn::Block;

pub(super) fn expand(bundle: BundleForm, options: &[OptionArg]) -> syn::Result<TokenStream> {
    match bundle {
        BundleForm::Source { outputs, body } => expand_source(outputs, body, options),
        BundleForm::Derived { asyncness, moved, params, outputs, body } => {
            expand_derived(asyncness, moved, params, outputs, body, options)
        }
    }
}

fn expand_source(outputs: Vec<OutputDecl>, mut body: Option<Block>, options: &[OptionArg]) -> syn::Result<TokenStream> {
    let mut errors: Option<syn::Error> = None;
    if outputs.is_empty() {
        return Err(syn::Error::new(Span::call_site(), "a named-output node needs at least one output"));
    }
    validate_unique_outputs(&outputs, &mut errors);
    for option in options {
        if option.name == "init" || option.name == "key" {
            combine(
                &mut errors,
                syn::Error::new_spanned(
                    &option.name,
                    format!("`{}` is ambiguous for a bundle source; set it on each output", option.name),
                ),
            );
        }
    }

    let mut output_initials: Vec<Option<&Expr>> = Vec::new();
    let mut output_options: Vec<Vec<&OptionArg>> = Vec::new();
    for output in &outputs {
        let init_options: Vec<&OptionArg> =
            output.options.iter().filter(|option: &&OptionArg| option.name == "init").collect();
        let init_option: Option<&&OptionArg> = init_options.first();
        if init_options.len() > 1 {
            combine(
                &mut errors,
                syn::Error::new_spanned(&output.name, "an output's `init` option may appear only once"),
            );
        }
        if output.initial.is_some() && init_option.is_some() {
            combine(
                &mut errors,
                syn::Error::new_spanned(
                    &output.name,
                    "give an output's initial value once, not both before and inside `{ ... }`",
                ),
            );
        }
        if init_option.is_some_and(|option: &&OptionArg| option.value.is_none()) {
            combine(&mut errors, syn::Error::new_spanned(&output.name, "an output's `init` option needs a value"));
        }
        let initial: Option<&Expr> =
            output.initial.as_ref().or_else(|| init_option.and_then(|option: &&OptionArg| option.value.as_ref()));
        match initial {
            Some(initial) => output_initials.push(Some(initial)),
            None => {
                combine(&mut errors, syn::Error::new_spanned(&output.name, "a source output needs an initial value"));
                output_initials.push(None);
            }
        }
        output_options
            .push(output.options.iter().filter(|option: &&OptionArg| option.name != "init").collect::<Vec<_>>());
    }
    if let Some(errors) = errors {
        return Err(errors);
    }

    if let Some(body) = &mut body {
        let names: Vec<Ident> = outputs.iter().map(|output: &OutputDecl| output.name.clone()).collect();
        let mut rewriter: EmitRewriter<'_> = EmitRewriter::source(&names);
        rewriter.visit_block_mut(body);
        if let Some(errors) = rewriter.errors {
            return Err(errors);
        }
    }

    let names: Vec<Ident> = outputs.iter().map(|output: &OutputDecl| output.name.clone()).collect();
    let nodes: Vec<TokenStream> = outputs
        .iter()
        .zip(output_initials)
        .zip(output_options)
        .map(|((output, initial), local_options): ((&OutputDecl, Option<&Expr>), Vec<&OptionArg>)| {
            let name: &Ident = &output.name;
            let initial: &Expr = initial.expect("source output initial values were validated");
            let options: Vec<TokenStream> =
                option_tokens(options).into_iter().chain(local_options.into_iter().map(option_token)).collect();
            quote!(let #name: ::lithia::SourceNode<_> = ::lithia::node!(#initial #(, #options)*);)
        })
        .collect();
    let body: TokenStream = body.map(|body: Block| quote!(#body)).unwrap_or_default();
    let fields: Vec<TokenStream> = names.iter().map(|name: &Ident| quote!(#name: #name)).collect();
    let bundle_type: Ident = format_ident!("__Bundle", span = Span::mixed_site());
    let type_params: Vec<Ident> =
        (0..outputs.len()).map(|index: usize| format_ident!("__BundleT{index}", span = Span::mixed_site())).collect();
    let declarations: Vec<TokenStream> = outputs
        .iter()
        .zip(&type_params)
        .map(|(output, ty): (&OutputDecl, &Ident)| {
            let field: &Ident = &output.name;
            quote!(#field: ::lithia::SourceNode<#ty>)
        })
        .collect();
    let output: TokenStream = quote! {{
        struct #bundle_type<#(#type_params: ::lithia::NodeValue),*> {
            #(#declarations),*
        }
        #(#nodes)*
        #body
        #bundle_type { #(#fields),* }
    }};
    Ok(super::hygienic(output))
}

fn expand_derived(
    asyncness: bool,
    moved: bool,
    params: Vec<Pat>,
    outputs: Vec<OutputDecl>,
    mut body: Block,
    options: &[OptionArg],
) -> syn::Result<TokenStream> {
    let mut errors: Option<syn::Error> = None;
    if outputs.is_empty() {
        combine(&mut errors, syn::Error::new_spanned(&body, "a derived output node needs at least one output"));
    }
    if params.is_empty() {
        combine(&mut errors, syn::Error::new_spanned(&body, "a derived output node needs at least one parameter"));
    }
    validate_unique_outputs(&outputs, &mut errors);
    for option in options {
        if option.name == "init" || option.name == "equals" {
            combine(
                &mut errors,
                syn::Error::new_spanned(
                    &option.name,
                    format!("`{}` applies to outputs; set it in each output's braces", option.name),
                ),
            );
        }
    }
    if let Some(errors) = errors {
        return Err(errors);
    }

    let output_names: Vec<Ident> = outputs.iter().map(|output: &OutputDecl| output.name.clone()).collect();
    let event_type: Ident = format_ident!("__BundleEvent", span = Span::mixed_site());
    let mut rewriter: EmitRewriter<'_> = EmitRewriter::derived(&output_names, event_type.clone());
    rewriter.visit_block_mut(&mut body);
    if let Some(errors) = rewriter.errors {
        return Err(errors);
    }

    let type_params: Vec<Ident> =
        (0..outputs.len()).map(|index: usize| format_ident!("__BundleT{index}", span = Span::mixed_site())).collect();
    let type_declarations: Vec<TokenStream> =
        type_params.iter().map(|ty: &Ident| quote!(#ty: ::lithia::NodeValue)).collect();
    let event_fields: Vec<TokenStream> = type_params
        .iter()
        .enumerate()
        .map(|(index, ty): (usize, &Ident)| {
            let field: Ident = format_ident!("__value_{index}", span = Span::mixed_site());
            quote!(#field: ::std::sync::Mutex<::core::option::Option<#ty>>)
        })
        .collect();
    let event_arguments: Vec<Ident> =
        (0..outputs.len()).map(|index: usize| format_ident!("__argument_{index}", span = Span::mixed_site())).collect();
    let event_constructor_fields: Vec<TokenStream> = event_arguments
        .iter()
        .enumerate()
        .map(|(index, argument): (usize, &Ident)| {
            let field: Ident = format_ident!("__value_{index}", span = Span::mixed_site());
            quote!(#field: ::std::sync::Mutex::new(#argument))
        })
        .collect();
    let event_empty_args: Vec<TokenStream> =
        outputs.iter().map(|_: &OutputDecl| quote!(::core::option::Option::None)).collect();
    let event_takes: Vec<TokenStream> = type_params
        .iter()
        .enumerate()
        .map(|(index, ty): (usize, &Ident)| {
            let field: Ident = format_ident!("__value_{index}", span = Span::mixed_site());
            let method: Ident = take_method(index);
            quote! {
                fn #method(&self) -> ::core::option::Option<#ty> {
                    self.#field.lock().expect("lithia output event lock poisoned").take()
                }
            }
        })
        .collect();
    let event_impl: TokenStream = quote! {
        struct #event_type<#(#type_declarations),*> {
            #(#event_fields),*
        }
        impl<#(#type_declarations),*> #event_type<#(#type_params),*> {
            fn __new(#(#event_arguments: ::core::option::Option<#type_params>),*) -> Self {
                Self { #(#event_constructor_fields),* }
            }
            fn __empty() -> Self {
                Self::__new(#(#event_empty_args),*)
            }
            #(#event_takes)*
        }
    };

    let closure_params: Vec<TokenStream> = params.iter().map(ToTokens::to_token_stream).collect();
    let async_token: TokenStream = if asyncness { quote!(async) } else { TokenStream::new() };
    let move_token: TokenStream = if moved { quote!(move) } else { TokenStream::new() };
    let host_options: Vec<TokenStream> = option_tokens(options);
    let host: Ident = format_ident!("__bundle_host", span = Span::mixed_site());
    let host_type_args: Vec<TokenStream> = type_params.iter().map(|_: &Ident| quote!(_)).collect();
    let host_node: TokenStream = quote! {
        let #host: ::lithia::DerivedNode<#event_type<#(#host_type_args),*>> =
            ::lithia::node!(#async_token #move_token |#(#closure_params),*| #body,
                init = #event_type::__empty() #(, #host_options)*);
    };

    let mut children: Vec<TokenStream> = Vec::new();
    for (index, output) in outputs.iter().enumerate() {
        let name: &Ident = &output.name;
        let parameter: Ident = format_ident!("__bundle_input_{index}", span = Span::mixed_site());
        let take: Ident = take_method(index);
        let init_options: Vec<&OptionArg> =
            output.options.iter().filter(|option: &&OptionArg| option.name == "init").collect();
        if init_options.len() > 1 {
            combine(&mut errors, syn::Error::new_spanned(name, "an output's `init` option may appear only once"));
        }
        if init_options.first().is_some_and(|option: &&OptionArg| option.value.is_none()) {
            combine(&mut errors, syn::Error::new_spanned(name, "an output's `init` option needs a value"));
        }
        let init_value: Option<&Expr> = output
            .initial
            .as_ref()
            .or_else(|| init_options.first().and_then(|option: &&OptionArg| option.value.as_ref()));
        let initial_option: TokenStream = init_value.map(|value: &Expr| quote!(, init = #value)).unwrap_or_default();
        let child_options: Vec<TokenStream> =
            output.options.iter().filter(|option: &&OptionArg| option.name != "init").map(option_token).collect();
        if output.initial.is_some() && output.options.iter().any(|option: &OptionArg| option.name == "init") {
            return Err(syn::Error::new_spanned(
                name,
                "give an output's initial value once, not both before and inside `{ ... }`",
            ));
        }
        children.push(quote! {
            let #parameter: ::lithia::DerivedNode<#event_type<#(#host_type_args),*>> = #host.clone();
            let #name: ::lithia::DerivedNode<_> = ::lithia::node!(|#parameter| {
                if let ::core::option::Option::Some(__bundle_value) = #parameter.get().#take() {
                    yield __bundle_value;
                }
            } #initial_option #(, #child_options)*);
        });
    }
    if let Some(errors) = errors {
        return Err(errors);
    }
    let bundle_type: Ident = format_ident!("__Bundle", span = Span::mixed_site());
    let bundle_params: Vec<Ident> =
        (0..outputs.len()).map(|index: usize| format_ident!("__BundleT{index}", span = Span::mixed_site())).collect();
    let declarations: Vec<TokenStream> = outputs
        .iter()
        .zip(&bundle_params)
        .map(|(output, ty): (&OutputDecl, &Ident)| {
            let field: &Ident = &output.name;
            quote!(#field: ::lithia::DerivedNode<#ty>)
        })
        .collect();
    let fields: Vec<TokenStream> = output_names.iter().map(|name: &Ident| quote!(#name: #name)).collect();
    let expansion: TokenStream = quote! {{
        #event_impl
        #host_node
        #(#children)*
        struct #bundle_type<#(#bundle_params: ::lithia::NodeValue),*> {
            #(#declarations),*
        }
        #bundle_type { #(#fields),* }
    }};
    Ok(super::hygienic(expansion))
}

fn validate_unique_outputs(outputs: &[OutputDecl], errors: &mut Option<syn::Error>) {
    let mut seen: HashMap<String, Span> = HashMap::new();
    for output in outputs {
        let name: String = output.name.to_string();
        if seen.insert(name.clone(), output.name.span()).is_some() {
            combine(errors, syn::Error::new_spanned(&output.name, format!("output `{name}` is given twice")));
        }
    }
}

fn option_tokens(options: &[OptionArg]) -> Vec<TokenStream> {
    options.iter().map(option_token).collect()
}

fn option_token(option: &OptionArg) -> TokenStream {
    let name: &Ident = &option.name;
    match &option.value {
        Some(value) => quote!(#name = #value),
        None => quote!(#name),
    }
}

fn take_method(index: usize) -> Ident {
    format_ident!("__take_output_{index}", span = Span::mixed_site())
}

struct EmitRewriter<'a> {
    outputs: &'a [Ident],
    event_type: Option<Ident>,
    errors: Option<syn::Error>,
}

impl<'a> EmitRewriter<'a> {
    fn source(outputs: &'a [Ident]) -> Self {
        Self { outputs, event_type: None, errors: None }
    }

    fn derived(outputs: &'a [Ident], event_type: Ident) -> Self {
        Self { outputs, event_type: Some(event_type), errors: None }
    }

    fn output_index(&self, name: &Ident) -> Option<usize> {
        self.outputs.iter().position(|output: &Ident| output == name)
    }

    fn rewrite_emit(&mut self, expr: &mut Expr) {
        let Expr::Struct(emission) = expr else { return };
        if !emission.path.is_ident("emit") {
            return;
        }
        if emission.fields.is_empty() {
            combine(&mut self.errors, syn::Error::new_spanned(&*emission, "`emit` needs at least one output"));
        }
        let mut emitted: HashMap<usize, Expr> = HashMap::new();
        let mut ordered: Vec<(usize, Expr)> = Vec::new();
        for field in &mut emission.fields {
            self.visit_expr_mut(&mut field.expr);
            let syn::Member::Named(name) = &field.member else {
                combine(&mut self.errors, syn::Error::new_spanned(field, "an emit field must name an output"));
                continue;
            };
            let Some(index) = self.output_index(name) else {
                combine(
                    &mut self.errors,
                    syn::Error::new_spanned(name, "emit names an output not declared in this node"),
                );
                continue;
            };
            if emitted.insert(index, field.expr.clone()).is_some() {
                combine(
                    &mut self.errors,
                    syn::Error::new_spanned(name, "an output may be emitted only once per `emit`"),
                );
            } else {
                ordered.push((index, field.expr.clone()));
            }
        }
        if emission.rest.is_some() {
            combine(&mut self.errors, syn::Error::new_spanned(&*emission, "`emit` does not accept a struct update"));
        }
        let replacement: syn::Result<Expr> = match &self.event_type {
            None => {
                let mut statements: Vec<TokenStream> = Vec::new();
                for (index, value) in ordered {
                    let output: &Ident = &self.outputs[index];
                    statements.push(quote!(#output.set(#value);));
                }
                syn::parse2(quote!({ #(#statements)* }))
            }
            Some(event_type) => {
                let args: Vec<TokenStream> = (0..self.outputs.len())
                    .map(|index: usize| match emitted.get(&index) {
                        Some(value) => quote!(::core::option::Option::Some(#value)),
                        None => quote!(::core::option::Option::None),
                    })
                    .collect();
                syn::parse2(quote!(yield #event_type::__new(#(#args),*)))
            }
        };
        match replacement {
            Ok(replacement) => *expr = replacement,
            Err(error) => combine(&mut self.errors, error),
        }
    }
}

impl VisitMut for EmitRewriter<'_> {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        self.rewrite_emit(expr);
        if !matches!(expr, Expr::Struct(emission) if emission.path.is_ident("emit")) {
            syn::visit_mut::visit_expr_mut(self, expr);
        }
    }
}
