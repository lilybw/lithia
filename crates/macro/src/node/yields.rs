// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Generator bodies: finding and lowering `yield` (spec §4.6), and how a body's future is typed.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::visit::Visit;
use syn::visit_mut::VisitMut;
use syn::{Expr, ExprAsync, ExprClosure, Ident};

use lithia_parsing::{is_node_macro, node_call_at};

use super::combine;

/// Finds `yield` in a body: direct ones make a generator, nested ones are errors (spec §4.6).
#[derive(Default)]
pub(super) struct YieldScan {
    pub(super) depth: usize,
    pub(super) direct: bool,
    pub(super) nested: Option<Span>,
    /// A `yield` inside a macro call, which the expansion cannot see to lower.
    pub(super) in_macro: Option<Span>,
}

impl<'ast> Visit<'ast> for YieldScan {
    fn visit_expr_yield(&mut self, node: &'ast syn::ExprYield) {
        if self.depth == 0 {
            self.direct = true;
        } else if self.nested.is_none() {
            self.nested = Some(node.yield_token.span);
        }
        syn::visit::visit_expr_yield(self, node);
    }

    fn visit_expr_closure(&mut self, node: &'ast ExprClosure) {
        self.depth += 1;
        syn::visit::visit_expr_closure(self, node);
        self.depth -= 1;
    }

    fn visit_expr_async(&mut self, node: &'ast ExprAsync) {
        self.depth += 1;
        syn::visit::visit_expr_async(self, node);
        self.depth -= 1;
    }

    fn visit_item(&mut self, node: &'ast syn::Item) {
        self.depth += 1;
        syn::visit::visit_item(self, node);
        self.depth -= 1;
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        // A nested `node!`'s yields are its own.
        if !is_node_macro(&node.path) && self.in_macro.is_none() {
            self.in_macro = yield_in(node.tokens.clone());
        }
    }
}

/// The first `yield` in a macro's tokens, outside any `node!` call in them.
fn yield_in(tokens: TokenStream) -> Option<Span> {
    let trees: Vec<proc_macro2::TokenTree> = tokens.into_iter().collect();
    let mut index: usize = 0;
    while index < trees.len() {
        if let Some(end) = node_call_at(&trees, index) {
            index = end;
            continue;
        }
        match &trees[index] {
            proc_macro2::TokenTree::Ident(ident) if ident == "yield" => return Some(ident.span()),
            proc_macro2::TokenTree::Group(group) => {
                if let Some(span) = yield_in(group.stream()) {
                    return Some(span);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Whether a body yields directly; a `yield` nested in a closure, async block or item is an error.
pub(super) fn scan_yields(visit: impl FnOnce(&mut YieldScan)) -> syn::Result<bool> {
    let mut scan: YieldScan = YieldScan::default();
    visit(&mut scan);
    let mut errors: Option<syn::Error> = None;
    if let Some(span) = scan.nested {
        let message: &str = "`yield` publishes the enclosing node! body's items and only works directly in that body";
        combine(&mut errors, syn::Error::new(span, message));
    }
    if let Some(span) = scan.in_macro {
        let message: &str = "node! cannot see a `yield` inside a macro call such as `select!`; \
                             yield what the macro returns, after it";
        combine(&mut errors, syn::Error::new(span, message));
    }
    match errors {
        Some(errors) => Err(errors),
        None => Ok(scan.direct),
    }
}

/// Rewrites each direct `yield x` into `__lithia_y.item(x).await` (spec §16).
pub(super) struct LowerYield;

impl VisitMut for LowerYield {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if let Expr::Yield(yielded) = expr {
            let span: Span = yielded.yield_token.span;
            let value: TokenStream = match &yielded.expr {
                Some(value) => value.to_token_stream(),
                None => quote!(()),
            };
            let item: Ident = Ident::new("item", span);
            *expr = syn::parse_quote_spanned!(span=> __lithia_y.#item(#value).await);
            return;
        }
        if matches!(expr, Expr::Closure(_) | Expr::Async(_)) {
            return;
        }
        syn::visit_mut::visit_expr_mut(self, expr);
    }

    fn visit_item_mut(&mut self, _item: &mut syn::Item) {}
}

/// The statements of a body: a block's own, or the expression alone.
pub(super) fn body_stmts(body: &Expr) -> Vec<syn::Stmt> {
    match body {
        Expr::Block(block) if block.attrs.is_empty() && block.label.is_none() => block.block.stmts.clone(),
        other => vec![syn::Stmt::Expr(other.clone(), None)],
    }
}

/// Wraps a body's future so its output is `ty`, when one is known.
pub(super) fn typed_future(ty: Option<TokenStream>, future: TokenStream) -> TokenStream {
    match ty {
        Some(ty) => quote!(::lithia::__private::output::<#ty, _>(#future)),
        None => future,
    }
}

#[cfg(test)]
mod tests {
    use syn::Expr;
    use syn::visit::Visit;

    use super::{YieldScan, scan_yields};

    /// Bodies, and what the yield scan says of each: `Some(direct)`, or `None` where it refuses one (spec §4.6).
    const YIELDS: &[(&str, &str, Option<bool>)] = &[
        ("direct", "{ yield 1; }", Some(true)),
        ("none", "{ println!(\"{}\", 1); }", Some(false)),
        ("after format!", "{ let s = format!(\"{}\", x); yield 2; }", Some(true)),
        ("in a labelled loop", "{ 'a: loop { yield 1; break 'a; } }", Some(true)),
        ("in matches!'s branch", "{ if matches!(x, Some(_)) { yield 1; } }", Some(true)),
        ("in a closure", "{ let f = || { yield 1; }; }", None),
        ("in an async block", "{ let g = async { yield 1 }; }", None),
        ("in select!", "{ tokio::select! { v = rx.recv() => yield v } }", None),
        ("in matches!", "{ matches!(yield 1, ()); }", None),
        ("in a nested node!", "{ let n = node!(|a| -> u32 { yield *a.get(); }); }", Some(false)),
        ("in lithia::node!", "{ let n = ::lithia::node!(|a| -> u32 { yield *a.get(); }); }", Some(false)),
        (
            "in a node! inside select!",
            "{ tokio::select! { _ = t => { node!(|a| -> u8 { yield 1; }); } } }",
            Some(false),
        ),
        ("in another crate's node!", "{ let n = other::node!(yield 1); }", None),
        ("in another crate's node! inside select!", "{ tokio::select! { _ = t => { other::node!(yield 1); } } }", None),
    ];

    #[test]
    fn yields_are_found_directly_and_refused_elsewhere() {
        let failed: Vec<String> = YIELDS
            .iter()
            .filter_map(|(name, body, expected): &(&str, &str, Option<bool>)| {
                let body: Expr = syn::parse_str(body).expect("the body parses");
                let got: Option<bool> = scan_yields(|scan: &mut YieldScan| scan.visit_expr(&body)).ok();
                (got != *expected).then(|| format!("{name}: got {got:?}, expected {expected:?}"))
            })
            .collect();
        assert!(failed.is_empty(), "the yield scan is wrong for:\n{}", failed.join("\n"));
    }
}
