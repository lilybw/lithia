// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a body awaits: an `.await` directly in it, or a macro that awaits, makes it an async body
//! ([spec §3.1](https://lilybw.com/lithia/spec/#31-node)); one in a closure, an async block or an item is theirs.

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Block, Expr, ExprAsync, ExprClosure, Token};

use crate::macros::{is_node_macro, macro_name, node_call_at};

/// The macros that await by themselves, as tokio's and futures' `select!`, `join!` and `try_join!` do.
const AWAITING_MACROS: &[&str] = &["select", "join", "try_join"];

/// The crates whose `select!` blocks the thread rather than awaiting, so it makes no body async.
const BLOCKING_SELECT_CRATES: &[&str] = &["crossbeam", "crossbeam_channel"];

/// Finds where a body awaits, outside the closures, async blocks and items it holds and the `node!`s it calls.
#[derive(Default)]
struct AwaitScan {
    first: Option<Span>,
}

impl AwaitScan {
    fn found(&mut self, at: Span) {
        self.first = self.first.or(Some(at));
    }

    /// Reads a macro's arguments as the capture analysis does, as expressions, `value; count` or statements
    /// (spec §4.2), or else token by token.
    fn arguments(&mut self, tokens: TokenStream) {
        if let Ok(args) = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(tokens.clone()) {
            args.iter().for_each(|arg: &Expr| self.visit_expr(arg));
            return;
        }
        let repeat = |input: ParseStream<'_>| -> syn::Result<(Expr, Expr)> {
            let value: Expr = input.parse()?;
            input.parse::<Token![;]>()?;
            Ok((value, input.parse()?))
        };
        if let Ok((value, count)) = repeat.parse2(tokens.clone()) {
            self.visit_expr(&value);
            self.visit_expr(&count);
            return;
        }
        if let Ok(stmts) = Block::parse_within.parse2(tokens.clone()) {
            stmts.iter().for_each(|stmt: &syn::Stmt| self.visit_stmt(stmt));
            return;
        }
        if let Some(at) = await_in(tokens) {
            self.found(at);
        }
    }
}

impl<'ast> Visit<'ast> for AwaitScan {
    fn visit_expr_await(&mut self, node: &'ast syn::ExprAwait) {
        self.found(node.await_token.span);
        syn::visit::visit_expr_await(self, node);
    }

    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    /// A nested `node!`'s awaits are its own; `select!`, `join!` and `try_join!` await by themselves.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if is_node_macro(&mac.path) {
            return;
        }
        let first: String =
            mac.path.segments.first().map(|s: &syn::PathSegment| s.ident.to_string()).unwrap_or_default();
        let blocking: bool = mac.path.segments.len() > 1 && BLOCKING_SELECT_CRATES.contains(&first.as_str());
        if AWAITING_MACROS.contains(&macro_name(&mac.path).as_str()) && !blocking {
            let at: Span = mac.path.segments.last().map_or_else(Span::call_site, |s: &syn::PathSegment| s.ident.span());
            self.found(at);
            return;
        }
        self.arguments(mac.tokens.clone());
    }
}

/// The first `.await` in tokens no parser reads, outside the `node!` calls and async blocks in them.
fn await_in(tokens: TokenStream) -> Option<Span> {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut index: usize = 0;
    while index < trees.len() {
        if let Some(end) = node_call_at(&trees, index) {
            index = end;
            continue;
        }
        match &trees[index] {
            // An async block's awaits are its own: `async { … }` and `async move { … }` are skipped whole.
            TokenTree::Ident(ident) if ident == "async" => {
                let block: usize = match trees.get(index + 1) {
                    Some(TokenTree::Ident(word)) if word == "move" => index + 2,
                    _ => index + 1,
                };
                if matches!(trees.get(block), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace) {
                    index = block + 1;
                    continue;
                }
            }
            TokenTree::Punct(dot) if dot.as_char() == '.' => {
                if let Some(TokenTree::Ident(word)) = trees.get(index + 1)
                    && word == "await"
                {
                    return Some(word.span());
                }
            }
            TokenTree::Group(group) => {
                if let Some(at) = await_in(group.stream()) {
                    return Some(at);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

/// Where a body first awaits, which makes it async, or `None`: an `.await` outside the closures, async blocks and
/// items it holds, in a macro's arguments too, or a `select!`, `join!` or `try_join!` ([spec §3.1]).
///
/// [spec §3.1]: https://lilybw.com/lithia/spec/#31-node
pub fn awaits(body: &Expr) -> Option<Span> {
    let mut scan: AwaitScan = AwaitScan::default();
    scan.visit_expr(body);
    scan.first
}

#[cfg(test)]
mod tests {
    use syn::Expr;

    use super::awaits;

    /// Bodies, and whether each awaits, which makes it async (spec §3.1).
    const AWAITS: &[(&str, &str, bool)] = &[
        ("direct", "fetch(*id.get()).await", true),
        ("in a block", "{ let user = load().await; user.name }", true),
        ("in a condition", "{ if ready().await { 1 } else { 0 } }", true),
        ("none", "{ let f = fetch(7); f }", false),
        ("a field named await-like", "{ x.awaited }", false),
        ("in a closure", "{ let f = || g.await; 1 }", false),
        ("in an async closure", "{ let f = async || g.await; 1 }", false),
        ("in an async block", "async move { g.await }", false),
        ("in an async block in a block", "{ let f = async { g.await }; f }", false),
        ("in an item", "{ async fn inner() { g.await } 1 }", false),
        ("in format!'s arguments", "{ println!(\"{}\", load().await); }", true),
        ("in vec!", "vec![a.await; 3]", true),
        ("in an async block in vec!", "vec![async { a.await }]", false),
        ("tokio::select!", "tokio::select! { v = rx.recv() => v, _ = tick.tick() => None }", true),
        ("select! in a loop", "loop { select! { v = rx.recv() => break v } }", true),
        ("an await in select!'s arm", "{ let n = 1; tokio::select! { _ = t => { g.await; } } }", true),
        ("tokio::join!", "{ let (a, b) = tokio::join!(left(), right()); a + b }", true),
        ("futures::try_join!", "futures::try_join!(left(), right())", true),
        ("crossbeam's select!", "crossbeam_channel::select! { recv(r) -> m => m }", false),
        ("in a nested node!", "{ let n = node!(async |a| f(*a.get()).await); 1 }", false),
        ("in lithia::node!", "{ let n = ::lithia::node!(|a| f(*a.get()).await); 1 }", false),
        ("in an unparsable macro", "{ m!(=> x.await <=); }", true),
        ("in a node! in an unparsable macro", "{ m!(=> node!(|a| a.await) <=); }", false),
        ("in an async block in an unparsable macro", "{ m!(=> async move { a.await } <=); }", false),
    ];

    #[test]
    fn a_body_awaits_where_it_awaits_itself() {
        let failed: Vec<String> = AWAITS
            .iter()
            .filter_map(|(name, body, expected): &(&str, &str, bool)| {
                let body: Expr = syn::parse_str(body).expect("the body parses");
                let got: bool = awaits(&body).is_some();
                (got != *expected).then(|| format!("{name}: got {got}, expected {expected}"))
            })
            .collect();
        assert!(failed.is_empty(), "the await scan is wrong for:\n{}", failed.join("\n"));
    }
}
