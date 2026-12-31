// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Dereferencing a dependency's reads where a `Ref` cannot stand (spec §3.1).

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::ToTokens;
use syn::visit_mut::VisitMut;
use syn::{Block, Expr, Ident, Pat, Stmt, Token};

use lithia_parsing::hosted::DepPath;
use lithia_parsing::macros::{
    KnownMacro, MacroArguments, Matches, Select, TracingPart, is_node_macro, known, macro_name, tracing_parts,
    tracing_tokens,
};
use lithia_parsing::syntax::{pattern_names, single_name, ungroup_all};

/// Rewrites a read of a dependency, `count.get()`, as `*count.get()` where a `Ref` cannot stand: an
/// operator's operand, a compound assignment's right side, a condition, a range's end beside a value (spec §3.1).
pub(super) struct DerefReads {
    /// The names the input list brings into the body: plain dependencies and those given with `as`.
    names: HashSet<String>,
    /// The paths read through a handle's name, keyed as written: an output's, `b.c`, or a node's state or error,
    /// `b.node.state()` and `b.c.node.error()`; each with its handle's name.
    paths: HashSet<(String, String)>,
    /// The names the body binds, by scope; each shadows a dependency of its name.
    scopes: Vec<HashSet<String>>,
    /// How many reads were dereferenced so far.
    rewritten: usize,
}

/// A dependency path's handle as the body writes it, and its key as `DepPath::key` gives it: `b.c`, `b.node.state()`
/// or `b.c.node.error()` (spec §3.4, §3.7 rule 7).
fn path_key(expr: &Expr) -> Option<(&Ident, String)> {
    /// A handle's name, `b`, or a sub-node's path, `b.c`, with the name it starts from.
    fn node_path(expr: &Expr) -> Option<(&Ident, String)> {
        match ungroup_all(expr) {
            Expr::Path(path) => single_name(path).map(|base: &Ident| (base, base.to_string())),
            Expr::Field(syn::ExprField { base, member: syn::Member::Named(member), .. }) => {
                node_path(base).map(|(base, path): (&Ident, String)| (base, format!("{path}.{member}")))
            }
            _ => None,
        }
    }
    match expr {
        Expr::Field(_) => node_path(expr),
        Expr::MethodCall(call) if call.args.is_empty() && (call.method == "state" || call.method == "error") => {
            let Expr::Field(node) = ungroup_all(&call.receiver) else { return None };
            if !matches!(&node.member, syn::Member::Named(member) if member == "node") {
                return None;
            }
            let (base, path): (&Ident, String) = node_path(&node.base)?;
            Some((base, format!("{path}.node.{}()", call.method)))
        }
        _ => None,
    }
}

impl DerefReads {
    /// The reads of `plain` dependencies and of sub-nodes at `paths`.
    pub(super) fn new(plain: &HashSet<String>, paths: &[DepPath]) -> DerefReads {
        let mut names: HashSet<String> = plain.clone();
        let mut read_paths: HashSet<(String, String)> = HashSet::new();
        for path in paths {
            match &path.rename {
                Some(rename) => {
                    names.insert(rename.to_string());
                }
                None => {
                    read_paths.insert((path.base.to_string(), path.key()));
                }
            }
        }
        DerefReads { names, paths: read_paths, scopes: vec![HashSet::new()], rewritten: 0 }
    }

    fn bound(&self, name: &str) -> bool {
        self.scopes.iter().any(|scope: &HashSet<String>| scope.contains(name))
    }

    /// Binds every name `pat` introduces in the innermost scope.
    fn bind(&mut self, pat: &Pat) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.extend(pattern_names(pat).iter().map(Ident::to_string));
        }
    }

    /// Binds the names `pat` introduces and rewrites its guards, conditions that see them.
    fn pattern(&mut self, pat: &mut Pat) {
        struct Guards<'a>(&'a mut DerefReads);
        impl VisitMut for Guards<'_> {
            fn visit_pat_guard_mut(&mut self, guarded: &mut syn::PatGuard) {
                self.visit_pat_mut(&mut guarded.pat);
                self.0.operand(&mut guarded.guard);
            }

            fn visit_expr_mut(&mut self, _: &mut Expr) {}
        }
        self.bind(pat);
        Guards(self).visit_pat_mut(pat);
    }

    fn push(&mut self) {
        self.scopes.push(HashSet::new());
    }

    fn pop(&mut self) {
        self.scopes.pop();
    }

    /// The span of the dependency's name if `expr` reads it: `name.get()`, or `b.c.get()` for a
    /// sub-node, where the body has not rebound the name.
    fn read(&self, expr: &Expr) -> Option<Span> {
        let Expr::MethodCall(call) = expr else {
            return None;
        };
        if call.method != "get" || !call.args.is_empty() || call.turbofish.is_some() {
            return None;
        }
        match ungroup_all(&call.receiver) {
            Expr::Path(path) => {
                let name: &Ident = single_name(path)?;
                (self.names.contains(&name.to_string()) && !self.bound(&name.to_string())).then(|| name.span())
            }
            receiver => {
                let (base, key): (&Ident, String) = path_key(receiver)?;
                (self.paths.contains(&(base.to_string(), key)) && !self.bound(&base.to_string())).then(|| base.span())
            }
        }
    }

    /// Whether `expr` is a read, in parentheses or not.
    fn holds_read(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Paren(paren) => self.holds_read(&paren.expr),
            Expr::Group(group) => self.holds_read(&group.expr),
            other => self.read(other).is_some(),
        }
    }

    /// Visits an expression where a `Ref` cannot stand, dereferencing it if it is a read, in
    /// parentheses or not.
    fn operand(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Paren(paren) => self.operand(&mut paren.expr),
            Expr::Group(group) => self.operand(&mut group.expr),
            _ => match self.read(expr) {
                Some(span) => {
                    let read: Expr = std::mem::replace(expr, Expr::Verbatim(TokenStream::new()));
                    *expr = Expr::Unary(syn::ExprUnary {
                        attrs: Vec::new(),
                        op: syn::UnOp::Deref(Token![*](span)),
                        expr: Box::new(read),
                    });
                    self.rewritten += 1;
                }
                None => self.visit_expr_mut(expr),
            },
        }
    }

    /// Rewrites the reads in a macro's arguments where they parse as the capture analysis reads them (spec §4.2), their
    /// bindings reaching past the macro only where it is a `statement`; a nested `node!` dereferences its own.
    fn mac(&mut self, mac: &mut syn::Macro, statement: bool) {
        if is_node_macro(&mac.path) {
            return;
        }
        if !statement {
            self.push();
        }
        self.mac_arguments(mac);
        if !statement {
            self.pop();
        }
    }

    fn mac_arguments(&mut self, mac: &mut syn::Macro) {
        let name: String = macro_name(&mac.path);
        let before: usize = self.rewritten;
        let parsed: Option<TokenStream> = match name.as_str() {
            "matches" => syn::parse2::<Matches>(mac.tokens.clone()).ok().map(|mut matches: Matches| {
                self.visit_expr_mut(&mut matches.value);
                self.push();
                self.pattern(&mut matches.pat);
                if let Some((_, guard)) = &mut matches.guard {
                    self.operand(guard);
                }
                self.pop();
                matches.to_token_stream()
            }),
            "select" => syn::parse2::<Select>(mac.tokens.clone()).ok().map(|mut select: Select| {
                for arm in &mut select.arms {
                    if let Some(future) = &mut arm.future {
                        self.visit_expr_mut(future);
                    }
                    if let Some((_, _, condition)) = &mut arm.condition {
                        self.operand(condition);
                    }
                    self.push();
                    if let Some(pat) = &mut arm.pat {
                        self.pattern(pat);
                    }
                    self.visit_expr_mut(&mut arm.handler);
                    self.pop();
                }
                select.to_token_stream()
            }),
            _ if known(&mac.path).is_some_and(|known: &KnownMacro| known.tracing) => tracing_parts(mac.tokens.clone())
                .map(|mut parts: Vec<TracingPart>| {
                    for part in &mut parts {
                        if let TracingPart::Value(_, value) = part {
                            self.visit_expr_mut(value);
                        }
                    }
                    tracing_tokens(&parts)
                }),
            _ => None,
        };
        let tokens: Option<TokenStream> = match parsed {
            Some(tokens) => Some(tokens),
            None => self.arguments(&mac.tokens),
        };
        // Tokens print back only where a read changed, so every other macro keeps its own.
        if let Some(tokens) = tokens
            && self.rewritten > before
        {
            mac.tokens = tokens;
        }
    }

    /// Rewrites arguments that are code, as the capture analysis reads other macros' (spec §4.2); `None` if they
    /// are not.
    fn arguments(&mut self, tokens: &TokenStream) -> Option<TokenStream> {
        let mut arguments: MacroArguments = MacroArguments::read(tokens)?;
        match &mut arguments {
            MacroArguments::Expressions(args) => args.iter_mut().for_each(|arg: &mut Expr| self.visit_expr_mut(arg)),
            MacroArguments::Repeat(value, _, count) => {
                self.visit_expr_mut(value);
                self.visit_expr_mut(count);
            }
            MacroArguments::Statements(stmts) => stmts.iter_mut().for_each(|stmt: &mut Stmt| self.visit_stmt_mut(stmt)),
        }
        Some(arguments.to_token_stream())
    }
}

/// Whether `op` assigns, as `+=` does; its left side is a place, not an operand.
pub(super) fn assigns(op: &syn::BinOp) -> bool {
    use syn::BinOp::*;
    matches!(
        op,
        AddAssign(_)
            | SubAssign(_)
            | MulAssign(_)
            | DivAssign(_)
            | RemAssign(_)
            | BitXorAssign(_)
            | BitAndAssign(_)
            | BitOrAssign(_)
            | ShlAssign(_)
            | ShrAssign(_)
    )
}

impl VisitMut for DerefReads {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Binary(binary) => {
                if assigns(&binary.op) {
                    self.visit_expr_mut(&mut binary.left);
                } else {
                    self.operand(&mut binary.left);
                }
                self.operand(&mut binary.right);
            }
            Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Neg(_) | syn::UnOp::Not(_)) => {
                self.operand(&mut unary.expr)
            }
            Expr::Cast(cast) => self.operand(&mut cast.expr),
            Expr::Range(range) => {
                // Two reads, or one end, make a range of `Ref`s; beside an end that is no read, a read is the value.
                let ends: [Option<bool>; 2] = [&range.start, &range.end]
                    .map(|end: &Option<Box<Expr>>| end.as_deref().map(|end: &Expr| self.holds_read(end)));
                let beside: bool = matches!(ends, [Some(true), Some(false)] | [Some(false), Some(true)]);
                for end in [&mut range.start, &mut range.end].into_iter().flatten() {
                    if beside {
                        self.operand(end);
                    } else {
                        self.visit_expr_mut(end);
                    }
                }
            }
            Expr::Closure(closure) => {
                self.push();
                for input in &closure.inputs {
                    self.bind(input);
                }
                self.visit_expr_mut(&mut closure.body);
                self.pop();
            }
            Expr::If(branch) => {
                // `if let` binds for its branch only.
                self.push();
                self.operand(&mut branch.cond);
                self.visit_block_mut(&mut branch.then_branch);
                self.pop();
                if let Some((_, otherwise)) = &mut branch.else_branch {
                    self.visit_expr_mut(otherwise);
                }
            }
            Expr::While(lp) => {
                self.push();
                self.operand(&mut lp.cond);
                self.visit_block_mut(&mut lp.body);
                self.pop();
            }
            Expr::ForLoop(lp) => {
                self.visit_expr_mut(&mut lp.expr);
                self.push();
                self.bind(&lp.pat);
                self.visit_block_mut(&mut lp.body);
                self.pop();
            }
            Expr::Match(matched) => {
                self.visit_expr_mut(&mut matched.expr);
                for arm in &mut matched.arms {
                    self.push();
                    self.pattern(&mut arm.pat);
                    self.visit_expr_mut(&mut arm.body);
                    self.pop();
                }
            }
            Expr::Let(binding) => {
                self.visit_expr_mut(&mut binding.expr);
                self.bind(&binding.pat);
            }
            Expr::Macro(mac) => self.mac(&mut mac.mac, false),
            _ => syn::visit_mut::visit_expr_mut(self, expr),
        }
    }

    fn visit_block_mut(&mut self, block: &mut Block) {
        self.push();
        for stmt in &mut block.stmts {
            self.visit_stmt_mut(stmt);
        }
        self.pop();
    }

    fn visit_stmt_mut(&mut self, stmt: &mut Stmt) {
        match stmt {
            Stmt::Local(local) => {
                if let Some(init) = &mut local.init {
                    self.visit_expr_mut(&mut init.expr);
                    if let Some((_, diverge)) = &mut init.diverge {
                        self.visit_expr_mut(diverge);
                    }
                }
                self.bind(&local.pat);
            }
            Stmt::Item(_) => {}
            Stmt::Expr(expr, _) => self.visit_expr_mut(expr),
            Stmt::Macro(mac) => self.mac(&mut mac.mac, true),
        }
    }

    /// Items have names of their own.
    fn visit_item_mut(&mut self, _: &mut syn::Item) {}

    /// Macros in patterns and types hold no reads.
    fn visit_macro_mut(&mut self, _: &mut syn::Macro) {}
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use quote::ToTokens;
    use syn::Expr;
    use syn::visit_mut::VisitMut;

    use lithia_parsing::input::NodeInput;

    use super::DerefReads;

    /// A derived node's input, and its body as the rewrite leaves it.
    const CASES: &[(&str, &str, &str)] = &[
        (
            "arithmetic",
            "|count| count.get() + 1 - count.get() * count.get() / 2 % 3",
            "*count.get() + 1 - *count.get() * *count.get() / 2 % 3",
        ),
        (
            "bitwise",
            "|count| count.get() & 1 | count.get() ^ 2 << count.get() >> 1",
            "*count.get() & 1 | *count.get() ^ 2 << *count.get() >> 1",
        ),
        (
            "comparison and logic",
            "|a, b, flag| a.get() == 3 && a.get() < b.get() || !flag.get() && -a.get() > 0 || flag.get()",
            "*a.get() == 3 && *a.get() < *b.get() || !*flag.get() && -*a.get() > 0 || *flag.get()",
        ),
        (
            "compound assignment",
            "|count| { total += count.get(); total <<= count.get(); total = count.get(); }",
            "{ total += *count.get(); total <<= *count.get(); total = count.get(); }",
        ),
        ("cast", "|count| count.get() as u64", "*count.get() as u64"),
        (
            "conditions",
            "|flag| { if flag.get() { 1 } else if (flag.get()) { 2 } else { 3 }; while flag.get() {} }",
            "{ if *flag.get() { 1 } else if (*flag.get()) { 2 } else { 3 }; while *flag.get() {} }",
        ),
        ("guards", "|flag| match x { n if flag.get() => n, _ => 0 }", "match x { n if *flag.get() => n, _ => 0 }"),
        (
            "ranges",
            "|a, b| (0..a.get(), a.get()..=9, (a.get())..n, a.get()..b.get(), ..a.get(), a.get()..)",
            "(0..*a.get(), *a.get()..=9, (*a.get())..n, a.get()..b.get(), ..a.get(), a.get()..)",
        ),
        (
            "scrutinees",
            "|count| { if let Some(n) = count.get() { n } else { match count.get() { n => n } }; \
             while let 0 = count.get() {} }",
            "{ if let Some(n) = count.get() { n } else { match count.get() { n => n } }; \
             while let 0 = count.get() {} }",
        ),
        (
            "let, arguments, statements, fields and returns",
            "|count| { let n = count.get(); f(count.get(), v.push(count.get())); count.get(); \
             (Point { x: count.get() }, [count.get()], (count.get(), 1)); return count.get(); }",
            "{ let n = count.get(); f(count.get(), v.push(count.get())); count.get(); \
             (Point { x: count.get() }, [count.get()], (count.get(), 1)); return count.get(); }",
        ),
        ("tail", "|count| count.get()", "count.get()"),
        ("borrow", "|name| takes(&name.get()) == &name.get()", "takes(&name.get()) == &name.get()"),
        (
            "format arguments",
            "|count| println!(\"{} {x}\", count.get(), x = count.get() + 1)",
            "println!(\"{} {x}\", count.get(), x = *count.get() + 1)",
        ),
        (
            "methods, fields, indexes, calls, `?` and `.await`",
            "|items, pair, f, maybe, fut| { items.get().len() + items.get()[0] + pair.get().0 + f.get()(1) \
             + maybe.get()?; fut.get().await }",
            "{ items.get().len() + items.get()[0] + pair.get().0 + f.get()(1) + maybe.get()?; fut.get().await }",
        ),
        ("already dereferenced", "|count| *count.get() + *(count.get())", "*count.get() + *(count.get())"),
        ("parentheses", "|count| (count.get()) + (count.get()).pow(2)", "(*count.get()) + (count.get()).pow(2)"),
        (
            "a closure parameter shadows",
            "|count| xs.iter().map(|count: &Cell<u32>| count.get() + 1).count() + count.get()",
            "xs.iter().map(|count: &Cell<u32>| count.get() + 1).count() + *count.get()",
        ),
        (
            "a let shadows after its value",
            "|count| { let n = count.get() + 1; let count = cell; count.get() + n }",
            "{ let n = *count.get() + 1; let count = cell; count.get() + n }",
        ),
        (
            "patterns shadow in their scope",
            "|count| { if let Some(count) = x { count.get() + 1 } else { count.get() + 1 }; \
             for count in xs { count.get() + 1; } match y { count => count.get() + 1 } }",
            "{ if let Some(count) = x { count.get() + 1 } else { *count.get() + 1 }; \
             for count in xs { count.get() + 1; } match y { count => count.get() + 1 } }",
        ),
        (
            "closures and async blocks without the name",
            "|count| { let f = || count.get() + 1; let g = async move { count.get() + 1 }; (f, g) }",
            "{ let f = || *count.get() + 1; let g = async move { *count.get() + 1 }; (f, g) }",
        ),
        (
            "emit",
            "|count| (double, kept) { emit { double: count.get() * 2, kept: count.get() } }",
            "{ emit { double: *count.get() * 2, kept: count.get() } }",
        ),
        (
            "sub-nodes",
            "|b.c, r.s as t| b.c.get() + t.get() + b.get() + r.s.get()",
            "*b.c.get() + *t.get() + b.get() + r.s.get()",
        ),
        ("a node under another name", "|a as b, b as a| a.get() + b.get()", "*a.get() + *b.get()"),
        (
            "sub-nodes of sub-nodes",
            "|b.c.d, r.s.t.node.state() as u| b.c.d.get() + b.c.get() + (u.get() == r.s.t.get())",
            "*b.c.d.get() + b.c.get() + (*u.get() == r.s.t.get())",
        ),
        (
            "other handles and other reads",
            "|count| other.get() + count.try_get().unwrap() + f(count) + count.accessor().get()",
            "other.get() + count.try_get().unwrap() + f(count) + count.accessor().get()",
        ),
        (
            "a nested node! reads its own",
            "|count| node!(|count| count.get() + outer.get())",
            "node!(|count| count.get() + outer.get())",
        ),
        (
            "vec!, assert! and matches!",
            "|count, flag| { assert!(count.get() > 0); vec![count.get() + 1; 2]; vec![count.get(); 2]; \
             matches!(count.get(), n if n > count.get() && flag.get()) }",
            "{ assert!(*count.get() > 0); vec![*count.get() + 1; 2]; vec![count.get(); 2]; \
             matches!(count.get(), n if n > *count.get() && *flag.get()) }",
        ),
        (
            "select!",
            "async |count, flag| tokio::select! { biased; v = rx.recv(), if flag.get() => v + count.get(), \
             else => count.get() }",
            "tokio::select! { biased; v = rx.recv(), if *flag.get() => v + *count.get(), else => count.get() }",
        ),
        (
            "tracing",
            "|count| tracing::info!(target: \"t\", value = count.get() + 1, ?count.get(), \"seen {}\", count.get())",
            "tracing::info!(target: \"t\", value = *count.get() + 1, ?count.get(), \"seen {}\", count.get())",
        ),
        (
            "a let in a macro's arguments shadows inside them alone",
            "|count| { let n = m!(let count = cell; count.get() + 1); let f = m!(let count = cell); count.get() + n }",
            "{ let n = m!(let count = cell; count.get() + 1); let f = m!(let count = cell); *count.get() + n }",
        ),
        (
            // `syn` reads `let ok = a && b` as an expression too, `(let ok = a) && b`, where no `*` would go.
            "a macro's statements that start with a let",
            "|a, b| m!(let ok = a.get() && b.get(); ok)",
            "m!(let ok = *a.get() && *b.get(); ok)",
        ),
        (
            "a macro's let-chain",
            "|a| m!(let Some(x) = find(a.get()) && x > a.get(); x)",
            "m!(let Some(x) = find(a.get()) && x > *a.get(); x)",
        ),
        (
            "a macro's statement whose pattern of both literals matches any bool",
            "|a, b| m!(let x @ (true | false) = a.get() && b.get(); x)",
            "m!(let x @ (true | false) = *a.get() && *b.get(); x)",
        ),
        (
            "a macro's statement that binds either literal",
            "|a, b| m!(let (false | true) = a.get() && b.get(); b)",
            "m!(let (false | true) = *a.get() && *b.get(); b)",
        ),
        ("a macro that does not parse", "|count| html!(<p>{count.get() + 1}</p>)", "html!(<p>{count.get() + 1}</p>)"),
        ("a nested node!", "|count| lithia::node!(count.get() + 1)", "lithia::node!(count.get() + 1)"),
        ("another crate's node!", "|count| other::node!(count.get() + 1)", "other::node!(*count.get() + 1)"),
    ];

    /// The body of a derived node's input after its reads are dereferenced.
    fn rewritten(input: &str) -> String {
        let parsed: NodeInput = syn::parse_str(input).expect("the input parses");
        let Expr::Closure(closure) = &parsed.value else {
            panic!("`{input}` is no derived node");
        };
        let plain: HashSet<String> = parsed.plain_params.clone().unwrap_or_default().into_iter().collect();
        let mut body: Expr = (*closure.body).clone();
        DerefReads::new(&plain, &parsed.paths).visit_expr_mut(&mut body);
        body.to_token_stream().to_string()
    }

    #[test]
    fn reads_are_dereferenced_where_a_ref_cannot_stand() {
        let mut failed: Vec<String> = Vec::new();
        for (name, input, expected) in CASES {
            let expected: String =
                syn::parse_str::<Expr>(expected).expect("the expected body parses").to_token_stream().to_string();
            let got: String = rewritten(input);
            if got != expected {
                failed.push(format!("{name}:\n  got      {got}\n  expected {expected}"));
            }
        }
        assert!(failed.is_empty(), "reads rewritten wrongly:\n{}", failed.join("\n"));
    }
}
