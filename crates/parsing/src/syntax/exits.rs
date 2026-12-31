// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What may leave a body's code: the one scan behind never-pending outputs ([spec §3.7] rule 5) and bodies that
//! never complete ([spec §4.2]), which reads macro calls as conservatively as it can.
//!
//! [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
//! [spec §4.2]: https://lilybw.com/lithia/spec/#42-automatic-capture

use proc_macro2::{Span, TokenStream, TokenTree};
use syn::visit::Visit;
use syn::{Expr, ExprAsync, ExprClosure};

use crate::macros::{KnownMacro, MacroArguments, Matches, Select, is_node_macro, known, macro_name};

/// What counts as leaving the code a scan visits.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ExitTarget {
    /// Any `return`, `?`, `break` or `continue`: the code before an emit (spec §3.7 rule 5).
    Early,
    /// A `return`, `?`, or a `break` out of the loop being checked, by its label, or unlabelled outside the
    /// loops inside it: the loop a body ends with (spec §4.2).
    Loop(Option<String>),
}

/// Finds what may leave the code it visits, outside the closures, async blocks and items it holds.
pub struct ExitScan {
    leaving: ExitTarget,
    /// Loops entered inside the code visited.
    depth: usize,
    /// Whether a way out was found.
    pub found: bool,
}

impl ExitScan {
    /// A scan for any way out of a statement: `return`, `?`, `break` or `continue`
    /// ([spec §3.7](https://lilybw.com/lithia/spec/#37-outputs-and-fields) rule 5).
    pub fn statement() -> ExitScan {
        ExitScan { leaving: ExitTarget::Early, depth: 0, found: false }
    }

    /// A scan for a way out of the loop labelled `label`, its body visited: `return`, `?` or a `break` to it.
    pub fn of_loop(label: Option<String>) -> ExitScan {
        ExitScan { leaving: ExitTarget::Loop(label), depth: 0, found: false }
    }

    /// Whether tokens hold what may leave: `?`, `return` and `break`, and `continue` for a statement.
    fn leaves(&self, tokens: TokenStream) -> bool {
        tokens.into_iter().any(|tree: TokenTree| match tree {
            TokenTree::Punct(punct) => punct.as_char() == '?',
            TokenTree::Ident(ident) => {
                ident == "return" || ident == "break" || (ident == "continue" && self.leaving == ExitTarget::Early)
            }
            TokenTree::Group(group) => self.leaves(group.stream()),
            TokenTree::Literal(_) => false,
        })
    }

    /// Visits a loop's body, one loop deeper.
    fn deeper(&mut self, visit: impl FnOnce(&mut ExitScan)) {
        self.depth += 1;
        visit(self);
        self.depth -= 1;
    }
}

impl<'ast> Visit<'ast> for ExitScan {
    fn visit_expr_break(&mut self, node: &'ast syn::ExprBreak) {
        self.found |= match &self.leaving {
            ExitTarget::Early => true,
            ExitTarget::Loop(label) => match &node.label {
                Some(written) => Some(written.ident.to_string()) == *label,
                None => self.depth == 0,
            },
        };
        syn::visit::visit_expr_break(self, node);
    }

    fn visit_expr_continue(&mut self, node: &'ast syn::ExprContinue) {
        // A `continue` goes round a loop again, which never leaves it.
        self.found |= self.leaving == ExitTarget::Early;
        syn::visit::visit_expr_continue(self, node);
    }

    fn visit_expr_return(&mut self, node: &'ast syn::ExprReturn) {
        self.found = true;
        syn::visit::visit_expr_return(self, node);
    }

    fn visit_expr_try(&mut self, node: &'ast syn::ExprTry) {
        self.found = true;
        syn::visit::visit_expr_try(self, node);
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        self.deeper(|exits: &mut ExitScan| syn::visit::visit_expr_loop(exits, node));
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.deeper(|exits: &mut ExitScan| syn::visit::visit_expr_while(exits, node));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.deeper(|exits: &mut ExitScan| syn::visit::visit_expr_for_loop(exits, node));
    }

    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    /// A macro may leave unless one that never does by itself, as `KNOWN` says or lithia's `node!`, holds no way
    /// out in its tokens; a `select!` and a `matches!` that parse are read as the body's code.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if visit_as_code(mac, &mut |expr: &Expr| self.visit_expr(expr)) {
            return;
        }
        let stays: bool =
            known(&mac.path).is_some_and(|known: &KnownMacro| known.never_leaves) || is_node_macro(&mac.path);
        if !stays || self.leaves(mac.tokens.clone()) {
            self.found = true;
        }
    }
}

/// Finds where code leaves what stands around it, outside the closures, async blocks and items it holds.
#[derive(Default)]
struct LeavingScan {
    /// The labels of the loops entered, `None` for one without.
    loops: Vec<Option<String>>,
    /// The labels of the blocks entered, which only a `break` that names one leaves.
    blocks: Vec<String>,
    first: Option<Span>,
}

impl LeavingScan {
    fn found(&mut self, at: Span) {
        self.first = self.first.or(Some(at));
    }

    /// Notes a `break` or a `continue` at `at`, unless a loop or a labelled block entered takes it.
    fn jump(&mut self, at: Span, label: Option<&syn::Lifetime>) {
        let taken: bool = match label {
            Some(label) => {
                self.loops.iter().flatten().chain(&self.blocks).any(|entered: &String| label.ident == entered.as_str())
            }
            None => !self.loops.is_empty(),
        };
        if !taken {
            self.found(at);
        }
    }

    fn deeper(&mut self, label: Option<&syn::Label>, visit: impl FnOnce(&mut LeavingScan)) {
        self.loops.push(label.map(|label: &syn::Label| label.name.ident.to_string()));
        visit(self);
        self.loops.pop();
    }
}

impl<'ast> Visit<'ast> for LeavingScan {
    fn visit_expr_return(&mut self, node: &'ast syn::ExprReturn) {
        self.found(node.return_token.span);
    }

    fn visit_expr_try(&mut self, node: &'ast syn::ExprTry) {
        self.found(node.question_token.span);
    }

    fn visit_expr_break(&mut self, node: &'ast syn::ExprBreak) {
        self.jump(node.break_token.span, node.label.as_ref());
        syn::visit::visit_expr_break(self, node);
    }

    fn visit_expr_continue(&mut self, node: &'ast syn::ExprContinue) {
        self.jump(node.continue_token.span, node.label.as_ref());
    }

    fn visit_expr_block(&mut self, node: &'ast syn::ExprBlock) {
        let entered: usize = self.blocks.len();
        self.blocks.extend(node.label.as_ref().map(|label: &syn::Label| label.name.ident.to_string()));
        syn::visit::visit_expr_block(self, node);
        self.blocks.truncate(entered);
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        self.deeper(node.label.as_ref(), |scan: &mut LeavingScan| syn::visit::visit_expr_loop(scan, node));
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.deeper(node.label.as_ref(), |scan: &mut LeavingScan| syn::visit::visit_expr_while(scan, node));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.deeper(node.label.as_ref(), |scan: &mut LeavingScan| syn::visit::visit_expr_for_loop(scan, node));
    }

    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_macro(&mut self, call: &'ast syn::Macro) {
        if is_node_macro(&call.path) || visit_as_code(call, &mut |expr: &Expr| self.visit_expr(expr)) {
            return;
        }
        match MacroArguments::read(&call.tokens) {
            Some(MacroArguments::Expressions(args)) => args.iter().for_each(|arg: &Expr| self.visit_expr(arg)),
            Some(MacroArguments::Repeat(value, _, count)) => {
                self.visit_expr(&value);
                self.visit_expr(&count);
            }
            Some(MacroArguments::Statements(stmts)) => {
                stmts.iter().for_each(|stmt: &syn::Stmt| self.visit_stmt(stmt));
            }
            None => {}
        }
    }
}

/// Where `value` leaves the code around it: a `?`, a `return`, or a `break` or a `continue` of a loop it stands in
/// ([spec §3.1](https://lilybw.com/lithia/spec/#31-node)).
pub fn leaves(value: &Expr) -> Option<Span> {
    let mut scan: LeavingScan = LeavingScan::default();
    scan.visit_expr(value);
    scan.first
}

/// Gives `visit` each expression a `select!` or a `matches!` holds, its arms' handlers included, which run as the code
/// around the call does; false, visiting none, for any other macro or one whose arguments do not parse.
pub fn visit_as_code(mac: &syn::Macro, visit: &mut dyn FnMut(&Expr)) -> bool {
    match macro_name(&mac.path).as_str() {
        "select" => {
            let Ok(select) = syn::parse2::<Select>(mac.tokens.clone()) else { return false };
            for arm in &select.arms {
                arm.future.iter().for_each(&mut *visit);
                if let Some((_, _, condition)) = &arm.condition {
                    visit(condition);
                }
                visit(&arm.handler);
            }
        }
        "matches" => {
            let Ok(matches) = syn::parse2::<Matches>(mac.tokens.clone()) else { return false };
            visit(&matches.value);
            if let Some((_, guard)) = &matches.guard {
                visit(guard);
            }
        }
        _ => return false,
    }
    true
}

/// Whether a body ends in a `loop` it can never leave, so its future never completes; its output is then typed `()`
/// rather than left to the never-type fallback ([spec §4.2](https://lilybw.com/lithia/spec/#42-automatic-capture)).
pub fn never_completes(stmts: &[syn::Stmt]) -> bool {
    let Some(syn::Stmt::Expr(Expr::Loop(tail), None)) = stmts.last() else {
        return false;
    };
    let mut exits: ExitScan = ExitScan::of_loop(tail.label.as_ref().map(|l: &syn::Label| l.name.ident.to_string()));
    exits.visit_block(&tail.body);
    for stmt in &stmts[..stmts.len() - 1] {
        exits.visit_stmt(stmt);
    }
    !exits.found
}

#[cfg(test)]
mod tests {
    use syn::Expr;

    use super::never_completes;
    use crate::syntax::body_stmts;

    /// Bodies, and whether each ends in a loop it can never leave (spec §4.2).
    const LOOPS: &[(&str, &str, bool)] = &[
        ("a plain loop", "loop { tick().await; }", true),
        (
            "break with a value in select!",
            "loop { tokio::select! { v = rx.recv() => break v.unwrap_or(0u32), _ = t.tick() => {} } }",
            false,
        ),
        ("return in select!", "loop { tokio::select! { v = rx.recv() => return v, _ = t.tick() => {} } }", false),
        ("? in select!", "loop { tokio::select! { v = rx.recv() => v?, _ = t.tick() => {} } }", false),
        ("? in select!'s future", "loop { tokio::select! { v = make()? => {}, else => {} } }", false),
        (
            "continue in select!",
            "loop { tokio::select! { _ = t.tick() => continue, v = rx.recv() => { n += v; } } }",
            true,
        ),
        (
            "biased select! without a way out",
            "loop { tokio::select! { biased; _ = a => {}, _ = b, if c => {} } }",
            true,
        ),
        (
            "break of a loop inside select!",
            "loop { tokio::select! { v = rx.recv() => { for x in v { break; } } } }",
            true,
        ),
        ("select! that does not parse", "loop { tokio::select! { ??? } }", false),
        ("labelled break out", "'outer: loop { for x in xs { break 'outer; } }", false),
        ("labelled break of an inner loop", "loop { 'inner: for x in xs { break 'inner; } }", true),
        ("break of a labelled block", "loop { let v = 'b: { break 'b 1; }; }", true),
        ("unlabelled break in a labelled block", "loop { 'b: { break; } }", false),
        ("return in a closure", "loop { let f = || { return 1; }; f(); }", true),
        ("? in an async block", "loop { let g = async { x? }; }", true),
        ("format!", "loop { println!(\"{}\", x); let s = format!(\"{x}\"); }", true),
        ("? in format!", "loop { println!(\"{}\", x?); }", false),
        ("break in format!", "loop { format!(\"{}\", { break }); }", false),
        ("matches!", "loop { if matches!(x, Some(n) if n > 1) {} }", true),
        ("? in matches!", "loop { if matches!(x?, Some(_)) {} }", false),
        ("a nested node!", "loop { let n = node!(|a| *a.get() + 1); }", true),
        ("lithia::node!", "loop { let n = lithia::node!(|a| *a.get() + 1); }", true),
        ("another crate's node!", "loop { let n = other::node!(|a| *a.get() + 1); }", false),
        ("an unknown macro", "loop { my_macro!(); }", false),
        ("return before the loop", "{ if c { return 5; } loop {} }", false),
        ("a loop with break", "loop { break; }", false),
        ("no loop", "x + 1", false),
    ];

    #[test]
    fn a_body_never_completes_only_where_nothing_can_leave_its_loop() {
        let failed: Vec<String> = LOOPS
            .iter()
            .filter(|(_, body, expected): &&(&str, &str, bool)| {
                let body: Expr = syn::parse_str(body).expect("the body parses");
                never_completes(&body_stmts(&body)) != *expected
            })
            .map(|(name, _, expected): &(&str, &str, bool)| format!("{name}: expected {expected}"))
            .collect();
        assert!(failed.is_empty(), "never_completes is wrong for:\n{}", failed.join("\n"));
    }
}
