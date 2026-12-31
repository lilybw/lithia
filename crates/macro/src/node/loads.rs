// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What the expression of each load of a keyed block names of what the block captures, by which the load goes on or
//! starts again as the block reruns (spec §4.7).

use std::collections::{BTreeSet, HashMap};

use proc_macro2::{Ident, Literal, TokenStream};
use quote::quote;
use syn::visit::Visit;
use syn::{Block, Expr, Item, Local, LocalInit, Pat, PatIdent, Stmt};

use lithia_parsing::syntax::ExitScan;

use super::reads::assigns;
use crate::captures::CaptureAnalyzer;

/// What a block captures, by index, that something in it stands for; None where that can't be told.
type NamedCaptures = Option<BTreeSet<usize>>;

/// The names of a block that its loads may name: those it captures, and those it binds.
pub(super) struct LoadNames<'a> {
    /// What the block captures, in the order it is compared in, `self` last.
    captured: Vec<String>,
    /// The names that the block binds or changes: only what a plain `let name = value;` binds can be told.
    locals: HashMap<String, NamedCaptures>,
    /// Whether the block has a `macro_rules!`, a use of which hides what it names.
    has_own_macro: bool,
    /// The one expression whose value the block returns, if there is one.
    pub(super) returned: Option<&'a Expr>,
}

impl<'a> LoadNames<'a> {
    pub(super) fn of(block: &'a Block, captured: &[Ident]) -> LoadNames<'a> {
        let mut exits: ExitScan = ExitScan::statement();
        exits.visit_block(block);
        let returned: Option<&Expr> = match block.stmts.last() {
            Some(Stmt::Expr(last, None)) if !exits.found => Some(last),
            _ => None,
        };
        let captured: Vec<String> = captured.iter().map(Ident::to_string).chain(["self".to_string()]).collect();
        let mut names: LoadNames<'_> = LoadNames { captured, locals: HashMap::new(), has_own_macro: false, returned };
        names.visit_block(block);
        names
    }

    /// The `LoadExpression` of `written`, the expression at `place` among the block's.
    pub(super) fn expression(&self, place: usize, written: Option<&Expr>) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let place: Literal = Literal::usize_unsuffixed(place);
        let named: NamedCaptures =
            written.filter(|_: &&Expr| !self.has_own_macro).and_then(|e: &Expr| self.named_by(e));
        let named: TokenStream =
            match named.map(|named: BTreeSet<usize>| named.into_iter().map(Literal::usize_unsuffixed)) {
                Some(named) => quote!(::core::option::Option::Some(&[#(#named),*])),
                None => quote!(::core::option::Option::None),
            };
        quote!(#lithia::__private::LoadExpression { place: #place, named: #named })
    }

    /// The captures that `written` names, itself or through the block's own names.
    fn named_by(&self, written: &Expr) -> NamedCaptures {
        let free: CaptureAnalyzer = analysed(written);
        let mut named: BTreeSet<usize> = BTreeSet::new();
        for name in names_in(&free).chain(free.called.iter().map(Ident::to_string)) {
            let captured: Option<usize> = self.captured.iter().position(|captured: &String| *captured == name);
            match self.locals.get(&name) {
                Some(stands_for) => named.extend(stands_for.as_ref()?),
                // Bound where the analysis can't see it, as by a macro that is a statement.
                None if captured.is_none() && free.found.iter().any(|found: &Ident| *found == name) => return None,
                None => {}
            }
            named.extend(captured);
        }
        (!free.read_as_tokens).then_some(named)
    }

    /// Notes that the block changes what `target` names.
    fn changes(&mut self, target: &Expr) {
        self.locals.extend(names_in(&analysed(target)).map(|name: String| (name, None)));
    }
}

fn analysed(expr: &Expr) -> CaptureAnalyzer {
    let mut free: CaptureAnalyzer = CaptureAnalyzer::new();
    free.expr(expr);
    free
}

/// The names of values that the analysis found, `self` included.
fn names_in(free: &CaptureAnalyzer) -> impl Iterator<Item = String> {
    free.found.iter().map(Ident::to_string).chain(free.uses_self.then(|| "self".to_string()))
}

impl<'a> Visit<'a> for LoadNames<'a> {
    fn visit_local(&mut self, local: &'a Local) {
        let pat: &Pat = match &local.pat {
            Pat::Type(typed) => &typed.pat,
            pat => pat,
        };
        let (
            Pat::Ident(PatIdent { ident, by_ref: None, mutability: None, subpat: None, .. }),
            Some(LocalInit { expr, diverge: None, .. }),
        ) = (pat, &local.init)
        else {
            return syn::visit::visit_local(self, local);
        };
        self.visit_expr(expr);
        let named: NamedCaptures = self.named_by(expr);
        let before: NamedCaptures = self.locals.remove(&ident.to_string()).unwrap_or_else(|| Some(BTreeSet::new()));
        let stands_for: NamedCaptures = before.zip(named).map(|(a, b): (BTreeSet<usize>, BTreeSet<usize>)| &a | &b);
        self.locals.insert(ident.to_string(), stands_for);
    }

    /// A method called as a statement, `query.page(page);`, is called to change what it is called on.
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Expr(Expr::MethodCall(call), Some(_)) = stmt {
            self.changes(&call.receiver);
        }
        syn::visit::visit_stmt(self, stmt);
    }

    fn visit_pat_ident(&mut self, bound: &'a PatIdent) {
        self.locals.insert(bound.ident.to_string(), None);
        syn::visit::visit_pat_ident(self, bound);
    }

    fn visit_item(&mut self, item: &'a Item) {
        self.has_own_macro |= matches!(item, Item::Macro(_));
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Assign(assign) => self.changes(&assign.left),
            Expr::Reference(reference) if reference.mutability.is_some() => self.changes(&reference.expr),
            Expr::Binary(binary) if assigns(&binary.op) => self.changes(&binary.left),
            _ => {}
        }
        syn::visit::visit_expr(self, expr);
    }
}
