// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A `yield` in a body, which node! refuses wherever it stands: directly, in a closure, an async block, an item or a
//! macro call ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::visit::Visit;

use crate::diagnostics;
use crate::macros::{is_node_macro, node_call_at};

/// Finds the first `yield` in a body, outside the `node!` calls it holds
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
#[derive(Default)]
pub struct YieldScan {
    first: Option<Span>,
}

impl<'ast> Visit<'ast> for YieldScan {
    fn visit_expr_yield(&mut self, node: &'ast syn::ExprYield) {
        self.first = self.first.or(Some(node.yield_token.span));
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        // A nested `node!` refuses its own.
        if !is_node_macro(&node.path) && self.first.is_none() {
            self.first = yield_in(node.tokens.clone());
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

/// Refuses a body that holds a `yield`, at the first one
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn refuse_yield(visit: impl FnOnce(&mut YieldScan)) -> syn::Result<()> {
    let mut scan: YieldScan = YieldScan::default();
    visit(&mut scan);
    match scan.first {
        Some(span) => Err(syn::Error::new(span, diagnostics::YIELD_NOT_SUPPORTED)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use syn::Expr;
    use syn::visit::Visit;

    use super::{YieldScan, refuse_yield};

    /// Bodies, and whether the scan refuses each (spec §4.6).
    const YIELDS: &[(&str, &str, bool)] = &[
        ("direct", "{ yield 1; }", true),
        ("none", "{ println!(\"{}\", 1); }", false),
        ("after format!", "{ let s = format!(\"{}\", x); yield 2; }", true),
        ("in a labelled loop", "{ 'a: loop { yield 1; break 'a; } }", true),
        ("in matches!'s branch", "{ if matches!(x, Some(_)) { yield 1; } }", true),
        ("in a closure", "{ let f = || { yield 1; }; }", true),
        ("in an async block", "{ let g = async { yield 1 }; }", true),
        ("in an item", "{ fn f() { yield 1; } }", true),
        ("in select!", "{ tokio::select! { v = rx.recv() => yield v } }", true),
        ("in matches!", "{ matches!(yield 1, ()); }", true),
        ("in a nested node!", "{ let n = node!(|a| -> u32 { yield *a.get(); }); }", false),
        ("in lithia::node!", "{ let n = ::lithia::node!(|a| -> u32 { yield *a.get(); }); }", false),
        ("in a node! inside select!", "{ tokio::select! { _ = t => { node!(|a| -> u8 { yield 1; }); } } }", false),
        ("in another crate's node!", "{ let n = other::node!(yield 1); }", true),
        ("in another crate's node! inside select!", "{ tokio::select! { _ = t => { other::node!(yield 1); } } }", true),
    ];

    #[test]
    fn a_yield_is_refused_wherever_it_stands_but_in_a_nested_node() {
        let failed: Vec<String> = YIELDS
            .iter()
            .filter_map(|(name, body, expected): &(&str, &str, bool)| {
                let body: Expr = syn::parse_str(body).expect("the body parses");
                let got: bool = refuse_yield(|scan: &mut YieldScan| scan.visit_expr(&body)).is_err();
                (got != *expected).then(|| format!("{name}: refused {got}, expected {expected}"))
            })
            .collect();
        assert!(failed.is_empty(), "the yield scan is wrong for:\n{}", failed.join("\n"));
    }
}
