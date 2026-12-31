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
use crate::captures::{CaptureAnalyzer, FieldPath};

/// What a block captures, by index, that something in it stands for; None where that can't be told.
type NamedCaptures = Option<BTreeSet<usize>>;

/// The names of a block that its loads may name: those it captures, and those it binds.
pub(super) struct LoadNames<'a> {
    /// What the block captures, as it is compared: each a name, or a field path of one.
    captured: &'a [(FieldPath, bool)],
    /// The names and field paths that the block binds or changes: only what a plain `let name = value;` binds can be told.
    locals: HashMap<FieldPath, NamedCaptures>,
    /// Whether the block has a `macro_rules!`, a use of which hides what it names.
    has_own_macro: bool,
    /// The one expression whose value the block returns, if there is one.
    pub(super) returned: Option<&'a Expr>,
}

impl<'a> LoadNames<'a> {
    pub(super) fn of(block: &'a Block, captured: &'a [(FieldPath, bool)]) -> LoadNames<'a> {
        let mut exits: ExitScan = ExitScan::statement();
        exits.visit_block(block);
        let returned: Option<&Expr> = match block.stmts.last() {
            Some(Stmt::Expr(last, None)) if !exits.found => Some(last),
            _ => None,
        };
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
        for path in paths_in(&free).chain(free.called.iter().map(|name: &Ident| vec![name.clone()])) {
            // By itself, or whole, as a name used in any other way too is compared.
            let is_it = |(captured, _): &(FieldPath, bool)| *captured == path || *captured == path[..1];
            let captured: Option<usize> = self.captured.iter().position(is_it);
            // A field stands for what its struct does, and a struct for what its fields do.
            let is_part = |(local, _): &(&FieldPath, &NamedCaptures)| {
                local.iter().zip(&path).all(|(a, b): (&Ident, &Ident)| a == b)
            };
            let locals: Vec<&NamedCaptures> = self
                .locals
                .iter()
                .filter(is_part)
                .map(|(_, stands_for): (&FieldPath, &NamedCaptures)| stands_for)
                .collect();
            // Bound where the analysis can't see it, as by a macro that is a statement.
            if captured.is_none() && locals.is_empty() && free.found.contains(&path[0]) {
                return None;
            }
            for stands_for in locals {
                named.extend(stands_for.as_ref()?);
            }
            named.extend(captured);
        }
        (!free.read_as_tokens).then_some(named)
    }

    /// Notes that the block changes what `target` names.
    fn changes(&mut self, target: &Expr) {
        self.locals.extend(paths_in(&analysed(target)).map(|path: FieldPath| (path, None)));
    }
}

fn analysed(expr: &Expr) -> CaptureAnalyzer {
    let mut free: CaptureAnalyzer = CaptureAnalyzer::new();
    free.expr(expr);
    free
}

/// The names of values that the analysis found, `self` included, or their field paths.
fn paths_in(free: &CaptureAnalyzer) -> impl Iterator<Item = FieldPath> {
    free.compared().into_iter().map(|(path, _): (FieldPath, bool)| path)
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
        let before: NamedCaptures = self.locals.remove(&vec![ident.clone()]).unwrap_or_else(|| Some(BTreeSet::new()));
        let stands_for: NamedCaptures = before.zip(named).map(|(a, b): (BTreeSet<usize>, BTreeSet<usize>)| &a | &b);
        self.locals.insert(vec![ident.clone()], stands_for);
    }

    /// A method called as a statement, `query.page(page);`, is called to change what it is called on.
    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Expr(Expr::MethodCall(call), Some(_)) = stmt {
            self.changes(&call.receiver);
        }
        syn::visit::visit_stmt(self, stmt);
    }

    fn visit_pat_ident(&mut self, bound: &'a PatIdent) {
        self.locals.insert(vec![bound.ident.clone()], None);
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
