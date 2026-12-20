// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What may leave a body's code: the one scan behind never-pending outputs (spec §3.7 rule 5) and bodies that
//! never complete (spec §4.2), which reads macro calls as conservatively as it can.

use proc_macro2::TokenStream;
use syn::visit::Visit;
use syn::{Expr, ExprAsync, ExprClosure};

use lithia_parsing::is_node_macro;

use crate::captures::{Matches, Select};

/// What counts as leaving the code a scan visits.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Leaving {
    /// Any `return`, `?`, `break` or `continue`: the code before an emit (spec §3.7 rule 5).
    Early,
    /// A `return`, `?`, or a `break` out of the loop being checked, by its label, or unlabelled outside the
    /// loops inside it: the loop a body ends with (spec §4.2).
    Loop(Option<String>),
}

/// Finds what may leave the code it visits, outside the closures, async blocks and items it holds.
pub(super) struct Exits {
    leaving: Leaving,
    /// Loops entered inside the code visited.
    depth: usize,
    pub(super) found: bool,
}

impl Exits {
    /// A scan for any way out of a statement: `return`, `?`, `break` or `continue` (spec §3.7 rule 5).
    pub(super) fn statement() -> Exits {
        Exits { leaving: Leaving::Early, depth: 0, found: false }
    }

    /// A scan for a way out of the loop labelled `label`, its body visited: `return`, `?` or a `break` to it.
    pub(super) fn of_loop(label: Option<String>) -> Exits {
        Exits { leaving: Leaving::Loop(label), depth: 0, found: false }
    }

    /// Whether tokens hold what may leave: `?`, `return` and `break`, and `continue` for a statement.
    fn leaves(&self, tokens: TokenStream) -> bool {
        tokens.into_iter().any(|tree: proc_macro2::TokenTree| match tree {
            proc_macro2::TokenTree::Punct(punct) => punct.as_char() == '?',
            proc_macro2::TokenTree::Ident(ident) => {
                ident == "return" || ident == "break" || (ident == "continue" && self.leaving == Leaving::Early)
            }
            proc_macro2::TokenTree::Group(group) => self.leaves(group.stream()),
            proc_macro2::TokenTree::Literal(_) => false,
        })
    }

    /// Visits a loop's body, one loop deeper.
    fn deeper(&mut self, visit: impl FnOnce(&mut Exits)) {
        self.depth += 1;
        visit(self);
        self.depth -= 1;
    }
}

impl<'ast> Visit<'ast> for Exits {
    fn visit_expr_break(&mut self, node: &'ast syn::ExprBreak) {
        self.found |= match &self.leaving {
            Leaving::Early => true,
            Leaving::Loop(label) => match &node.label {
                Some(written) => Some(written.ident.to_string()) == *label,
                None => self.depth == 0,
            },
        };
        syn::visit::visit_expr_break(self, node);
    }

    fn visit_expr_continue(&mut self, node: &'ast syn::ExprContinue) {
        // A `continue` goes round a loop again, which never leaves it.
        self.found |= self.leaving == Leaving::Early;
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
        self.deeper(|exits: &mut Exits| syn::visit::visit_expr_loop(exits, node));
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.deeper(|exits: &mut Exits| syn::visit::visit_expr_while(exits, node));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.deeper(|exits: &mut Exits| syn::visit::visit_expr_for_loop(exits, node));
    }

    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

    fn visit_item(&mut self, _: &'ast syn::Item) {}

    /// A macro may leave unless it is one that never does by itself and its tokens hold no way out: one of
    /// `STAYS`, or lithia's `node!`; a `select!` and a `matches!` that parse are read as the body's code.
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        let name: String =
            mac.path.segments.last().map(|segment: &syn::PathSegment| segment.ident.to_string()).unwrap_or_default();
        if name == "select"
            && let Ok(select) = syn::parse2::<Select>(mac.tokens.clone())
        {
            for arm in &select.arms {
                arm.future.iter().for_each(|future: &Expr| self.visit_expr(future));
                if let Some((_, _, condition)) = &arm.condition {
                    self.visit_expr(condition);
                }
                self.visit_expr(&arm.handler);
            }
            return;
        }
        if name == "matches"
            && let Ok(matches) = syn::parse2::<Matches>(mac.tokens.clone())
        {
            self.visit_expr(&matches.value);
            if let Some((_, guard)) = &matches.guard {
                self.visit_expr(guard);
            }
            return;
        }
        let stays: bool = STAYS.contains(&name.as_str()) || is_node_macro(&mac.path);
        if !stays || self.leaves(mac.tokens.clone()) {
            self.found = true;
        }
    }
}

/// Macros that never leave the body they are in, though their arguments may: the standard library's and
/// `tracing`'s (spec §3.7 rule 5).
const STAYS: &[&str] = &[
    "println",
    "print",
    "eprintln",
    "eprint",
    "format",
    "format_args",
    "write",
    "writeln",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "dbg",
    "vec",
    "panic",
    "unreachable",
    "todo",
    "unimplemented",
    "matches",
    "concat",
    "stringify",
    "line",
    "column",
    "file",
    "module_path",
    "cfg",
    "env",
    "option_env",
    "include_str",
    "include_bytes",
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "event",
    "span",
    "trace_span",
    "debug_span",
    "info_span",
    "warn_span",
    "error_span",
];

/// Whether a body ends in a `loop` it can never leave, so its future never completes; its output is then typed
/// `()` rather than left to the never-type fallback (spec §4.2).
pub(super) fn never_completes(stmts: &[syn::Stmt]) -> bool {
    let Some(syn::Stmt::Expr(Expr::Loop(tail), None)) = stmts.last() else {
        return false;
    };
    let mut exits: Exits = Exits::of_loop(tail.label.as_ref().map(|l: &syn::Label| l.name.ident.to_string()));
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
    use crate::node::hosted::{never_pending, top_stmts};
    use crate::node::yields::body_stmts;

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

    /// Synchronous bodies, and the outputs each emits before anything could leave it (spec §3.7 rule 5).
    const EMITS: &[(&str, &str, &[&str])] = &[
        ("emits only", "{ emit { a: 1 }; emit { b: 2 }; }", &["a", "b"]),
        ("return between", "{ emit { a: 1 }; if c { return; } emit { b: 2 }; }", &["a"]),
        ("? in an emit", "{ emit { a: x? }; emit { b: 1 }; }", &[]),
        ("println!", "{ println!(\"x\"); emit { a: 1 }; }", &["a"]),
        ("? in format!", "{ let s = format!(\"{}\", x?); emit { a: 1 }; }", &[]),
        ("an unknown macro", "{ my_macro!(); emit { a: 1 }; }", &[]),
        ("matches!", "{ if matches!(x, Some(_)) {} emit { a: 1 }; }", &["a"]),
        ("continue of a loop", "{ for x in xs { continue; } emit { a: 1 }; }", &[]),
        ("labelled break of a loop", "{ 'l: loop { break 'l; } emit { a: 1 }; }", &[]),
        ("break in select!", "{ crossbeam::select! { recv(r) -> v => break } emit { a: 1 }; }", &[]),
        ("return in a closure", "{ let f = || { return 1; }; emit { a: 1 }; }", &["a"]),
        ("a nested node!", "{ let n = node!(5u32); emit { a: 1 }; }", &["a"]),
        ("? in a nested node!", "{ let n = node!(make()?); emit { a: 1 }; }", &[]),
        ("another crate's node!", "{ let n = other::node!(5u32); emit { a: 1 }; }", &[]),
    ];

    #[test]
    fn outputs_emitted_before_any_way_out_are_never_pending() {
        let failed: Vec<String> = EMITS
            .iter()
            .filter_map(|(name, body, expected): &(&str, &str, &[&str])| {
                let body: Expr = syn::parse_str(body).expect("the body parses");
                let mut found: Vec<String> = never_pending(&top_stmts(&body)).into_iter().collect();
                found.sort();
                (found != *expected).then(|| format!("{name}: got {found:?}, expected {expected:?}"))
            })
            .collect();
        assert!(failed.is_empty(), "never_pending is wrong for:\n{}", failed.join("\n"));
    }
}
