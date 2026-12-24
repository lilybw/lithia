// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A body that emits its node's own value itself, `emit { node: value }`: the token those emits write through, whose
//! type is the node's, and how its runs end, by what the body returns (spec §3.6).

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, Ident, Stmt, Type};

use lithia_parsing::macros::is_node_macro;
use lithia_parsing::syntax::{never_completes, unparen_all, visit_as_code};

use super::hosted::as_emit;

/// The internal name of the token of a node's own value.
pub(super) fn node_token() -> Ident {
    format_ident!("__lithia_out_node")
}

/// Declares the token of a node's own value before the body that emits it: of the type `host` it is written with, or
/// the typed field's `holds` gives, else of the type its emits fix (spec §3.6, §3.7).
pub(super) fn own_token(host: Option<&Type>, holds: Option<&Expr>) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    let token: Ident = node_token();
    match (host, holds) {
        (Some(ty), _) => quote!(let #token = #lithia::__private::OutputIndex::<#ty>::node();),
        (None, Some(holds)) => quote!(let #token = #lithia::__private::OutputIndex::node_of(#holds);),
        (None, None) => quote!(let #token = #lithia::__private::OutputIndex::node();),
    }
}

/// How the runs of a body with the statements `stmts` end: with nothing where it plainly `returns_nothing`, else by the
/// type `returned` gives beside the node's, an error of which points at the value the body ends with (spec §3.6).
pub(super) fn returned_value_end(stmts: &[Stmt], returned: &TokenStream) -> TokenStream {
    if returns_nothing(stmts) {
        let lithia: TokenStream = crate::krate::lithia();
        return quote!(#lithia::__private::EndsWithNothing);
    }
    let at: Span = Span::mixed_site().located_at(stmts.last().map_or_else(Span::call_site, Spanned::span));
    let lithia: TokenStream = crate::krate::lithia_at(at);
    quote_spanned! {at=> {
        #[allow(unused_imports)]
        use #lithia::__private::{ReturnedValueViaAnotherType as _, ReturnedValueViaItem as _, ReturnedValueViaNothing as _};
        (&&&#returned).__lithia_end()
    }}
}

/// What a source host-node that emits its own value starts with: nothing where its body emits it on every path, else
/// its `init`, or what its runs' end says (spec §3.7 rule 5).
pub(super) fn start(always_emitted: bool, init: Option<&Expr>) -> TokenStream {
    let out: Ident = node_token();
    let lithia: TokenStream = crate::krate::lithia();
    match (init, always_emitted) {
        (Some(init), _) => quote!(#lithia::__private::OwnValueStart::Given(#init)),
        (None, true) => quote!(#lithia::__private::OwnValueStart::EmittedOnEveryPath),
        (None, false) => quote!(__lithia_end.__lithia_start(#out)),
    }
}

/// Whether a body with the statements `stmts` plainly returns `()`, or never completes: it ends in no value, and no
/// `return` of its own gives one. A value whose type alone says so, as a call of a unit function, does not.
pub(super) fn returns_nothing(stmts: &[Stmt]) -> bool {
    let mut returns: ReturnsValue = ReturnsValue(false);
    stmts.iter().for_each(|stmt: &Stmt| returns.visit_stmt(stmt));
    never_completes(stmts) || (!returns.0 && block_is_unit(stmts))
}

/// Whether a block of the statements `stmts` has no value.
fn block_is_unit(stmts: &[Stmt]) -> bool {
    match stmts.last() {
        Some(Stmt::Expr(tail, None)) => is_unit(tail),
        Some(Stmt::Macro(call)) => call.semi_token.is_some(),
        _ => true,
    }
}

/// Whether an expression's value is plainly `()`.
fn is_unit(expr: &Expr) -> bool {
    match unparen_all(expr) {
        emit if as_emit(emit).is_some() => true,
        Expr::If(branch) => match &branch.else_branch {
            Some((_, other)) => block_is_unit(&branch.then_branch.stmts) && is_unit(other),
            None => true,
        },
        Expr::Match(matched) => {
            !matched.arms.is_empty() && matched.arms.iter().all(|arm: &syn::Arm| is_unit(&arm.body))
        }
        Expr::Block(block) if block.label.is_none() => block_is_unit(&block.block.stmts),
        Expr::Tuple(tuple) => tuple.elems.is_empty(),
        Expr::While(_) | Expr::ForLoop(_) | Expr::Assign(_) => true,
        _ => false,
    }
}

/// Finds a `return` with a value in a body, outside the closures, async blocks and items it holds.
struct ReturnsValue(bool);

impl<'ast> Visit<'ast> for ReturnsValue {
    fn visit_expr_return(&mut self, node: &'ast syn::ExprReturn) {
        self.0 |= node.expr.is_some();
        syn::visit::visit_expr_return(self, node);
    }

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    /// A `select!` or a `matches!` that parses is the body's code, as `ExitScan` reads it; any other macro but a `node!`
    /// returns a value where its tokens say `return` before one.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if !visit_as_code(mac, &mut |expr: &Expr| self.visit_expr(expr)) && !is_node_macro(&mac.path) {
            self.0 |= returns_in(mac.tokens.clone());
        }
    }
}

/// Whether tokens hold a `return` with something after it before the next `;` or `,`.
fn returns_in(tokens: TokenStream) -> bool {
    let mut trees: std::iter::Peekable<proc_macro2::token_stream::IntoIter> = tokens.into_iter().peekable();
    while let Some(tree) = trees.next() {
        let found: bool = match tree {
            TokenTree::Ident(word) if word == "return" => match trees.peek() {
                Some(TokenTree::Punct(next)) => !matches!(next.as_char(), ';' | ','),
                next => next.is_some(),
            },
            TokenTree::Group(group) => returns_in(group.stream()),
            _ => false,
        };
        if found {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use syn::Expr;

    use lithia_parsing::syntax::body_stmts;

    use super::returns_nothing;

    /// Bodies, and whether each plainly returns nothing (spec §3.6).
    const BODIES: &[(&str, &str, bool)] = &[
        ("an emit", "{ emit { node: 1 } }", true),
        ("a statement", "{ emit { node: 1 }; }", true),
        ("an empty block", "{}", true),
        ("an `if` without `else`", "{ if c { emit { node: 1 } } }", true),
        ("both branches emit", "{ if c { emit { node: 1 } } else { emit { node: 2 }; } }", true),
        ("one branch has a value", "{ if c { emit { node: 1 }; 2 } else { 3 } }", false),
        ("every arm emits", "{ match n { 0 => emit { node: 1 }, _ => {} } }", true),
        ("an arm has a value", "{ match n { 0 => 1, _ => 2 } }", false),
        ("a loop over a stream", "{ while let Some(x) = s.next().await { emit { node: x } } }", true),
        ("a loop never left", "{ loop { emit { node: s.next().await } } }", true),
        ("a loop left with a value", "{ loop { emit { node: 1 }; break 2 } }", false),
        ("a value", "{ emit { node: 1 }; 2 }", false),
        ("a call, whose type says", "{ emit { node: 1 }; log() }", false),
        ("a macro call, whose type says", "{ emit { node: 1 }; log!() }", false),
        ("a returned value", "{ if c { return 1; } emit { node: 2 }; }", false),
        ("a plain return", "{ if c { return; } emit { node: 2 }; }", true),
        ("a closure's return", "{ let f = || { return 1; }; emit { node: f() }; }", true),
        (
            "a value returned from an arm",
            "{ tokio::select! { v = a => return v, _ = b => {} } emit { node: 2 }; }",
            false,
        ),
        ("a plain return in an arm", "{ tokio::select! { _ = a => { return; } _ = b => {} } emit { node: 2 }; }", true),
        ("a value returned in matches!", "{ if matches!(return 1, _) {} emit { node: 2 }; }", false),
        ("a value returned in an unknown macro", "{ my_macro!(x => return 1); emit { node: 2 }; }", false),
        ("a plain return in an unknown macro", "{ my_macro!(x => { return; }, y => return); emit { node: 2 }; }", true),
        ("a nested node!'s return", "{ let n = node!(|a| { return 1; }); emit { node: 2 }; }", true),
    ];

    #[test]
    fn a_body_plainly_returns_nothing_where_it_ends_in_no_value() {
        let failed: Vec<String> = BODIES
            .iter()
            .filter(|(_, body, expected): &&(&str, &str, bool)| {
                let body: Expr = syn::parse_str(body).expect("the body parses");
                returns_nothing(&body_stmts(&body)) != *expected
            })
            .map(|(name, _, expected): &(&str, &str, bool)| format!("{name}: expected {expected}"))
            .collect();
        assert!(failed.is_empty(), "returns_nothing is wrong for:\n{}", failed.join("\n"));
    }
}
