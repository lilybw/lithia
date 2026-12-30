// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What a body returns where its type is written or the body is async: a value that is a future is awaited, as an emit
//! of it is, and any other kept, by the value's type (spec §3.1, §3.6).

use proc_macro2::{Ident, Span, TokenStream};
use quote::quote_spanned;
use syn::spanned::Spanned;
use syn::visit_mut::{VisitMut, visit_expr_return_mut};
use syn::{Expr, ExprMacro, ExprPath, MacroDelimiter, Stmt, StmtMacro, Type};

use lithia_parsing::macros::{is_node_macro, known};
use lithia_parsing::syntax::ungroup_all;

use super::emitting::{node_token, own_token};
use super::hosted::{held_by, typed_value};

/// Has each future `body` returns awaited, by the body itself if it `is_async`, else by handing it over; `ty` is the
/// type written for them, `holds` the one a typed field gives. `false` where none can be one, `body` as it was.
pub(super) fn await_returned_futures(body: &mut Expr, ty: Option<&Type>, holds: Option<&Expr>, is_async: bool) -> bool {
    let typed: bool = ty.is_some() || holds.is_some();
    let own: TokenStream = own_token(ty, holds);
    let mut any: bool = false;
    each_returned(body, &mut |value: &mut Expr| any |= may_be_a_future(value, typed));
    if any {
        each_returned(body, &mut |value: &mut Expr| {
            if may_be_a_future(value, typed) {
                *value = Expr::Verbatim(awaited_or_kept(value, &own, typed, is_async));
            } else if ty.is_some() && !matches!(value, Expr::Verbatim(_)) {
                *value = Expr::Verbatim(typed_value(ty, value));
            }
        });
    }
    any
}

/// `value`, awaited if it is a future: its type says so, beside that of the token `own` declares where it is `typed`.
fn awaited_or_kept(value: &Expr, own: &TokenStream, typed: bool, is_async: bool) -> TokenStream {
    let at: Span = Span::mixed_site().located_at(value.span());
    let lithia: TokenStream = crate::krate::lithia_at(at);
    let token: Ident = node_token();
    let held: TokenStream = held_by(&token, typed, at);
    let returned: TokenStream = match is_async {
        true => quote_spanned!(at=> __lithia_awaited(#token, __lithia_written).await),
        false => quote_spanned!(at=> __lithia_handed_over(#token, __lithia_written)),
    };
    quote_spanned! {at=> {
        #[allow(unused_imports)]
        use #lithia::__private::{EmittedViaAwait as _, EmittedViaSameType as _, EmittedViaValue as _};
        let __lithia_written = #value;
        #own
        // Bound here, so that no reference to the value is held across the await.
        let __lithia_kind = (&&&&&#lithia::__private::EmittedCandidate(
            &__lithia_written, #lithia::__private::WrittenAsExpression, #held
        )).__lithia_kind();
        __lithia_kind.#returned
    }}
}

/// Whether `value` is written as a future may be: a call, name, field, async or labelled block or unknown macro. A
/// constructor, as `Some(x)`, is told by its case, as a probe loses its coercions; a typed `T::new(x)` counts as one.
fn may_be_a_future(value: &Expr, typed: bool) -> bool {
    match value {
        Expr::Call(call) => match ungroup_all(&call.func) {
            Expr::Path(function) => !names_a_constructor(function, typed),
            _ => true,
        },
        Expr::Path(name) => !names_a_constructor(name, typed),
        Expr::Macro(call) => known(&call.mac.path).is_none() && !is_node_macro(&call.mac.path),
        Expr::MethodCall(_) | Expr::Field(_) | Expr::Async(_) | Expr::Block(_) => true,
        _ => false,
    }
}

/// Whether a path names a type, a variant or a constant, by its case, or `new` where `new_is_one`.
pub(super) fn names_a_constructor(path: &ExprPath, new_is_one: bool) -> bool {
    path.path.segments.last().is_some_and(|last: &syn::PathSegment| {
        let name: String = last.ident.to_string();
        name.starts_with(char::is_uppercase) || (new_is_one && name == "new")
    })
}

/// Calls `each` with every value `body` returns: those of its `return`s, and the last of each of its branches.
fn each_returned(body: &mut Expr, each: &mut dyn FnMut(&mut Expr)) {
    ReturnValues(each).visit_expr_mut(body);
    each_last(body, each);
}

/// Calls `each` with the value `expr` gives, that of each branch where it is an `if`, a `match` or a block.
fn each_last(expr: &mut Expr, each: &mut dyn FnMut(&mut Expr)) {
    match expr {
        Expr::Group(group) => each_last(&mut group.expr, each),
        Expr::Block(block) if block.label.is_none() => last_of_block(&mut block.block, each),
        Expr::Unsafe(block) => last_of_block(&mut block.block, each),
        Expr::If(branch) => {
            if let Some((_, other)) = &mut branch.else_branch {
                last_of_block(&mut branch.then_branch, each);
                each_last(other, each);
            }
        }
        Expr::Match(matched) => matched.arms.iter_mut().for_each(|arm: &mut syn::Arm| each_last(&mut arm.body, each)),
        // These have no value of their own, or, as a `loop`, may have none.
        Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) | Expr::While(_) | Expr::ForLoop(_) | Expr::Loop(_) => {}
        value => each(value),
    }
}

fn last_of_block(block: &mut syn::Block, each: &mut dyn FnMut(&mut Expr)) {
    let Some(last) = block.stmts.last_mut() else { return };
    match last {
        Stmt::Expr(last, None) => each_last(last, each),
        // `syn` reads a macro call as a statement; one in braces may stand for several.
        Stmt::Macro(StmtMacro { attrs, mac, semi_token: None })
            if !matches!(mac.delimiter, MacroDelimiter::Brace(_)) =>
        {
            let mut call: Expr = Expr::Macro(ExprMacro { attrs: attrs.clone(), mac: mac.clone() });
            each_last(&mut call, each);
            *last = Stmt::Expr(call, None);
        }
        _ => {}
    }
}

/// Finds the values of a body's `return`s, outside the closures, async blocks and items it holds.
struct ReturnValues<'a>(&'a mut dyn FnMut(&mut Expr));

impl VisitMut for ReturnValues<'_> {
    fn visit_expr_return_mut(&mut self, node: &mut syn::ExprReturn) {
        visit_expr_return_mut(self, node);
        if let Some(value) = &mut node.expr {
            each_last(value, self.0);
        }
    }

    fn visit_expr_closure_mut(&mut self, _: &mut syn::ExprClosure) {}

    fn visit_expr_async_mut(&mut self, _: &mut syn::ExprAsync) {}

    fn visit_item_mut(&mut self, _: &mut syn::Item) {}
}
