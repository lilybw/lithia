// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Host-nodes: lowering `emit`, declaring outputs, and their sub-graphs (spec §3.7).

use std::collections::{BTreeSet, HashSet};
use std::iter;

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, Ident, Type, Visibility};

use lithia_parsing::diagnostics;
use lithia_parsing::hosted::OutputSpec;
use lithia_parsing::macros::{is_node_macro, node_call_at};
use lithia_parsing::names::{module_name, nested_name};
use lithia_parsing::site::Naming;
use lithia_parsing::syntax::{ExitScan, YieldScan, combine, refuse_yield, regrouped, ungroup_all, unparen_one};

use super::creation::{Creation, RunsBody};
use super::emitting::{node_token, own_token, returned_value_end, start};
use super::full_path;
use super::keyed::{KeyArg, detectors};
use super::load_inputs::LoadInputs;
use super::options::{OptionChains, implicit_comparator, with_policy};
use super::target::{SubGraphTarget, unit_tail};

/// The internal name of output `index`'s token.
pub(super) fn out_token(index: usize) -> Ident {
    format_ident!("__lithia_out_{}", index)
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

/// Replaces each `emit { node: v, o: w, … }` with one call a name, in the order written, that writes the value or hands it
/// over: the node's own, `node`, and its outputs' (spec §3.6, §3.7 rule 2).
pub(super) struct LowerEmit<'a> {
    outputs: &'a [OutputSpec],
    /// Why this body may not emit `node`, if it may not.
    no_node: Option<&'static str>,
    /// What the loads given by the emits being lowered are made of, where those run in the call that makes a keyed node,
    /// which compares each with the one given before (spec §4.7).
    loads: Option<LoadInputs>,
    /// The tokens whose type is known: written, or fixed by an emit before.
    typed: HashSet<String>,
    /// What each value that says whether it is awaited, by `emit_awaits`, is for: the token it writes through.
    pub(super) awaits: Vec<Ident>,
    pub(super) errors: Option<syn::Error>,
}

/// The internal name of what a body's emitted value `index` says: whether it is awaited.
fn emit_awaits(index: usize) -> Ident {
    format_ident!("__lithia_awaits_{}", index)
}

/// Declares what each of the `count` values a body emits says of whether it is awaited, before the body (spec §3.6).
pub(super) fn awaits_tokens(count: usize) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let names: Vec<Ident> = (0..count).map(emit_awaits).collect();
    quote!(#(let #names = #lithia::__private::EmitAwaits::open();)*)
}

/// The chroma of the `emits` among a body's values and of `last`: what it returns, `__lithia_returned`, or nothing more.
pub(super) fn chroma_of(emits: impl Iterator<Item = usize>, last: TokenStream) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let said: Vec<TokenStream> =
        emits.map(|index: usize| emit_awaits(index).into_token_stream()).chain(iter::once(last)).collect();
    let paired: TokenStream = paired_by_halves(&said);
    quote!(#lithia::__private::chroma_of(#paired))
}

/// `items` as pairs of pairs, `((a, b), (c, d))`, so that rustc's recursion limit bounds no node's number of outputs.
fn paired_by_halves(items: &[TokenStream]) -> TokenStream {
    match items {
        [] => TokenStream::new(),
        [only] => only.clone(),
        _ => {
            let (first, second): (&[TokenStream], &[TokenStream]) = items.split_at(items.len() / 2);
            let (first, second): (TokenStream, TokenStream) = (paired_by_halves(first), paired_by_halves(second));
            quote!((#first, #second))
        }
    }
}

/// Those of `awaits`, by what each is for, that are for `token`.
fn awaits_for<'a>(awaits: &'a [Ident], token: &Ident) -> impl Iterator<Item = usize> + 'a {
    let token: Ident = token.clone();
    awaits.iter().enumerate().filter(move |(_, of): &(usize, &Ident)| **of == token).map(|(at, _): (usize, &Ident)| at)
}

/// What a probe is told a value is for: `token`, where the type it holds is `known`, else that the type is open.
pub(super) fn held_by(token: &Ident, known: bool, at: Span) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia_at(at);
    match known {
        true => quote_spanned!(at=> #token),
        false => quote_spanned!(at=> #lithia::__private::TypeStillOpen),
    }
}

/// What the body `__lithia_body` returns, a future to await or any other value, beside the type `held` of its node
/// where it is known (spec §3.6).
pub(super) fn returned_kind(held: bool) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let own: Ident = node_token();
    let held: TokenStream = held_by(&own, held, Span::call_site());
    quote! {{
        #[allow(unused_imports)]
        use #lithia::__private::{ReturnedViaAwait as _, ReturnedViaSameType as _, ReturnedViaValue as _};
        (&&&#lithia::__private::ReturnedCandidate(&__lithia_body, #held)).__lithia_returned_kind()
    }}
}

impl<'a> LowerEmit<'a> {
    /// Lowers the emits of a body, to `outputs` and the node's own value, whose type is known if `held`.
    pub(super) fn new(
        outputs: &'a [OutputSpec],
        held: bool,
        no_node: Option<&'static str>,
        loads: Option<LoadInputs>,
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
        LowerEmit { outputs, no_node, loads, typed, awaits: Vec::new(), errors: None }
    }

    /// Lowers the emits of `body`, the block of a source node, statement by statement.
    fn lower_block(&mut self, body: &mut syn::Block) {
        for (statement, stmt) in body.stmts.iter_mut().enumerate() {
            if let Some(loads) = &mut self.loads {
                loads.enter(statement);
            }
            self.visit_stmt_mut(stmt);
        }
        if let Some(loads) = self.loads.take() {
            body.stmts.splice(0..0, loads.bound_first());
        }
    }

    /// The emit of `written` to what `token` writes: its type says whether it is called, handed over or written as it is,
    /// and parentheses keep it (spec §3.1, §3.6). `inputs` are what a load it gives is compared by, if it is.
    fn emit_of(&mut self, token: &Ident, written: &Expr, inputs: Option<TokenStream>, at: Span) -> TokenStream {
        let of_value: Span = syn::spanned::Spanned::span(written);
        let lithia: TokenStream = crate::krate::lithia_at(of_value);
        let known: bool = !self.typed.insert(token.to_string());
        // A literal and its like are neither a function nor a future (spec §3.1).
        let kept: Option<TokenStream> = match ungroup_all(written) {
            Expr::Paren(_) => Some(unparen_one(written).to_token_stream()),
            literal if is_a_literal(literal) => Some(written.to_token_stream()),
            _ => None,
        };
        // Taken before the expression is evaluated, which may consume what it is made of.
        let inputs: Option<TokenStream> = inputs.filter(|_: &TokenStream| kept.is_none());
        let (binding, value): (TokenStream, TokenStream) = if let Some(kept) = kept {
            let value: TokenStream =
                quote_spanned!(of_value=> #lithia::__private::EmitsValue.__lithia_value(#token, #kept));
            (TokenStream::new(), value)
        } else {
            let written_as: TokenStream = match ungroup_all(written) {
                Expr::Path(_) => quote_spanned!(of_value=> WrittenAsName),
                _ => quote_spanned!(of_value=> WrittenAsExpression),
            };
            let held: TokenStream = held_by(token, known, of_value);
            let value: TokenStream = quote_spanned! {of_value=>
                (&&&&&#lithia::__private::EmittedCandidate(
                    &__lithia_written, #lithia::__private::#written_as, #held
                )).__lithia_kind().__lithia_value(#token, __lithia_written)
            };
            let probes: TokenStream = {
                let lithia: TokenStream = crate::krate::lithia();
                quote! {
                    #[allow(unused_imports)]
                    use #lithia::__private::{
                        EmittedViaAwait as _, EmittedViaCall as _, EmittedViaCallAwait as _, EmittedViaSameType as _,
                        EmittedViaValue as _,
                    };
                }
            };
            (quote!(let __lithia_written = #written; #probes), value)
        };
        let awaits: Ident = emit_awaits(self.awaits.len());
        self.awaits.push(token.clone());
        let (lithia, run): (TokenStream, Ident) = (crate::krate::lithia_at(at), run_token());
        let (inputs, emit): (TokenStream, TokenStream) = match inputs {
            None => (TokenStream::new(), quote_spanned!(at=> #lithia::__private::emit_value(#run, __lithia_value))),
            Some(inputs) => (
                quote!(let __lithia_made_of = #inputs;),
                quote_spanned!(at=> #lithia::__private::emit_value_made_of(#run, __lithia_value, __lithia_made_of)),
            ),
        };
        quote!({
            #inputs
            #binding
            let __lithia_value = #value;
            #awaits.__lithia_said_by(&__lithia_value);
            #emit;
        })
    }

    /// Lowers the emits in `expr`, which is none itself; an async block without `move` is given what they need.
    fn lower_within(&mut self, expr: &mut Expr) {
        let emitted_before: usize = self.awaits.len();
        syn::visit_mut::visit_expr_mut(self, expr);
        if let Expr::Async(block) = expr
            && block.capture.is_none()
            && self.awaits.len() > emitted_before
        {
            *expr = self.owning_its_emits(block, emitted_before);
        }
    }

    /// `block`, an async block without `move`, given by value what its emits, those from `first_emit` on, need: a load
    /// outlives the body that hands it over. What the user's own code names is borrowed as written (spec §3.6).
    fn owning_its_emits(&self, block: &syn::ExprAsync, first_emit: usize) -> Expr {
        let lithia: TokenStream = crate::krate::lithia();
        let written_through: BTreeSet<&Ident> = self.awaits[first_emit..].iter().collect();
        let needed: Vec<Ident> = iter::once(run_token())
            .chain(written_through.into_iter().cloned())
            .chain((first_emit..self.awaits.len()).map(emit_awaits))
            .collect();
        let mut block: syn::ExprAsync = block.clone();
        block.block.stmts.insert(0, syn::parse_quote!(let (#(#needed),*) = __lithia_needed.__lithia_take();));
        syn::parse_quote!({
            let __lithia_needed = #lithia::__private::NeededByEmits((#(#needed),*));
            #block
        })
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

    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        let Some(lit) = as_emit(expr) else {
            return self.lower_within(expr);
        };
        let mut lit: syn::ExprStruct = lit.clone();
        if let Some(rest) = &lit.rest {
            combine(
                &mut self.errors,
                syn::Error::new_spanned(rest, "`emit` names the outputs it writes; it takes no `..`"),
            );
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut emits: Vec<TokenStream> = Vec::new();
        let first_part: Option<usize> = self.loads.as_mut().and_then(LoadInputs::enter_emit);
        for (index, field) in lit.fields.iter_mut().enumerate() {
            // As it is written, before the emits in it are lowered.
            let inputs: Option<TokenStream> = self
                .loads
                .as_mut()
                .map(|loads: &mut LoadInputs| loads.made_of(&field.expr, first_part.map(|first: usize| first + index)));
            self.lower_within(&mut field.expr);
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
            emits.push(self.emit_of(&token, &field.expr, inputs, name.span()));
        }
        // One write a name, in the order written (spec §3.6).
        *expr = syn::parse_quote!({ #(#emits)* });
    }

    fn visit_expr_async_mut(&mut self, block: &mut syn::ExprAsync) {
        // It runs once the node exists, as the load it gives: what it emits is that load's.
        let loads: Option<LoadInputs> = self.loads.take();
        syn::visit_mut::visit_expr_async_mut(self, block);
        self.loads = loads;
    }

    fn visit_expr_closure_mut(&mut self, closure: &mut syn::ExprClosure) {
        let owns: bool = closure.capture.is_some();
        let within: Option<bool> = self.loads.as_mut().map(|loads: &mut LoadInputs| loads.enter_closure(owns));
        syn::visit_mut::visit_expr_closure_mut(self, closure);
        if let (Some(loads), Some(within)) = (&mut self.loads, within) {
            loads.leave_closure(within);
        }
    }
}

/// Whether `expr` is a literal or its like, neither a function nor a future (spec §3.1).
fn is_a_literal(expr: &Expr) -> bool {
    matches!(expr, Expr::Lit(_) | Expr::Tuple(_) | Expr::Array(_) | Expr::Struct(_) | Expr::Range(_) | Expr::Repeat(_))
}

/// Notes, wherever a keyed node's block returns a value, what that value is made of, as the emit of it would (spec §4.7).
struct NotesReturned<'a>(&'a mut LoadInputs);

impl NotesReturned<'_> {
    /// Has `block` note it at its tail and at each `return`.
    fn note_in(block: &mut syn::Block, loads: &mut LoadInputs) {
        let mut notes: NotesReturned<'_> = NotesReturned(loads);
        for (statement, stmt) in block.stmts.iter_mut().enumerate() {
            notes.0.enter(statement);
            notes.visit_stmt_mut(stmt);
        }
        if let Some(syn::Stmt::Macro(tail)) = block.stmts.last()
            && tail.semi_token.is_none()
        {
            let tail: syn::ExprMacro = syn::ExprMacro { attrs: tail.attrs.clone(), mac: tail.mac.clone() };
            block.stmts.pop();
            block.stmts.push(syn::Stmt::Expr(Expr::Macro(tail), None));
        }
        let Some(syn::Stmt::Expr(tail, None)) = block.stmts.last_mut() else { return };
        // An `emit` notes its own, and a loop returns nothing.
        if as_emit(tail).is_none() && !matches!(tail, Expr::ForLoop(_) | Expr::While(_) | Expr::Return(_)) {
            notes.note(tail);
        }
    }

    fn note(&mut self, returned: &mut Expr) {
        if is_a_literal(ungroup_all(returned)) {
            return;
        }
        let (lithia, inputs): (TokenStream, TokenStream) = (crate::krate::lithia(), self.0.made_of(returned, None));
        let noted: syn::Stmt = syn::parse_quote!(#lithia::__private::returned_value_made_of(#inputs););
        // Not read again as a statement, which `match x { … } + 2` would end at its `}`.
        let value: syn::Stmt = syn::Stmt::Expr(returned.clone(), None);
        let block: syn::Block = syn::Block { brace_token: syn::token::Brace::default(), stmts: vec![noted, value] };
        *returned = Expr::Block(syn::ExprBlock { attrs: Vec::new(), label: None, block });
    }
}

impl VisitMut for NotesReturned<'_> {
    fn visit_expr_return_mut(&mut self, exit: &mut syn::ExprReturn) {
        if let Some(returned) = exit.expr.as_deref_mut() {
            syn::visit_mut::visit_expr_mut(self, returned);
            self.note(returned);
        }
    }

    // What these return is their own.
    fn visit_expr_closure_mut(&mut self, _: &mut syn::ExprClosure) {}

    fn visit_expr_async_mut(&mut self, _: &mut syn::ExprAsync) {}

    fn visit_item_mut(&mut self, _: &mut syn::Item) {}
}

/// Finds the emits in a body or a value: the first one's `emit`, and what they name, outputs and `node`, the node's own
/// value.
#[derive(Default)]
pub(super) struct EmitScan {
    pub(super) first: Option<syn::Path>,
    pub(super) names: HashSet<String>,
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

    /// Whether any emits `node`, the node's own value.
    pub(super) fn node(&self) -> bool {
        self.names.contains("node")
    }
}

/// Refuses each of `outputs` that nothing written at the `node!` gives a type: it writes none, has no option that takes a
/// value of it, and `body` never emits it (spec §3.7, §4.6).
pub(super) fn refuse_untyped(outputs: &[OutputSpec], body: &EmitScan) -> syn::Result<()> {
    let mut errors: Option<syn::Error> = None;
    for output in outputs {
        let name: String = output.name.unraw().to_string();
        let typed: bool =
            output.ty.is_some() || [&output.init, &output.equals, &output.disposed].into_iter().any(Option::is_some);
        if !typed && !body.names.contains(&name) {
            combine(&mut errors, syn::Error::new_spanned(&output.name, diagnostics::untyped_output(&name)));
        }
    }
    errors.map_or(Ok(()), Err)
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
            self.names.extend(lit.fields.iter().filter_map(|field: &syn::FieldValue| match &field.member {
                syn::Member::Named(name) => Some(name.unraw().to_string()),
                syn::Member::Unnamed(_) => None,
            }));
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

/// Binds the policies of a node's outputs, which their declarations and a lookup by key read.
pub(super) fn output_policies(outputs: &[OutputSpec]) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let policies = outputs.iter().map(|output: &OutputSpec| -> TokenStream {
        let given: [(&str, &Option<Expr>); 2] = [("resilience", &output.resilience), ("disposed", &output.disposed)];
        let defaults: TokenStream = quote!(#lithia::__private::Policies::new());
        given.into_iter().fold(defaults, |policies: TokenStream, (name, value): (&str, &Option<Expr>)| match value {
            Some(value) => with_policy(&policies, &format_ident!("{name}"), value),
            None => policies,
        })
    });
    quote!(let __lithia_output_policies = [#(#policies),*];)
}

/// When the body that feeds a node's outputs first runs, which decides what each output starts with.
enum FirstRun<'a> {
    /// Once the node is made: an output starts with its `init` or its type's default.
    Later,
    /// In the call that makes the node: one that `on_every_path` names is there by then, unless its chroma here says that
    /// a value of it is awaited.
    InTheCall { on_every_path: &'a HashSet<String>, chromas: &'a [TokenStream] },
}

/// The outputs' declarations, after the body's emits have fixed their types; `()` for a node without any.
pub(super) fn declarations(outputs: &[OutputSpec]) -> TokenStream {
    listed(&declared(outputs, &FirstRun::Later))
}

/// The declarations a creation call takes: `()` for a node without outputs.
fn listed(decls: &[TokenStream]) -> TokenStream {
    if decls.is_empty() { quote!(()) } else { quote!([#(#decls),*]) }
}

/// Each output's declaration, for a body whose first run is `first_run`.
fn declared(outputs: &[OutputSpec], first_run: &FirstRun<'_>) -> Vec<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    outputs
        .iter()
        .enumerate()
        .map(|(index, output): (usize, &OutputSpec)| -> TokenStream {
            let token: Ident = out_token(index);
            let name: &Ident = &output.name;
            let init: Option<TokenStream> =
                output.init.as_ref().map(|init: &Expr| typed_value(output.ty.as_ref(), init));
            let init: TokenStream = match first_run {
                FirstRun::InTheCall { on_every_path, chromas } if on_every_path.contains(&name.unraw().to_string()) => {
                    let chroma: &TokenStream = &chromas[index];
                    match (init, &output.init) {
                        (Some(init), Some(written)) => {
                            let init: TokenStream = given_init(chroma, true, &init, written);
                            quote!(::core::option::Option::Some(#init))
                        }
                        _ => quote!(#chroma.__lithia_output_init(#token)),
                    }
                }
                _ => {
                    let init: TokenStream = init.unwrap_or_else(|| {
                        let lithia: TokenStream = crate::krate::lithia_at(name.span());
                        quote_spanned!(name.span()=> <_ as #lithia::__private::OutputDefault>::__lithia_output_init())
                    });
                    quote_spanned!(name.span()=> ::core::option::Option::Some(#init))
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
            quote! {
                #lithia::__private::output_decl(
                    &__LITHIA_OUTPUT_SITES[#index],
                    #token,
                    #init,
                    #lithia::__private::Options::new(__lithia_output_policies[#index]) #equals,
                    #implicit,
                )
            }
        })
        .collect()
}

/// The value `init`, `written` for the node or an output whose emits have the `chroma`: refused where one of them is
/// surely there as the body has run, which is `always_emitted` or as `__lithia_end` says (spec §3.2, §3.7 rule 5).
fn given_init(chroma: &TokenStream, always_emitted: bool, init: &TokenStream, written: &Expr) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let end: TokenStream = match always_emitted {
        true => quote!(#lithia::__private::EndsWithItem),
        false => quote!(__lithia_end),
    };
    // An error points at what this span has, the chroma for one that is refused.
    let at: Span = syn::spanned::Spanned::span(written);
    let chroma: TokenStream = chroma
        .clone()
        .into_iter()
        .map(|mut token: TokenTree| -> TokenTree {
            token.set_span(at);
            token
        })
        .collect();
    quote_spanned!(at=> #lithia::__private::given_init(#chroma, #end, #init))
}

/// The sub-graph of `__lithia_host`, whose sub-nodes `names`, of visibility `vis`, hold `values`: a struct
/// local to the call, or the named type `types!()` defines (spec §3.7, §4.3).
pub(super) fn sub_graph_of(
    vis: &[&Visibility],
    names: &[&Ident],
    values: &[TokenStream],
    target: &SubGraphTarget,
) -> TokenStream {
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
            fn __lithia_each_node(&self, each: &mut dyn ::core::ops::FnMut(#lithia::__private::NodeHandle)) {
                #(#lithia::Readable::__lithia_each_node(&self.#names, each);)*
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
            fn __lithia_held_stamp(&self) -> #lithia::__private::HeldStamp {
                <#lithia::__private::HeldStamp as ::core::default::Default>::default()
                    #(.max(#lithia::__private::Identified::__lithia_held_stamp(&self.#names)))*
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

/// Expands a source node whose block feeds outputs or emits its node's value, keyed or not: the block runs in the call
/// that makes the node, and each value it hands over is awaited in a task (spec §3.1, §3.6, §3.7 rule 4, §4.7).
pub(super) fn expand_source_host(
    outputs: &[OutputSpec],
    block: &syn::Block,
    site: &TokenStream,
    own: OwnValue<'_>,
    chains: &OptionChains,
    key: Option<&KeyArg>,
    target: &SubGraphTarget,
) -> syn::Result<TokenStream> {
    let lithia: TokenStream = crate::krate::lithia();
    // No body yields, as the derived and async forms check too (spec §4.6).
    refuse_yield(|scan: &mut YieldScan| scan.visit_block(block))?;
    let scan: EmitScan = EmitScan::of_block(block);
    let mut body: syn::Block = block.clone();
    let options: &TokenStream = &chains.creation;
    let written: Vec<syn::Stmt> = body.stmts.clone();
    let never: HashSet<String> = never_pending(&written);
    let no_node: Option<&'static str> = target.is_named().then(|| diagnostics::emit_of_a_unit_host(true));
    let mut loads: Option<LoadInputs> = key.map(|_: &KeyArg| LoadInputs::of_block(block));
    if let Some(loads) = &mut loads
        && !target.unit_host()
    {
        NotesReturned::note_in(&mut body, loads);
    }
    let mut lower: LowerEmit<'_> = LowerEmit::new(outputs, own.holds.is_some(), no_node, loads);
    lower.lower_block(&mut body);
    let awaits: Vec<Ident> = lower.awaits;
    if let Some(errors) = lower.errors {
        return Err(errors);
    }
    if scan.first.is_some() {
        bind_run(&mut body.stmts);
    }
    if target.unit_host() {
        unit_tail(&mut body.stmts);
    }
    let stmts: &[syn::Stmt] = &body.stmts;
    let out: Ident = node_token();
    let end: TokenStream = match scan.node() {
        true => returned_value_end(&written, &quote!(__lithia_returned.__lithia_target(&__lithia_body, #out))),
        // What it returns is its node's value (spec §3.6).
        false => quote!(#lithia::__private::EndsWithItem),
    };
    let always_emitted: bool = never.contains("node") || !scan.node();
    let returned: TokenStream = quote!(__lithia_returned);
    let start: TokenStream = {
        // The node's own value alone decides what it starts with.
        let own_chroma: TokenStream = chroma_of(awaits_for(&awaits, &out), returned.clone());
        match own.init {
            Some(init) => {
                let init: TokenStream = given_init(&own_chroma, always_emitted, &init.to_token_stream(), init);
                quote!(::core::option::Option::Some(#init))
            }
            None => {
                let start: TokenStream = start(always_emitted);
                quote!(#own_chroma.__lithia_start(#out, || #start))
            }
        }
    };
    let (marks, chroma): (TokenStream, TokenStream) =
        (awaits_tokens(awaits.len()), chroma_of(0..awaits.len(), returned));
    let returned: TokenStream = returned_kind(own.holds.is_some());
    let chromas: Vec<TokenStream> = (0..outputs.len())
        .map(|index: usize| chroma_of(awaits_for(&awaits, &out_token(index)), quote!(#lithia::__private::NothingMore)))
        .collect();
    let decls: TokenStream =
        listed(&declared(outputs, &FirstRun::InTheCall { on_every_path: &never, chromas: &chromas }));
    let own: TokenStream = own_token(None, own.holds);
    let has_outputs: bool = !outputs.is_empty();
    // A named type's source host-node holds `()`, which its body's value must be (spec §4.3).
    let unit: TokenStream = if target.is_named() { quote!(-> ()) } else { TokenStream::new() };
    let create: TokenStream = quote! {
        #own
        #marks
        let __lithia_body = || #unit { #(#stmts)* };
        let __lithia_returned = #returned;
        let __lithia_chroma = #chroma;
        let __lithia_end = #end;
        let __lithia_start = #start;
        // Bound first, so that a handle of another type is told of as one, not as an argument of this call.
        let __lithia_made = #lithia::__private::source(
            &__LITHIA_SITE,
            &#lithia::__private::Captured::default(),
            __lithia_start,
            #lithia::__private::BlockInTheCall(
                __lithia_chroma,
                __lithia_returned.__lithia_ending_once(__lithia_body, __lithia_end, #out),
            ),
            #options,
            #decls,
        );
        __lithia_made
    };
    let creation: Creation<'_> = Creation {
        site,
        dependencies: TokenStream::new(),
        // Each emit compares what it gives for itself.
        detectors: detectors(&[], false, &HashSet::new()),
        body: RunsBody::InTheCall,
        outputs: has_outputs.then_some(outputs),
        create,
    };
    Ok(creation.expand(key, chains, target))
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
