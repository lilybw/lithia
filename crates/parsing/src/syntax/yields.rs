// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A `yield` in a body's own code, which node! refuses; one in a macro call, a closure, an async block or an item
//! the body holds is that code's own ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).

use proc_macro2::Span;
use syn::visit::Visit;
use syn::{ExprAsync, ExprClosure};

use crate::diagnostics;

/// Finds the first `yield` in a body's own code, outside the macro calls, closures, async blocks and items it holds
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
#[derive(Default)]
pub struct YieldScan {
    first: Option<Span>,
}

impl<'ast> Visit<'ast> for YieldScan {
    fn visit_expr_yield(&mut self, node: &'ast syn::ExprYield) {
        self.first = self.first.or(Some(node.yield_token.span));
    }

    // A macro's tokens, such as `async_stream::stream! { yield x; }`, are the macro's to read.
    fn visit_macro(&mut self, _node: &'ast syn::Macro) {}

    fn visit_expr_closure(&mut self, _node: &'ast ExprClosure) {}

    fn visit_expr_async(&mut self, _node: &'ast ExprAsync) {}

    fn visit_item(&mut self, _node: &'ast syn::Item) {}
}

/// Refuses a body whose own code holds a `yield`, at the first one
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
        ("in a closure", "{ let f = || { yield 1; }; }", false),
        ("in an async block", "{ let g = async { yield 1 }; }", false),
        ("in an item", "{ fn f() { yield 1; } }", false),
        ("in a macro's tokens", "{ let s = stream! { yield 1; }; }", false),
        ("in select!", "{ tokio::select! { v = rx.recv() => yield v } }", false),
        ("in a nested node!", "{ let n = node!(|a| -> u32 { yield *a.get(); }); }", false),
        ("after a closure that yields", "{ let f = || { yield 1; }; yield 2; }", true),
    ];

    #[test]
    fn a_yield_is_refused_in_the_bodys_own_code_alone() {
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
