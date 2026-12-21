// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a body yields: its direct `yield`s make it a generator, and those nested in a closure, an async block, an
//! item or a macro call are refused ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::visit::Visit;
use syn::{ExprAsync, ExprClosure};

use crate::diagnostics;
use crate::macros::{is_node_macro, node_call_at};
use crate::syntax::combine;

/// Finds `yield` in a body: direct ones make a generator, nested ones are errors
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
#[derive(Default)]
pub struct YieldScan {
    depth: usize,
    /// Where the body first yields directly, outside the closures, async blocks and items it holds.
    first: Option<Span>,
    nested: Option<Span>,
    /// A `yield` inside a macro call, which the expansion cannot see to lower.
    in_macro: Option<Span>,
}

impl<'ast> Visit<'ast> for YieldScan {
    fn visit_expr_yield(&mut self, node: &'ast syn::ExprYield) {
        if self.depth == 0 {
            self.first = self.first.or(Some(node.yield_token.span));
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
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut index: usize = 0;
    while index < trees.len() {
        if let Some(end) = node_call_at(&trees, index) {
            index = end;
            continue;
        }
        match &trees[index] {
            TokenTree::Ident(ident) if ident == "yield" => return Some(ident.span()),
            TokenTree::Group(group) => {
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

/// Where a body first yields directly, which makes it a generator, or `None`; a `yield` nested in a closure, an async
/// block, an item or a macro call is an error ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn scan_yields(visit: impl FnOnce(&mut YieldScan)) -> syn::Result<Option<Span>> {
    let mut scan: YieldScan = YieldScan::default();
    visit(&mut scan);
    let mut errors: Option<syn::Error> = None;
    if let Some(span) = scan.nested {
        combine(&mut errors, syn::Error::new(span, diagnostics::NESTED_YIELD));
    }
    if let Some(span) = scan.in_macro {
        combine(&mut errors, syn::Error::new(span, diagnostics::YIELD_IN_MACRO));
    }
    match errors {
        Some(errors) => Err(errors),
        None => Ok(scan.first),
    }
}

#[cfg(test)]
mod tests {
    use proc_macro2::Span;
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
                let got: Option<bool> = scan_yields(|scan: &mut YieldScan| scan.visit_expr(&body))
                    .ok()
                    .map(|first: Option<Span>| first.is_some());
                (got != *expected).then(|| format!("{name}: got {got:?}, expected {expected:?}"))
            })
            .collect();
        assert!(failed.is_empty(), "the yield scan is wrong for:\n{}", failed.join("\n"));
    }
}
