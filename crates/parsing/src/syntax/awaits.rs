// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a body awaits: an `.await` directly in it, or a macro that awaits, makes it an async body
//! ([spec §3.1](https://lilybw.com/lithia/spec/#31-node)); one in a closure, an async block or an item is theirs.

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::visit::Visit;
use syn::{Expr, ExprAsync, ExprClosure};

use crate::macros::{MacroArguments, is_node_macro, macro_name, node_call_at};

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

    /// Reads a macro's arguments as code, as the capture analysis does (spec §4.2), or else token by token.
    fn arguments(&mut self, tokens: TokenStream) {
        match MacroArguments::read(&tokens) {
            Some(MacroArguments::Expressions(args)) => args.iter().for_each(|arg: &Expr| self.visit_expr(arg)),
            Some(MacroArguments::Repeat(value, _, count)) => {
                self.visit_expr(&value);
                self.visit_expr(&count);
            }
            Some(MacroArguments::Statements(stmts)) => {
                stmts.iter().for_each(|stmt: &syn::Stmt| self.visit_stmt(stmt));
            }
            None => self.first = self.first.or_else(|| await_in(tokens)),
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

/// Finds the first `.await` the code itself writes, outside its closures, async blocks and items.
#[derive(Default)]
struct OwnCodeAwaitScan {
    first: Option<Span>,
}

/// A macro call's arguments are not visited: only the macro reads them.
impl<'ast> Visit<'ast> for OwnCodeAwaitScan {
    fn visit_expr_await(&mut self, node: &'ast syn::ExprAwait) {
        self.first = self.first.or(Some(node.await_token.span));
    }

    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

    fn visit_item(&mut self, _: &'ast syn::Item) {}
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

/// Where a block's own code first awaits, outside closures, async blocks, items and macro calls, or `None`.
/// Unlike [`awaits`], it guesses nothing ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn await_in_own_code(block: &syn::Block) -> Option<Span> {
    let mut scan: OwnCodeAwaitScan = OwnCodeAwaitScan::default();
    scan.visit_block(block);
    scan.first
}

#[cfg(test)]
mod tests {
    use syn::Expr;

    use super::{await_in_own_code, awaits};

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

    /// Blocks, and whether each awaits in its own code, for which a block run at once is refused (spec §4.6).
    const AWAITS_IN_OWN_CODE: &[(&str, &str, bool)] = &[
        ("direct", "{ let x = load().await; }", true),
        ("in an emit's value", "{ emit { node: load().await } }", true),
        ("in a nested block", "{ if c { g.await; } }", true),
        ("none", "{ x.awaited; }", false),
        ("in a closure", "{ let f = || g.await; }", false),
        ("in an async block", "{ let f = async { g.await }; }", false),
        ("in an item", "{ async fn inner() { g.await } }", false),
        ("in a nested node!", "{ let n = node!(async |a| f(*a.get()).await); }", false),
        ("in a macro's arguments", "{ println!(\"{}\", load().await); }", false),
        ("in a macro statement", "{ m! { g.await; } }", false),
        ("a macro named select!", "{ let v = select!(rx); }", false),
        ("a macro named join!", "{ let v = join!(a, b); }", false),
        ("a macro named try_join!", "{ futures::try_join!(left(), right()); }", false),
    ];

    #[test]
    fn a_blocks_own_code_awaits_only_where_it_writes_it() {
        let failed: Vec<String> = AWAITS_IN_OWN_CODE
            .iter()
            .filter_map(|(name, block, expected): &(&str, &str, bool)| {
                let block: syn::Block = syn::parse_str(block).expect("the block parses");
                let got: bool = await_in_own_code(&block).is_some();
                (got != *expected).then(|| format!("{name}: got {got}, expected {expected}"))
            })
            .collect();
        assert!(failed.is_empty(), "the scan of a block's own code is wrong for:\n{}", failed.join("\n"));
    }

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
