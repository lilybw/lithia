// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes: lowering `emit`, declaring outputs, their sub-graphs and nodes of fields (spec §3.7).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, Ident, Type, Visibility};

use lithia_parsing::diagnostics;
use lithia_parsing::hosted::{FieldSpec, OutputSpec};
use lithia_parsing::layout::{Role, handle_type, role_of, with_option, with_type};
use lithia_parsing::macros::{is_node_macro, node_call_at};
use lithia_parsing::names::{module_name, nested_name, nested_shown, pascal};
use lithia_parsing::site::{Inferred, Naming, field_call};
use lithia_parsing::syntax::{ExitScan, YieldScan, combine, refuse_yield, regrouped, ungroup_all, unparen_one};

use super::emitting::{node_token, own_token, returned_value_end, start};
use super::full_path;
use super::options::{OptionChains, implicit_comparator};
use super::target::{SubGraphTarget, unit_tail};

/// The internal name of output `index`'s token.
pub(super) fn out_token(index: usize) -> Ident {
    format_ident!("__lithia_out_{}", index)
}

/// The internal name of a token lent for good, which a source node's block names (`lent_tokens`).
fn lent(token: &Ident) -> Ident {
    format_ident!("{}_lent", token)
}

/// Lends the tokens of a node's own value and of its `outputs` to its block, which captures what it names by reference:
/// the block owns them, so only the user's names can keep one that waits from outliving the call.
fn lent_tokens(outputs: &[OutputSpec]) -> TokenStream {
    let node: Ident = node_token();
    let node_lent: Ident = lent(&node);
    let outs: Vec<TokenStream> = (0..outputs.len())
        .map(|index: usize| {
            let (token, at): (Ident, u32) = (out_token(index), index as u32);
            let lent: Ident = lent(&token);
            quote!(let #lent = #token.lent::<#at>();)
        })
        .collect();
    quote! {
        let #node_lent = #node.lent_node();
        #(#outs)*
    }
}

/// The internal name of the run of a body that emits, which its emits name (spec §3.6).
fn run_token() -> Ident {
    format_ident!("__lithia_run")
}

/// Binds the run of a body that emits as the body starts: a body nested in it binds its own, and what carries an emit
/// out of it carries this one (spec §3.6).
pub(super) fn bind_run(stmts: &mut Vec<syn::Stmt>) {
    let (lithia, run): (TokenStream, Ident) = (crate::krate::lithia(), run_token());
    stmts.insert(0, syn::parse_quote!(let #run = #lithia::__private::run_of_this_body();));
}

/// Where a body's emits stand: which of them may wait, and which say whether the body does (spec §3.6).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EmitPlace {
    /// A body nothing written says is async: its emits' values say whether it waits.
    BodyByType,
    /// The last act of such a body, which hands back what it emits, so what it waits for is all its node's task owns.
    LastAct,
    /// An async body, or an async block a body holds: an emit may wait there.
    Async,
    /// A closure a body holds, which cannot wait.
    Closure,
}

/// Replaces each `emit { node: v, o: w, … }` with the call that emits its values: the node's own, `node`, and its
/// outputs' (spec §3.6, §3.7 rule 2).
pub(super) struct LowerEmit<'a> {
    outputs: &'a [OutputSpec],
    /// Why this body may not emit `node`, if it may not.
    no_node: Option<&'static str>,
    pub(super) place: EmitPlace,
    /// The tokens whose type is known: written, or fixed by an emit before.
    typed: HashSet<String>,
    /// Whether the body names its tokens as `lent_tokens` lends them.
    pub(super) lent: bool,
    /// How many emits say whether the body waits, by `emit_waits`.
    pub(super) waits: usize,
    pub(super) errors: Option<syn::Error>,
}

/// The internal name of what the body's emit `index` says: whether it waits.
fn emit_waits(index: usize) -> Ident {
    format_ident!("__lithia_waits_{}", index)
}

/// Declares what each of a body's `count` emits says of whether it waits, before the body (spec §3.6).
pub(super) fn waits_tokens(count: usize) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let names: Vec<Ident> = (0..count).map(emit_waits).collect();
    quote!(#(let #names = #lithia::__private::EmitWaits::open();)*)
}

/// The chroma of a body with `count` emits that returns what `__lithia_returned` says.
pub(super) fn chroma_of(count: usize) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let emits: TokenStream = (0..count)
        .rev()
        .map(emit_waits)
        .fold(quote!(__lithia_returned), |more: TokenStream, waits: Ident| quote!((#waits, #more)));
    quote!(#lithia::__private::chroma_of(#emits))
}

/// What the body `__lithia_body` returns, a future to await or any other value, beside the type `held` of its node
/// where it is known (spec §3.6).
pub(super) fn returned_kind(held: bool) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let own: Ident = node_token();
    let candidate: TokenStream = match held {
        true => quote!(of(&__lithia_body, #own)),
        false => quote!(open(&__lithia_body)),
    };
    quote! {{
        #[allow(unused_imports)]
        use #lithia::__private::{ReturnedViaAwait as _, ReturnedViaSameType as _, ReturnedViaValue as _};
        (&&&#lithia::__private::ReturnedCandidate::#candidate).__lithia_returned_kind()
    }}
}

impl<'a> LowerEmit<'a> {
    /// Lowers the emits of a body in `place`, to `outputs` and the node's own value, whose type is known if `held`.
    pub(super) fn new(
        outputs: &'a [OutputSpec],
        held: bool,
        no_node: Option<&'static str>,
        place: EmitPlace,
    ) -> LowerEmit<'a> {
        let mut typed: HashSet<String> = outputs
            .iter()
            .enumerate()
            .filter(|(_, output): &(usize, &OutputSpec)| output.ty.is_some())
            .map(|(index, _): (usize, &OutputSpec)| out_token(index).to_string())
            .collect();
        if held {
            typed.insert(node_token().to_string());
        }
        LowerEmit { outputs, no_node, place, typed, lent: false, waits: 0, errors: None }
    }

    /// Visits what stands in `place` in the body.
    fn within(&mut self, place: EmitPlace, visit: impl FnOnce(&mut LowerEmit<'a>)) {
        let outer: EmitPlace = std::mem::replace(&mut self.place, place);
        visit(self);
        self.place = outer;
    }

    /// The binding of the value `written` for the output `token` writes, named `value`, and what it is emitted as: its
    /// type says whether it is called, awaited or kept, and parentheses keep it (spec §3.1, §3.6).
    fn emitted_value(&mut self, value: &Ident, token: &Ident, written: &Expr) -> (TokenStream, TokenStream) {
        let at: Span = syn::spanned::Spanned::span(written);
        let lithia: TokenStream = crate::krate::lithia_at(at);
        let known: bool = !self.typed.insert(token.to_string());
        let token: TokenStream = if self.lent {
            let lent: Ident = lent(token);
            quote!((*#lent))
        } else {
            token.to_token_stream()
        };
        // A literal and its like are neither a function nor a future (spec §3.1).
        let kept: Option<TokenStream> = match ungroup_all(written) {
            Expr::Paren(_) => Some(unparen_one(written).to_token_stream()),
            Expr::Lit(_) | Expr::Tuple(_) | Expr::Array(_) | Expr::Struct(_) | Expr::Range(_) | Expr::Repeat(_) => {
                Some(written.to_token_stream())
            }
            _ => None,
        };
        if let Some(kept) = kept {
            let emitted: TokenStream =
                quote_spanned!(at=> #lithia::__private::EmitsValue.__lithia_value(#token, #kept));
            return (quote!(let #value = #emitted;), value.to_token_stream());
        }
        let candidate: TokenStream = match (ungroup_all(written), known) {
            (Expr::Path(_), true) => quote_spanned!(at=> name_to(&#value, #token)),
            (Expr::Path(_), false) => quote_spanned!(at=> name(&#value)),
            (_, true) => quote_spanned!(at=> expression_to(&#value, #token)),
            (_, false) => quote_spanned!(at=> expression(&#value)),
        };
        let emitted: TokenStream = quote_spanned! {at=>
            (&&&&&#lithia::__private::EmittedCandidate::#candidate).__lithia_kind().__lithia_value(#token, #value)
        };
        (quote!(let #value = #written;), emitted)
    }

    /// The output `name` writes, by its name without `r#`: `emit { high: … }` writes `r#high`.
    fn index(&self, name: &Ident) -> Option<usize> {
        self.outputs.iter().position(|output: &OutputSpec| output.name.unraw() == name.unraw())
    }

    /// The token `name` writes through; an error for a name the node has not.
    fn target(&self, name: &Ident) -> syn::Result<Ident> {
        if name.unraw() == "node" {
            return match self.no_node {
                Some(why) => Err(syn::Error::new_spanned(name, why)),
                None => Ok(node_token()),
            };
        }
        match self.index(name) {
            Some(index) => Ok(out_token(index)),
            None => {
                let outputs: Vec<String> =
                    self.outputs.iter().map(|output: &OutputSpec| output.name.to_string()).collect();
                Err(syn::Error::new_spanned(name, diagnostics::no_such_output(&name.to_string(), &outputs)))
            }
        }
    }
}

/// `value` as an output of type `ty` takes it, so a value of another type is a mismatch at the value,
/// beside the type; `value` itself where the output's type is inferred.
pub(super) fn typed_value(ty: Option<&Type>, value: &Expr) -> TokenStream {
    match ty {
        Some(ty) => quote!({
            let __lithia_typed: #ty = #value;
            __lithia_typed
        }),
        None => value.to_token_stream(),
    }
}

/// Whether `expr` is an `emit { … }`.
pub(super) fn as_emit(expr: &Expr) -> Option<&syn::ExprStruct> {
    match expr {
        Expr::Struct(lit) if lit.qself.is_none() && lit.path.is_ident("emit") => Some(lit),
        _ => None,
    }
}

impl VisitMut for LowerEmit<'_> {
    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        if is_node_macro(&mac.path) {
            return;
        }
        mac.tokens = emits_in_tokens(mac.tokens.clone(), &mut |mut expr: Expr| -> Expr {
            self.visit_expr_mut(&mut expr);
            expr
        });
    }

    fn visit_expr_closure_mut(&mut self, closure: &mut syn::ExprClosure) {
        let place: EmitPlace = if closure.asyncness.is_some() { EmitPlace::Async } else { EmitPlace::Closure };
        self.within(place, |lower: &mut LowerEmit<'_>| syn::visit_mut::visit_expr_closure_mut(lower, closure));
    }

    fn visit_expr_async_mut(&mut self, block: &mut syn::ExprAsync) {
        self.within(EmitPlace::Async, |lower: &mut LowerEmit<'_>| {
            syn::visit_mut::visit_expr_async_mut(lower, block);
        });
    }

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        let Some(lit) = as_emit(expr) else {
            syn::visit_mut::visit_expr_mut(self, expr);
            return;
        };
        let mut lit: syn::ExprStruct = lit.clone();
        if let Some(rest) = &lit.rest {
            combine(
                &mut self.errors,
                syn::Error::new_spanned(rest, "`emit` names the outputs it writes; it takes no `..`"),
            );
        }
        let mut seen: HashSet<String> = HashSet::new();
        let (mut bindings, mut values): (Vec<TokenStream>, Vec<TokenStream>) = (Vec::new(), Vec::new());
        for (index, field) in lit.fields.iter_mut().enumerate() {
            syn::visit_mut::visit_expr_mut(self, &mut field.expr);
            let syn::Member::Named(name) = &field.member else {
                combine(&mut self.errors, syn::Error::new_spanned(&field.member, "`emit` names outputs"));
                continue;
            };
            let token: Ident = match self.target(name) {
                Ok(target) => target,
                Err(error) => {
                    combine(&mut self.errors, error);
                    continue;
                }
            };
            if !seen.insert(name.unraw().to_string()) {
                let what: &str = if name.unraw() == "node" { "" } else { "output " };
                combine(&mut self.errors, syn::Error::new_spanned(name, format!("{what}`{name}` is named twice")));
                continue;
            }
            let value: Ident = format_ident!("__lithia_value_{}", index);
            let (binding, emitted): (TokenStream, TokenStream) = self.emitted_value(&value, &token, &field.expr);
            bindings.push(binding);
            values.push(emitted);
        }
        // One write of every value it names, together (spec §3.7 rule 2, §6.1).
        let lithia: TokenStream = crate::krate::lithia_at(syn::spanned::Spanned::span(&lit.path));
        let run: Ident = run_token();
        let values: TokenStream = values.iter().rev().fold(
            quote!(#lithia::__private::NoMoreValues),
            |more: TokenStream, value: &TokenStream| quote!(#lithia::__private::ValueAndMore::new(#value, #more)),
        );
        let said: TokenStream = match self.place {
            EmitPlace::BodyByType | EmitPlace::LastAct => {
                let waits: Ident = emit_waits(self.waits);
                self.waits += 1;
                quote!(#waits.__lithia_said_by(&__lithia_values);)
            }
            EmitPlace::Async | EmitPlace::Closure => TokenStream::new(),
        };
        let at: Span = syn::spanned::Spanned::span(&lit.path);
        let emit: TokenStream = match self.place {
            EmitPlace::BodyByType | EmitPlace::Async => {
                quote_spanned!(at=> #lithia::__private::emit_values(#run, __lithia_values).await;)
            }
            EmitPlace::LastAct => quote_spanned!(at=> #lithia::__private::emit_values(#run, __lithia_values)),
            EmitPlace::Closure => quote_spanned!(at=> #lithia::__private::emit_in_a_closure(#run, __lithia_values);),
        };
        *expr = syn::parse_quote!({
            #(#bindings)*
            #[allow(unused_imports)]
            use #lithia::__private::{
                EmittedViaAwait as _, EmittedViaCall as _, EmittedViaCallAwait as _, EmittedViaSameType as _,
                EmittedViaValue as _,
            };
            let __lithia_values = #values;
            #said
            #emit
        });
    }
}

/// Finds the emits in a body or a value: the first one's `emit`, and whether any names `node`, the node's own value.
#[derive(Default)]
pub(super) struct EmitScan {
    pub(super) first: Option<syn::Path>,
    pub(super) node: bool,
    pub(super) count: usize,
}

impl EmitScan {
    /// The emits of `body`.
    pub(super) fn of(body: &Expr) -> EmitScan {
        let mut scan: EmitScan = EmitScan::default();
        scan.visit_expr(body);
        scan
    }

    /// The emits of the block `body`.
    pub(super) fn of_block(body: &syn::Block) -> EmitScan {
        let mut scan: EmitScan = EmitScan::default();
        scan.visit_block(body);
        scan
    }
}

impl<'ast> Visit<'ast> for EmitScan {
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if is_node_macro(&mac.path) {
            return;
        }
        emits_in_tokens(mac.tokens.clone(), &mut |expr: Expr| -> Expr {
            self.visit_expr(&expr);
            expr
        });
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        if let Some(lit) = as_emit(expr) {
            self.first.get_or_insert_with(|| lit.path.clone());
            self.count += 1;
            self.node |= lit.fields.iter().any(
                |field: &syn::FieldValue| matches!(&field.member, syn::Member::Named(name) if name.unraw() == "node"),
            );
        }
        syn::visit::visit_expr(self, expr);
    }
}

/// The block `value` is, where it emits, so its value is what it emits, as a body's is (spec §3.6).
pub(super) fn emitting_block(value: &Expr) -> Option<&syn::Block> {
    match ungroup_all(value) {
        Expr::Block(body) if body.label.is_none() && body.attrs.is_empty() => {
            EmitScan::of_block(&body.block).first.is_some().then_some(&body.block)
        }
        _ => None,
    }
}

/// Finds or rewrites each `emit { … }` in a macro's tokens, as `select!`'s arms hold them, past any
/// nested `node!`; `f` gets each as an expression and returns its replacement.
fn emits_in_tokens(tokens: TokenStream, f: &mut dyn FnMut(Expr) -> Expr) -> TokenStream {
    let trees: Vec<proc_macro2::TokenTree> = tokens.into_iter().collect();
    let mut out: TokenStream = TokenStream::new();
    let mut i: usize = 0;
    while i < trees.len() {
        let brace: Option<&proc_macro2::Group> = match trees.get(i + 1) {
            Some(proc_macro2::TokenTree::Group(group)) if group.delimiter() == proc_macro2::Delimiter::Brace => {
                Some(group)
            }
            _ => None,
        };
        // A nested `node!`'s emits are its own.
        if let Some(end) = node_call_at(&trees, i) {
            out.extend(trees[i..end].iter().cloned());
            i = end;
            continue;
        }
        match &trees[i] {
            proc_macro2::TokenTree::Ident(ident) if ident == "emit" && brace.is_some() => {
                let tokens: TokenStream = quote!(#ident #brace);
                match syn::parse2::<Expr>(tokens.clone()) {
                    Ok(expr) => out.extend(f(expr).to_token_stream()),
                    Err(_) => out.extend(tokens),
                }
                i += 2;
                continue;
            }
            proc_macro2::TokenTree::Group(group) => {
                let inner: TokenStream = emits_in_tokens(group.stream(), f);
                out.extend([proc_macro2::TokenTree::Group(regrouped(group, inner))]);
            }
            other => out.extend([other.clone()]),
        }
        i += 1;
    }
    out
}

/// The outputs a synchronous body emits at its top level before anything could leave it early:
/// those are never pending (spec §3.7 rule 5).
pub(super) fn never_pending(stmts: &[syn::Stmt]) -> HashSet<String> {
    let mut found: HashSet<String> = HashSet::new();
    for stmt in stmts {
        let expr: Option<&Expr> = match stmt {
            syn::Stmt::Expr(expr, _) => Some(expr),
            _ => None,
        };
        if let Some(lit) = expr.and_then(as_emit) {
            let mut exits: ExitScan = ExitScan::statement();
            for field in &lit.fields {
                exits.visit_expr(&field.expr);
            }
            if exits.found {
                break;
            }
            for field in &lit.fields {
                if let syn::Member::Named(name) = &field.member {
                    found.insert(name.unraw().to_string());
                }
            }
            continue;
        }
        let mut exits: ExitScan = ExitScan::statement();
        exits.visit_stmt(stmt);
        if exits.found {
            break;
        }
    }
    found
}

/// Declares each output's token, `Out::new(i)`, before the body that emits to it.
pub(super) fn out_tokens(outputs: &[OutputSpec]) -> TokenStream {
    let tokens: Vec<TokenStream> = outputs
        .iter()
        .enumerate()
        .map(|(index, output): (usize, &OutputSpec)| -> TokenStream {
            let token: Ident = out_token(index);
            let at: u32 = index as u32;
            // A typed output's token holds its type, which its emits and `init` take as well (`typed_value`).
            match &output.ty {
                Some(ty) => {
                    let lithia: TokenStream = crate::krate::lithia_at(output.name.span());
                    quote_spanned!(output.name.span()=> let #token = #lithia::__private::OutputIndex::<#ty>::new(#at);)
                }
                None => {
                    let lithia: TokenStream = crate::krate::lithia_at(output.name.span());
                    quote_spanned!(output.name.span()=> let #token = #lithia::__private::OutputIndex::new(#at);)
                }
            }
        })
        .collect();
    quote!(#(#tokens)*)
}

/// A closure making the outputs' declarations, called after the body's emits fix their types;
/// `init_needed` unless the body runs at creation and emits the never-pending ones then.
pub(super) fn declarations(outputs: &[OutputSpec], never: &HashSet<String>, init_needed: bool) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let decls: Vec<TokenStream> = declared(outputs, never, init_needed, None);
    quote!(|| -> ::std::vec::Vec<#lithia::__private::OutputDecl> { ::std::vec![#(#decls),*] })
}

/// `declarations` for a derived body whose value's type decides whether it is async: the closure takes whether it
/// is synchronous, as only a synchronous body's outputs are never pending (spec §3.7 rule 5).
pub(super) fn declarations_by_kind(outputs: &[OutputSpec], never: &HashSet<String>) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let sync: Ident = Ident::new("__lithia_sync", proc_macro2::Span::call_site());
    let decls: Vec<TokenStream> = declared(outputs, never, true, Some(&sync));
    quote!(|#sync: bool| -> ::std::vec::Vec<#lithia::__private::OutputDecl> { ::std::vec![#(#decls),*] })
}

/// `declarations` for a source node's block whose emits say whether it waits, `__lithia_chroma`: only one that runs at
/// once emits an output on every path before it is read (spec §3.7 rule 5).
fn declarations_by_chroma(outputs: &[OutputSpec], never: &HashSet<String>) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let at_once: Ident = Ident::new("__lithia_at_once", proc_macro2::Span::call_site());
    let decls: Vec<TokenStream> = declared(outputs, never, false, Some(&at_once));
    quote!(|| -> ::std::vec::Vec<#lithia::__private::OutputDecl> {
        let #at_once: bool = __lithia_chroma.__lithia_at_once();
        ::std::vec![#(#decls),*]
    })
}

/// Each output's declaration; one the body emits on every path is never pending, where `sync` holds if given.
fn declared(
    outputs: &[OutputSpec],
    never: &HashSet<String>,
    init_needed: bool,
    sync: Option<&Ident>,
) -> Vec<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    outputs
        .iter()
        .enumerate()
        .map(|(index, output): (usize, &OutputSpec)| -> TokenStream {
            let token: Ident = out_token(index);
            let name: &Ident = &output.name;
            let never_pending: bool = never.contains(&name.unraw().to_string());
            let init: TokenStream = match (&output.init, never_pending && !init_needed) {
                (Some(init), _) => {
                    let init: TokenStream = typed_value(output.ty.as_ref(), init);
                    quote!(::core::option::Option::Some(#init))
                }
                (None, true) if sync.is_some() => quote!(__lithia_chroma.__lithia_output_init(#token)),
                (None, true) => quote!(::core::option::Option::None),
                (None, false) => {
                    let lithia: TokenStream = crate::krate::lithia_at(name.span());
                    quote_spanned!(name.span()=>
                        ::core::option::Option::Some(<_ as #lithia::__private::OutputDefault>::__lithia_output_init())
                    )
                }
            };
            let equals: TokenStream = match &output.equals {
                Some(equals) => quote!(.equals(#equals)),
                None => TokenStream::new(),
            };
            let implicit: TokenStream = if output.equals.is_some() || output.no_equals {
                quote!(#lithia::__private::no_implicit)
            } else {
                implicit_comparator()
            };
            let never_pending: TokenStream = match (never_pending, sync) {
                (true, Some(sync)) => quote!(#sync),
                (never_pending, _) => quote!(#never_pending),
            };
            quote! {
                #lithia::__private::output_decl(
                    #token,
                    #init,
                    #never_pending,
                    #lithia::__private::Options::new(#lithia::__private::Policies::new()) #equals,
                    #implicit,
                )
            }
        })
        .collect()
}

/// The sub-graph of `__lithia_host`, whose sub-nodes `names`, of visibility `vis`, hold `values`: a struct
/// local to the call, or the named type `types!()` defines (spec §3.7, §4.3).
fn sub_graph_of(vis: &[&Visibility], names: &[&Ident], values: &[TokenStream], target: &SubGraphTarget) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let (naming, attributes): (&Naming, &TokenStream) = match target {
        SubGraphTarget::Local(naming, attributes) => (naming, attributes),
        // Its fields are the type's, so a value of another handle is rustc's mismatch at the field.
        // A named view of handles holds its nodes in the struct it derefs to (spec §4.3).
        SubGraphTarget::Named { path, .. } => {
            let mut nodes: syn::Path = path.clone();
            if let Some(last) = nodes.segments.last_mut() {
                last.ident = lithia_parsing::names::suffixed(&last.ident, lithia_parsing::names::NODES_SUFFIX);
            }
            return quote! {
                #path {
                    __lithia_nodes: #nodes { #(#names: #values,)* node: #lithia::NodeOf::__lithia_new(__lithia_host) },
                }
            };
        }
    };
    let params: Vec<Ident> = (0..names.len()).map(|i: usize| format_ident!("__lithia_T{}", i)).collect();
    let handle: TokenStream =
        quote!(#lithia::Readable + ::core::clone::Clone + ::core::marker::Send + ::core::marker::Sync + 'static);
    let generated: TokenStream = generated(&params, names, naming);
    let labels: Vec<String> = names.iter().map(|name: &&Ident| name.unraw().to_string()).collect();
    quote! {
        #[allow(non_camel_case_types)]
        #attributes
        struct __lithia_Subs<#(#params),*> {
            #(#vis #names: #params,)*
        }
        impl<#(#params: ::core::clone::Clone),*> ::core::clone::Clone for __lithia_Subs<#(#params),*> {
            fn clone(&self) -> Self {
                __lithia_Subs { #(#names: ::core::clone::Clone::clone(&self.#names),)* }
            }
        }
        impl<#(#params: #handle),*> #lithia::__private::SubNodes for __lithia_Subs<#(#params),*> {
            fn __lithia_move_dep(&self, read_only: bool) {
                #(#lithia::Readable::__lithia_move_dep(&self.#names, read_only);)*
            }
            fn __lithia_field(&self) {
                #(#lithia::__private::field_of(&self.#names);)*
            }
        }
        impl<#(#params: #lithia::__private::HandleViews),*> #lithia::__private::SubViews for __lithia_Subs<#(#params),*> {
            type Accessors = __lithia_Subs<#(<#params as #lithia::__private::HandleViews>::Accessor),*>;
            type Setters = __lithia_Subs<#(<#params as #lithia::__private::HandleViews>::Setter),*>;
            fn accessors(&self) -> Self::Accessors {
                __lithia_Subs { #(#names: #lithia::__private::HandleViews::accessor_view(&self.#names),)* }
            }
            fn setters(&self) -> Self::Setters {
                __lithia_Subs { #(#names: #lithia::__private::HandleViews::setter_view(&self.#names),)* }
            }
        }
        impl<#(#params: #lithia::__private::Identified),*> #lithia::__private::SubtleIds for __lithia_Subs<#(#params),*> {
            fn __lithia_ids(&self, each: &mut dyn ::core::ops::FnMut(&'static str, #lithia::NodeId)) {
                #(each(#labels, #lithia::__private::Identified::__lithia_node_id(&self.#names));)*
            }
        }
        #generated
        let __lithia_subs = __lithia_Subs { #(#names: #values,)* };
        #lithia::__private::sub_graph(__lithia_host, __lithia_subs)
    }
}

/// The `SubGraphType` impl of the sub-nodes struct, beside it in the call's block, so the impl is
/// local and `non_local_definitions` has nothing to say (spec §4.3).
fn generated(params: &[Ident], names: &[&Ident], naming: &Naming) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let Naming { name, path, .. }: &Naming = naming;
    let path: TokenStream = full_path(path);
    let labels: Vec<String> = names.iter().map(|name: &&Ident| name.unraw().to_string()).collect();
    quote! {
        impl<#(#params),*> #lithia::SubGraphType for __lithia_Subs<#(#params),*> {
            const NAME: &'static str = #name;
            const PATH: &'static str = #path;
            const SUBTLE_NAMES: &'static [&'static str] = &[#(#labels),*];
        }
    }
}

/// The sub-graph of a host-node with outputs, its handles from `out` (`derived_out` or `source_out`).
pub(super) fn output_sub_graph(outputs: &[OutputSpec], source: bool, target: &SubGraphTarget) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let vis: Vec<&Visibility> = outputs.iter().map(|output: &OutputSpec| &output.vis).collect();
    let names: Vec<&Ident> = outputs.iter().map(|output: &OutputSpec| &output.name).collect();
    let out: TokenStream = if source { quote!(source_out) } else { quote!(derived_out) };
    let values: Vec<TokenStream> = (0..outputs.len())
        .map(|index: usize| {
            let token: Ident = out_token(index);
            quote!(#lithia::__private::#out(&__lithia_host, #token))
        })
        .collect();
    sub_graph_of(&vis, &names, &values, target)
}

/// What is written of the own value of a source node whose body emits it itself: its `init`, and the type a typed field
/// gives it (spec §3.7 rule 5).
pub(super) struct OwnValue<'a> {
    pub(super) init: Option<&'a Expr>,
    pub(super) holds: Option<&'a Expr>,
}

/// Expands a source host-node whose body runs when it is created, or, without outputs, a source node whose block emits
/// its value (spec §3.6, §3.7 rule 4).
pub(super) fn expand_source_host(
    outputs: &[OutputSpec],
    block: &syn::Block,
    site: &TokenStream,
    own: OwnValue<'_>,
    chains: &OptionChains,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    let options: &TokenStream = &chains.creation;
    // No body yields, as the derived and async forms check too (spec §4.6).
    refuse_yield(|scan: &mut YieldScan| scan.visit_block(block))?;
    let scan: EmitScan = EmitScan::of_block(block);
    let mut body: syn::Block = block.clone();
    if scan.first.is_some() {
        return source_block(outputs, body, &scan, site, own, chains, target);
    }
    let tokens: TokenStream = out_tokens(outputs);
    let decls: TokenStream = declarations(outputs, &HashSet::new(), false);
    if target.unit_host() {
        unit_tail(&mut body.stmts);
    }
    let stmts: &[syn::Stmt] = &body.stmts;
    let sub_graph: TokenStream = output_sub_graph(outputs, true, target);
    // A named type's source host-node holds `()`, which its body's value must be (spec §4.3).
    let ty: TokenStream = if target.is_named() { quote!(-> ()) } else { TokenStream::new() };
    Ok(quote! {{
        #site
        #tokens
        let __lithia_host = #lithia::__private::source_host(&__LITHIA_SITE, || #ty { #(#stmts)* }, #options, #decls);
        #sub_graph
    }})
}

/// Whether `body` has one emit and it is the body's last act, with no way out before it: what it emits is then what the
/// body hands back, as a returned value is (spec §3.6).
fn emits_last(body: &syn::Block, scan: &EmitScan) -> bool {
    let Some((syn::Stmt::Expr(last, _), before)) = body.stmts.split_last() else { return false };
    scan.count == 1
        && as_emit(last).is_some()
        && !before.iter().any(|stmt: &syn::Stmt| {
            let mut exits: ExitScan = ExitScan::statement();
            exits.visit_stmt(stmt);
            exits.found
        })
}

/// Expands a source node whose block emits, a host-node where it has outputs: the block runs in the call that makes the
/// node until it first waits, and its emits' values say whether it does (spec §3.1, §3.6, §3.7 rule 4).
fn source_block(
    outputs: &[OutputSpec],
    mut body: syn::Block,
    scan: &EmitScan,
    site: &TokenStream,
    own: OwnValue<'_>,
    chains: &OptionChains,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    let options: &TokenStream = &chains.creation;
    let written: Vec<syn::Stmt> = body.stmts.clone();
    let never: HashSet<String> = never_pending(&written);
    let last: bool = emits_last(&body, scan);
    let no_node: Option<&'static str> = target.is_named().then(|| diagnostics::emit_of_a_unit_host(true));
    let place: EmitPlace = if last { EmitPlace::LastAct } else { EmitPlace::BodyByType };
    let mut lower: LowerEmit<'_> = LowerEmit::new(outputs, own.holds.is_some(), no_node, place);
    lower.lent = true;
    lower.visit_block_mut(&mut body);
    let waits: usize = lower.waits;
    if let Some(errors) = lower.errors {
        return Err(errors);
    }
    bind_run(&mut body.stmts);
    if last && let Some(syn::Stmt::Expr(_, semi)) = body.stmts.last_mut() {
        *semi = None;
    }
    if !last && target.unit_host() {
        unit_tail(&mut body.stmts);
    }
    let stmts: &[syn::Stmt] = &body.stmts;
    let make: TokenStream = if last {
        quote!(let __lithia_body = || { #(#stmts)* };)
    } else {
        // A named type's source host-node holds `()`, which its body's value must be (spec §4.3).
        let unit: Option<TokenStream> =
            (target.is_named() || lithia_parsing::syntax::never_completes(&written)).then(|| quote!(()));
        let block: TokenStream = super::typed_future(unit, quote!(async { #(#stmts)* }));
        quote! {
            #[allow(clippy::async_yields_async, clippy::await_holding_lock, clippy::await_holding_refcell_ref)]
            let __lithia_block = #block;
            let __lithia_body = move || __lithia_block;
        }
    };
    let end: TokenStream = match scan.node {
        true => {
            returned_value_end(&written, &quote!(#lithia::__private::body_returned(&__lithia_body, __lithia_out_node)))
        }
        // What it returns is its node's value (spec §3.6).
        false => quote!(#lithia::__private::EndsWithItem),
    };
    let out: Ident = node_token();
    let always_emitted: bool = never.contains("node") || !scan.node;
    let start: TokenStream = match own.init {
        Some(_) => start(always_emitted, own.init),
        None => {
            let start: TokenStream = start(always_emitted, None);
            quote!(__lithia_chroma.__lithia_start(#out, || #start))
        }
    };
    let tokens: TokenStream = out_tokens(outputs);
    let (marks, chroma): (TokenStream, TokenStream) = (waits_tokens(waits), chroma_of(waits));
    let lent: TokenStream = lent_tokens(outputs);
    let returned: TokenStream = returned_kind(own.holds.is_some());
    let decls: TokenStream = declarations_by_chroma(outputs, &never);
    let sub_graph: TokenStream =
        if outputs.is_empty() { quote!(__lithia_host) } else { output_sub_graph(outputs, true, target) };
    let own: TokenStream = own_token(None, own.holds);
    Ok(quote! {{
        #site
        #tokens
        #own
        let __lithia_host = {
            #marks
            #lent
            #make
            let __lithia_returned = #returned;
            let __lithia_body = __lithia_returned.__lithia_block(__lithia_body);
            let __lithia_chroma = #chroma;
            let __lithia_end = #end;
            let __lithia_start = #start;
            __lithia_chroma.__lithia_source_block(
                &__LITHIA_SITE, __lithia_start, #out, (__lithia_body, __lithia_end), #options, #decls,
            )
        };
        #sub_graph
    }})
}

/// Expands a node of fields: each field `node!(value)` in order, seeing those before it, and a host-node of
/// `()` holding the node's options (spec §3.7); a nested sub-graph is given its type or its naming (spec §4.3).
pub(super) fn expand_fields(
    fields: &[FieldSpec],
    site: &TokenStream,
    chains: &OptionChains,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    let options: &TokenStream = &chains.creation;
    let mut errors: Option<syn::Error> = None;
    // The fields written with a named type, `m: other::Size = made`: that type is what the field holds, not a
    // node's value's (spec §4.3).
    let held: Vec<String> = match target {
        SubGraphTarget::Named { fields: Some(inferred), .. } => inferred
            .iter()
            .filter(|found: &&Inferred| found.path.len() == 1 && found.named)
            .map(|found: &Inferred| found.path[0].clone())
            .collect(),
        _ => Vec::new(),
    };
    let Naming { name: outer, path, .. }: &Naming = target.naming();
    let lets: Vec<TokenStream> = fields
        .iter()
        .map(|field: &FieldSpec| -> TokenStream {
            let name: &Ident = &field.name;
            // Each field's node takes its outer's name and node path with its field's: `MakeRectW` and
            // `make@rect.w`, and a nested named type its type's name, `pos::Size` (spec §4.3).
            let field_name: String = name.unraw().to_string();
            let field_path: String = format!("{path}.{field_name}");
            let joined: String = format!("{outer}{}", pascal(&field_name));
            let role: Role = role_of(&field.form);
            let graph: bool = matches!(role, Role::Graph(_));
            // The value's type a typed field writes, at the field or in its handle's type, is given to its node, whose
            // value takes it where its own type is open, as `z: String = "z".into()` (spec §3.7).
            let holds: Option<Type> = match (&field.ty, field.ty.as_ref().and_then(handle_type)) {
                (Some(_), Some((_, Some(value)))) => Some(value),
                (Some(ty), None) if !held.contains(&field_name) => Some(ty.clone()),
                _ => None,
            }
            .filter(|ty: &Type| !matches!(ty, Type::Infer(_)));
            let holds: TokenStream = match holds {
                Some(ty) => quote!(, __lithia_holds: ::core::marker::PhantomData::<#ty>),
                None => TokenStream::new(),
            };
            let nested: Option<TokenStream> = match (target, role) {
                (SubGraphTarget::Named { path, .. }, Role::Graph(tokens)) => match nested_path(path, name) {
                    Ok(nested) => {
                        let shown: String = nested_shown(outer, &field_name).unwrap_or(joined);
                        Some(with_option(with_type(tokens, &nested), quote!(__lithia_name: (#shown, #field_path))))
                    }
                    Err(why) => {
                        let message: String =
                            format!("this sub-graph has no type of its own: {why}; name the field apart");
                        combine(&mut errors, syn::Error::new_spanned(name, message));
                        None
                    }
                },
                (_, Role::Graph(tokens)) => Some(with_option(tokens, quote!(__lithia_name: (#joined, #field_path)))),
                // A field written `x: node!(5u32)` is that `node!`'s input, so the node it makes is named by the
                // field, as a field's own node is, rather than as a call of the file no `let` binds (spec §4.3).
                _ => {
                    let form: TokenStream =
                        field_call(&field.form).map_or_else(|| field.form.clone(), |call: syn::Macro| call.tokens);
                    Some(with_option(form, quote!(__lithia_name: (#joined, #field_path) #holds)))
                }
            };
            let form: &TokenStream = nested.as_ref().unwrap_or(&field.form);
            // A node's own form is pointed at where the field writes it, its `node!` included.
            let written: &TokenStream = if graph { form } else { &field.form };
            let at: Span =
                written.clone().into_iter().next().map_or(name.span(), |tree: proc_macro2::TokenTree| tree.span());
            // A named type's field owns its handle, so a reference to one is cloned, by its type; an unnamed
            // sub-graph's struct is generic over its fields' types, and holds a `'static` reference (spec §4.3).
            let owned = |span: Span, made: TokenStream| -> TokenStream {
                match target {
                    SubGraphTarget::Named { .. } => {
                        let lithia: TokenStream = crate::krate::lithia_at(span);
                        quote_spanned!(span=> #lithia::__private::owned(#made))
                    }
                    SubGraphTarget::Local(..) => made,
                }
            };
            match (&field.ty, field.ty.as_ref().and_then(handle_type)) {
                // A handle's type written at a field is its node's, and its argument the value's (spec §4.3).
                (Some(handle), Some((_, Some(value)))) => {
                    let made: TokenStream = owned(at, {
                        let lithia: TokenStream = crate::krate::lithia_at(at);
                        quote_spanned!(at=> #lithia::__private::typed_field::<#value, _>(#lithia::node!(#form)))
                    });
                    quote_spanned!(at=> let #name: #handle = #made;)
                }
                (Some(handle), Some((_, None))) => {
                    let made: TokenStream = owned(at, {
                        let lithia: TokenStream = crate::krate::lithia_at(at);
                        quote_spanned!(at=> #lithia::node!(#form))
                    });
                    quote_spanned!(at=> let #name: #handle = #made;)
                }
                (Some(_), None) if held.contains(&name.unraw().to_string()) => {
                    let made: TokenStream = owned(at, {
                        let lithia: TokenStream = crate::krate::lithia_at(at);
                        quote_spanned!(at=> #lithia::node!(#form))
                    });
                    quote_spanned!(at=> let #name = #made;)
                }
                // A typed field's node holds its type, whatever node its form makes; a mismatch points at its value.
                (Some(ty), None) => {
                    let made: TokenStream = owned(at, {
                        let lithia: TokenStream = crate::krate::lithia_at(at);
                        quote_spanned!(at=> #lithia::__private::typed_field::<#ty, _>(#lithia::node!(#form)))
                    });
                    quote_spanned!(at=> let #name = #made;)
                }
                (None, _) => {
                    let made: TokenStream = owned(name.span(), {
                        let lithia: TokenStream = crate::krate::lithia_at(name.span());
                        quote_spanned!(name.span()=> #lithia::node!(#form))
                    });
                    quote_spanned!(name.span()=> let #name = #made;)
                }
            }
        })
        .collect();
    let vis: Vec<&Visibility> = fields.iter().map(|field: &FieldSpec| &field.vis).collect();
    let names: Vec<&Ident> = fields.iter().map(|field: &FieldSpec| &field.name).collect();
    // Each value is its field's binding, placed at the field's form, where rustc points at a mismatch.
    let values: Vec<TokenStream> = fields
        .iter()
        .map(|field: &FieldSpec| -> TokenStream {
            let mut value: Ident = field.name.clone();
            if let Some(first) = field.form.clone().into_iter().next() {
                value.set_span(field.name.span().located_at(first.span()));
            }
            quote!(#value)
        })
        .collect();
    if let Some(errors) = errors {
        return Err(errors);
    }
    let sub_graph: TokenStream = sub_graph_of(&vis, &names, &values, target);
    Ok(quote! {{
        #site
        #(#lets)*
        let __lithia_host = #lithia::__private::source(&__LITHIA_SITE, (), #options);
        #sub_graph
    }})
}

/// The path of the type nested in the named type at `outer` for its field `field`: the type's module,
/// its name in snake_case, then the field's name in PascalCase; `Pos`'s `size` is `pos::Size` (spec §4.3).
pub(super) fn nested_path(outer: &syn::Path, field: &Ident) -> Result<TokenStream, String> {
    let mut segments: Vec<&Ident> = outer.segments.iter().map(|segment: &syn::PathSegment| &segment.ident).collect();
    let last: Option<&Ident> = segments.pop();
    let module: Option<Ident> = last.map(|last: &Ident| module_name(&last.unraw().to_string()));
    let nested: Ident = nested_name(field)?;
    Ok(quote!(#(#segments::)* #module::#nested))
}

#[cfg(test)]
mod tests {
    use syn::Expr;

    use lithia_parsing::syntax::body_stmts;

    use super::{EmitScan, never_pending};

    #[test]
    fn emits_inside_lithias_node_are_its_own_and_inside_another_macro_the_bodys() {
        let refused = |body: &str| -> bool {
            EmitScan::of(&syn::parse_str::<Expr>(body).expect("the body parses")).first.is_some()
        };
        assert!(!refused("{ node!(|x| (a) { emit { a: 1 } }); }"));
        assert!(!refused("{ tokio::select! { _ = t => { ::lithia::node!((a) { emit { a: 1 } }); } } }"));
        assert!(refused("{ other::node!(|x| (a) { emit { a: 1 } }); }"));
        assert!(refused("{ tokio::select! { _ = t => { other::node!(emit { a: 1 }); } } }"));
    }

    /// Synchronous bodies, and the outputs each emits before anything could leave it (spec §3.7 rule 5).
    const EMITS: &[(&str, &str, &[&str])] = &[
        ("emits only", "{ emit { a: 1 }; emit { b: 2 }; }", &["a", "b"]),
        ("return between", "{ emit { a: 1 }; if c { return; } emit { b: 2 }; }", &["a"]),
        ("? in an emit", "{ emit { a: x? }; emit { b: 1 }; }", &[]),
        ("println!", "{ println!(\"x\"); emit { a: 1 }; }", &["a"]),
        ("? in format!", "{ let s = format!(\"{}\", x?); emit { a: 1 }; }", &[]),
        ("an unknown macro", "{ my_macro!(); emit { a: 1 }; }", &[]),
        ("matches!", "{ if matches!(x, Some(_)) {} emit { a: 1 }; }", &["a"]),
        ("continue of a loop", "{ for x in xs { continue; } emit { a: 1 }; }", &[]),
        ("labelled break of a loop", "{ 'l: loop { break 'l; } emit { a: 1 }; }", &[]),
        ("break in select!", "{ crossbeam::select! { recv(r) -> v => break } emit { a: 1 }; }", &[]),
        ("return in a closure", "{ let f = || { return 1; }; emit { a: 1 }; }", &["a"]),
        ("a nested node!", "{ let n = node!(5u32); emit { a: 1 }; }", &["a"]),
        ("? in a nested node!", "{ let n = node!(make()?); emit { a: 1 }; }", &[]),
        ("another crate's node!", "{ let n = other::node!(5u32); emit { a: 1 }; }", &[]),
    ];

    #[test]
    fn outputs_emitted_before_any_way_out_are_never_pending() {
        let failed: Vec<String> = EMITS
            .iter()
            .filter_map(|(name, body, expected): &(&str, &str, &[&str])| {
                let body: Expr = syn::parse_str(body).expect("the body parses");
                let mut found: Vec<String> = never_pending(&body_stmts(&body)).into_iter().collect();
                found.sort();
                (found != *expected).then(|| format!("{name}: got {found:?}, expected {expected:?}"))
            })
            .collect();
        assert!(failed.is_empty(), "never_pending is wrong for:\n{}", failed.join("\n"));
    }
}
