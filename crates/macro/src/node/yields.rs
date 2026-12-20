// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Generator bodies: lowering `yield` to the yielder's items (spec §16), and how a body's future is typed.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote};
use syn::visit_mut::VisitMut;
use syn::{Expr, Ident};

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

/// Wraps a body's future so its output is `ty`, when one is known.
pub(super) fn typed_future(ty: Option<TokenStream>, future: TokenStream) -> TokenStream {
    let lithia: TokenStream = crate::krate::lithia();
    match ty {
        Some(ty) => quote!(#lithia::__private::output::<#ty, _>(#future)),
        None => future,
    }
}
