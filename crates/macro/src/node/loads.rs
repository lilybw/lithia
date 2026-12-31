// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What the expression of each load of a keyed block names of what the block captures, by which the load goes on or
//! starts again as the block reruns (spec §4.7).

use std::collections::{BTreeSet, HashMap, HashSet};

use proc_macro2::{Ident, Literal, TokenStream};
use quote::quote;
use syn::visit::Visit;
use syn::{Block, Expr, Item, Local, LocalInit, Pat, PatIdent, Stmt};

use lithia_parsing::syntax::ExitScan;

use super::reads::assigns;
use crate::captures::CaptureAnalyzer;

/// The names of a block that its loads may name: those it captures, and those it binds.
pub(super) struct LoadNames<'a> {
    /// What the block captures, in the order it is compared in; `self` comes after.
    captured: &'a [Ident],
    /// The values that each name bound by a plain `let name = value;` stands for.
    plain: HashMap<String, Vec<&'a Expr>>,
    /// The names bound in any other way, or changed: what they stand for can't be told.
    untold: HashSet<String>,
    /// Whether the block has a `macro_rules!`, a use of which hides what it names.
    has_own_macro: bool,
    /// The one expression whose value the block returns, if there is one.
    pub(super) returned: Option<&'a Expr>,
}

impl<'a> LoadNames<'a> {
    pub(super) fn of(block: &'a Block, captured: &'a [Ident]) -> LoadNames<'a> {
        let mut exits: ExitScan = ExitScan::statement();
        exits.visit_block(block);
        let returned: Option<&Expr> = match block.stmts.last() {
            Some(Stmt::Expr(last, None)) if !exits.found => Some(last),
            _ => None,
        };
        let (plain, untold): (HashMap<String, Vec<&Expr>>, HashSet<String>) = (HashMap::new(), HashSet::new());
        let mut names: LoadNames<'_> = LoadNames { captured, plain, untold, has_own_macro: false, returned };
        names.visit_block(block);
        names
    }

    /// The `LoadExpression` of `written`, the expression at `place` among the block's.
    pub(super) fn expression(&self, place: usize, written: Option<&Expr>) -> TokenStream {
        let lithia: TokenStream = crate::krate::lithia();
        let mut named: BTreeSet<usize> = BTreeSet::new();
        let told: bool = !self.has_own_macro
            && written.is_some_and(|written: &Expr| self.names(written, &mut named, &mut HashSet::new()));
        let (place, named): (Literal, Vec<Literal>) =
            (Literal::usize_unsuffixed(place), named.into_iter().map(Literal::usize_unsuffixed).collect());
        let named: TokenStream = match told {
            true => quote!(::core::option::Option::Some(&[#(#named),*])),
            false => quote!(::core::option::Option::None),
        };
        quote!(#lithia::__private::LoadExpression::new(#place, #named))
    }

    /// Adds what `written` names of the captures to `named`, through the `let`s not `seen` yet; whether all can be told.
    fn names(&self, written: &Expr, named: &mut BTreeSet<usize>, seen: &mut HashSet<String>) -> bool {
        let mut free: CaptureAnalyzer = CaptureAnalyzer::new();
        free.expr(written);
        named.extend(free.uses_self.then_some(self.captured.len()));
        let used = free.found.iter().map(|name: &Ident| (name, false));
        used.chain(free.called.iter().map(|name: &Ident| (name, true))).all(|(name, is_called): (&Ident, bool)| {
            let at: Option<usize> = self.captured.iter().position(|captured: &Ident| captured == name);
            named.extend(at);
            let name: String = name.to_string();
            let values: Option<&Vec<&Expr>> = self.plain.get(&name);
            !self.untold.contains(&name)
                && (is_called || at.is_some() || values.is_some())
                && (!seen.insert(name)
                    || values.into_iter().flatten().all(|value: &&Expr| self.names(value, named, seen)))
        })
    }

    /// Notes that the block changes what `target` names.
    fn changes(&mut self, target: &Expr) {
        let mut free: CaptureAnalyzer = CaptureAnalyzer::new();
        free.expr(target);
        self.untold.extend(free.found.iter().map(Ident::to_string));
    }
}

impl<'a> Visit<'a> for LoadNames<'a> {
    fn visit_local(&mut self, local: &'a Local) {
        let pat: &Pat = match &local.pat {
            Pat::Type(typed) => &typed.pat,
            pat => pat,
        };
        match (pat, &local.init) {
            (
                Pat::Ident(PatIdent { ident, by_ref: None, mutability: None, subpat: None, .. }),
                Some(LocalInit { expr, diverge: None, .. }),
            ) => {
                self.plain.entry(ident.to_string()).or_default().push(expr);
                self.visit_expr(expr);
            }
            _ => syn::visit::visit_local(self, local),
        }
    }

    fn visit_pat_ident(&mut self, bound: &'a PatIdent) {
        self.untold.insert(bound.ident.to_string());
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
