// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! A body's own code, and the `yield` in it that node! refuses; what a macro call, a closure, an async block or an item
//! the body holds is that code's own ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).

use proc_macro2::Span;
use syn::Expr;
use syn::visit::{self, Visit};

use crate::diagnostics;

/// Calls its function with each expression of a body's own code, outer ones first, outside the macro calls, closures,
/// async blocks and items it holds ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub struct OwnExpressions<'f>(pub &'f mut dyn FnMut(&Expr));

impl<'ast> Visit<'ast> for OwnExpressions<'_> {
    fn visit_expr(&mut self, expr: &'ast Expr) {
        if !matches!(expr, Expr::Closure(_) | Expr::Async(_)) {
            (self.0)(expr);
            visit::visit_expr(self, expr);
        }
    }

    fn visit_item(&mut self, _: &'ast syn::Item) {}
}

/// Refuses a body whose own code holds a `yield`, at the first one
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn refuse_yield(visit: impl FnOnce(&mut OwnExpressions<'_>)) -> syn::Result<()> {
    let mut first: Option<Span> = None;
    visit(&mut OwnExpressions(&mut |expr: &Expr| {
        if let Expr::Yield(found) = expr {
            first = first.or(Some(found.yield_token.span));
        }
    }));
    match first {
        Some(span) => Err(syn::Error::new(span, diagnostics::YIELD_NOT_SUPPORTED)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use syn::Expr;
    use syn::visit::Visit;

    use super::{OwnExpressions, refuse_yield};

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
                let got: bool = refuse_yield(|scan: &mut OwnExpressions<'_>| scan.visit_expr(&body)).is_err();
                (got != *expected).then(|| format!("{name}: refused {got}, expected {expected}"))
            })
            .collect();
        assert!(failed.is_empty(), "the yield scan is wrong for:\n{}", failed.join("\n"));
    }
}
