// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Dereferencing a dependency's reads in a body (spec §3.1).

use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{Block, Stmt};

use super::*;
use crate::captures::{Matches, Select, TRACING_MACROS, TracingPart, tracing_parts, tracing_tokens};

/// Rewrites each read of a dependency, `count.get()`, as `*count.get()`, unless a `*`, a method
/// call, a field, an index or a call dereferences it already, or it stands as a statement (spec §3.1).
pub(super) struct DerefReads {
    /// The names the input list brings into the body: plain dependencies and renamed sub-nodes.
    names: HashSet<String>,
    /// The sub-nodes read through their host-node's name, as `b.c`.
    paths: HashSet<(String, String)>,
    /// The names the body binds, by scope; each shadows a dependency of its name.
    scopes: Vec<HashSet<String>>,
    /// How many reads were dereferenced so far.
    rewritten: usize,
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
                    read_paths.insert((path.base.to_string(), path.field.to_string()));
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
        struct Names<'a>(&'a mut HashSet<String>);
        impl<'ast> Visit<'ast> for Names<'_> {
            fn visit_pat_ident(&mut self, binding: &'ast syn::PatIdent) {
                self.0.insert(binding.ident.to_string());
                syn::visit::visit_pat_ident(self, binding);
            }

            fn visit_expr(&mut self, _: &'ast Expr) {}
        }
        if let Some(scope) = self.scopes.last_mut() {
            Names(scope).visit_pat(pat);
        }
    }

    /// Binds the names `pat` introduces and rewrites the reads in its guards, which see them.
    fn pattern(&mut self, pat: &mut Pat) {
        struct Guards<'a>(&'a mut DerefReads);
        impl VisitMut for Guards<'_> {
            fn visit_pat_guard_mut(&mut self, guarded: &mut syn::PatGuard) {
                self.visit_pat_mut(&mut guarded.pat);
                self.0.visit_expr_mut(&mut guarded.guard);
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
        match ungrouped(&call.receiver) {
            Expr::Path(path) => {
                let name: &Ident = single_name(path)?;
                (self.names.contains(&name.to_string()) && !self.bound(&name.to_string())).then(|| name.span())
            }
            Expr::Field(field) => {
                let (Expr::Path(path), syn::Member::Named(member)) = (ungrouped(&field.base), &field.member) else {
                    return None;
                };
                let base: &Ident = single_name(path)?;
                let key: (String, String) = (base.to_string(), member.to_string());
                (self.paths.contains(&key) && !self.bound(&key.0)).then(|| base.span())
            }
            _ => None,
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

    /// Replaces the read `expr` with `*expr`, in parentheses where a postfix operator follows.
    fn deref(&mut self, expr: &mut Expr, span: Span, parenthesized: bool) {
        let read: Expr = std::mem::replace(expr, Expr::Verbatim(TokenStream::new()));
        let unary: Expr = Expr::Unary(syn::ExprUnary {
            attrs: Vec::new(),
            op: syn::UnOp::Deref(Token![*](span)),
            expr: Box::new(read),
        });
        *expr = if parenthesized {
            Expr::Paren(syn::ExprParen {
                attrs: Vec::new(),
                paren_token: syn::token::Paren(span),
                expr: Box::new(unary),
            })
        } else {
            unary
        };
        self.rewritten += 1;
    }

    /// Visits what a method call, a field, an index, a call or `*` applies to, which dereferences
    /// a read by itself.
    fn operand(&mut self, expr: &mut Expr) {
        if !self.holds_read(expr) {
            self.visit_expr_mut(expr);
        }
    }

    /// Visits the operand of `?` or `.await`, which bind tighter than `*`.
    fn postfix(&mut self, expr: &mut Expr) {
        match self.read(expr) {
            Some(span) => self.deref(expr, span, true),
            None => self.visit_expr_mut(expr),
        }
    }

    /// Rewrites the reads in a macro's arguments where they parse as the capture analysis reads
    /// them (spec §4.2); a nested `node!` dereferences its own. `statement` for a statement macro.
    fn mac(&mut self, mac: &mut syn::Macro, statement: bool) {
        let name: String =
            mac.path.segments.last().map(|segment: &syn::PathSegment| segment.ident.to_string()).unwrap_or_default();
        if name == "node" {
            return;
        }
        let before: usize = self.rewritten;
        let parsed: Option<TokenStream> = match name.as_str() {
            "matches" => syn::parse2::<Matches>(mac.tokens.clone()).ok().map(|mut matches: Matches| {
                self.visit_expr_mut(&mut matches.value);
                self.push();
                self.pattern(&mut matches.pat);
                if let Some((_, guard)) = &mut matches.guard {
                    self.visit_expr_mut(guard);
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
                        self.visit_expr_mut(condition);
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
            _ if TRACING_MACROS.contains(&name.as_str()) => {
                tracing_parts(mac.tokens.clone()).map(|mut parts: Vec<TracingPart>| {
                    for part in &mut parts {
                        if let TracingPart::Value(_, value) = part {
                            self.visit_expr_mut(value);
                        }
                    }
                    tracing_tokens(&parts)
                })
            }
            _ => None,
        };
        let tokens: Option<TokenStream> = match parsed {
            Some(tokens) => Some(tokens),
            None => self.arguments(mac.tokens.clone(), statement),
        };
        // Tokens print back only where a read changed, so every other macro keeps its own.
        if let Some(tokens) = tokens
            && self.rewritten > before
        {
            mac.tokens = tokens;
        }
    }

    /// Rewrites arguments that are expressions, `value; count` or statements, as the capture
    /// analysis parses other macros' (spec §4.2); `None` if they parse as none of them.
    fn arguments(&mut self, tokens: TokenStream, statement: bool) -> Option<TokenStream> {
        if let Ok(mut args) = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(tokens.clone()) {
            for arg in &mut args {
                self.visit_expr_mut(arg);
            }
            return Some(args.to_token_stream());
        }
        let repeat = |input: ParseStream<'_>| -> syn::Result<(Expr, Token![;], Expr)> {
            Ok((input.parse()?, input.parse()?, input.parse()?))
        };
        if let Ok((mut value, semi, mut count)) = repeat.parse2(tokens.clone()) {
            self.visit_expr_mut(&mut value);
            self.visit_expr_mut(&mut count);
            return Some(quote!(#value #semi #count));
        }
        let mut stmts: Vec<Stmt> = Block::parse_within.parse2(tokens).ok()?;
        // A macro that stands as a statement binds for the statements after it.
        if !statement {
            self.push();
        }
        for stmt in &mut stmts {
            self.visit_stmt_mut(stmt);
        }
        if !statement {
            self.pop();
        }
        Some(quote!(#(#stmts)*))
    }
}

/// The one name a path is, without generics.
fn single_name(path: &syn::ExprPath) -> Option<&Ident> {
    let segments: &Punctuated<syn::PathSegment, Token![::]> = &path.path.segments;
    let plain: bool = path.qself.is_none() && path.path.leading_colon.is_none() && segments.len() == 1;
    (plain && segments[0].arguments.is_none()).then(|| &segments[0].ident)
}

impl VisitMut for DerefReads {
    fn visit_expr_mut(&mut self, expr: &mut Expr) {
        if let Some(span) = self.read(expr) {
            return self.deref(expr, span, false);
        }
        match expr {
            Expr::MethodCall(call) => {
                self.operand(&mut call.receiver);
                for arg in &mut call.args {
                    self.visit_expr_mut(arg);
                }
            }
            Expr::Field(field) => self.operand(&mut field.base),
            Expr::Index(index) => {
                self.operand(&mut index.expr);
                self.visit_expr_mut(&mut index.index);
            }
            Expr::Call(call) => {
                self.operand(&mut call.func);
                for arg in &mut call.args {
                    self.visit_expr_mut(arg);
                }
            }
            Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Deref(_)) => self.operand(&mut unary.expr),
            Expr::Try(attempt) => self.postfix(&mut attempt.expr),
            Expr::Await(awaited) => self.postfix(&mut awaited.base),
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
                self.visit_expr_mut(&mut branch.cond);
                self.visit_block_mut(&mut branch.then_branch);
                self.pop();
                if let Some((_, otherwise)) = &mut branch.else_branch {
                    self.visit_expr_mut(otherwise);
                }
            }
            Expr::While(lp) => {
                self.push();
                self.visit_expr_mut(&mut lp.cond);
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
            // A read standing as a statement drops its value, which needs no dereference.
            Stmt::Expr(expr, Some(_)) if self.holds_read(expr) => {}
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
    use super::*;

    /// A derived node's input, and its body as the rewrite leaves it.
    const CASES: &[(&str, &str, &str)] = &[
        (
            "arithmetic",
            "|count| count.get() + 1 - count.get() * count.get() / 2 % 3",
            "*count.get() + 1 - *count.get() * *count.get() / 2 % 3",
        ),
        (
            "comparison and logic",
            "|a, flag| a.get() == 3 && a.get() < a.get() || !flag.get() && -a.get() > 0",
            "*a.get() == 3 && *a.get() < *a.get() || !*flag.get() && -*a.get() > 0",
        ),
        ("compound assignment", "|count| { total += count.get(); }", "{ total += *count.get(); }"),
        ("ranges", "|count| (0..count.get(), count.get()..=9)", "(0..*count.get(), *count.get()..=9)"),
        (
            "scrutinees",
            "|flag, count| if flag.get() { match count.get() { 0 => 1, n => n } } else { 0 }",
            "if *flag.get() { match *count.get() { 0 => 1, n => n } } else { 0 }",
        ),
        ("arguments", "|count| f(count.get(), v.push(count.get()))", "f(*count.get(), v.push(*count.get()))"),
        ("let and tail", "|count| { let n = count.get(); count.get() }", "{ let n = *count.get(); *count.get() }"),
        (
            "a statement",
            "|count| { count.get(); (count.get()); count.get() }",
            "{ count.get(); (count.get()); *count.get() }",
        ),
        ("struct fields", "|count| (Point { x: count.get(), y: 0 })", "(Point { x: *count.get(), y: 0 })"),
        ("cast", "|count| count.get() as u64", "*count.get() as u64"),
        ("borrow", "|name| takes(&name.get())", "takes(&*name.get())"),
        (
            "format arguments",
            "|count| println!(\"{} {x}\", count.get(), x = count.get())",
            "println!(\"{} {x}\", *count.get(), x = *count.get())",
        ),
        (
            "methods, fields, indexes and calls",
            "|items, pair, f| items.get().len() + items.get()[0] + pair.get().0 + f.get()(1) + items.get().clone()",
            "items.get().len() + items.get()[0] + pair.get().0 + f.get()(1) + items.get().clone()",
        ),
        ("already dereferenced", "|count| *count.get() + *(count.get())", "*count.get() + *(count.get())"),
        ("parentheses", "|count| (count.get()) + (count.get()).pow(2)", "(*count.get()) + (count.get()).pow(2)"),
        (
            "postfix operators",
            "|maybe, fut| { maybe.get()?; fut.get().await }",
            "{ (*maybe.get())?; (*fut.get()).await }",
        ),
        (
            "a closure parameter shadows",
            "|count| xs.iter().map(|count: &Handle| count.get()).count() + count.get()",
            "xs.iter().map(|count: &Handle| count.get()).count() + *count.get()",
        ),
        (
            "a let shadows after its value",
            "|count| { let count = count.get(); let count = other.clone(); count.get() }",
            "{ let count = *count.get(); let count = other.clone(); count.get() }",
        ),
        (
            "patterns shadow in their scope",
            "|count| { if let Some(count) = x { count.get() } else { count.get() }; for count in xs { count.get(); } \
             match y { count => count.get() } }",
            "{ if let Some(count) = x { count.get() } else { *count.get() }; for count in xs { count.get(); } \
             match y { count => count.get() } }",
        ),
        (
            "closures and async blocks without the name",
            "|count| { let f = || count.get(); let g = async move { count.get() + 1 }; (f, g) }",
            "{ let f = || *count.get(); let g = async move { *count.get() + 1 }; (f, g) }",
        ),
        ("emit", "|count| (double) { emit { double: count.get() * 2 } }", "{ emit { double: *count.get() * 2 } }"),
        (
            "sub-nodes",
            "|b.c, r.s as t| b.c.get() + t.get() + b.get() + r.s.get()",
            "*b.c.get() + *t.get() + b.get() + r.s.get()",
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
            "|count| { assert!(count.get() > 0); vec![count.get(); 2]; matches!(count.get(), n if n > count.get()) }",
            "{ assert!(*count.get() > 0); vec![*count.get(); 2]; matches!(*count.get(), n if n > *count.get()) }",
        ),
        (
            "select!",
            "async |count| tokio::select! { biased; v = rx.recv(), if count.get() > 0 => v + count.get(), \
             else => count.get() }",
            "tokio::select! { biased; v = rx.recv(), if *count.get() > 0 => v + *count.get(), else => *count.get() }",
        ),
        (
            "tracing",
            "|count| tracing::info!(target: \"t\", value = %count.get(), ?count.get(), \"seen {}\", count.get())",
            "tracing::info!(target: \"t\", value = % *count.get(), ? *count.get(), \"seen {}\", *count.get())",
        ),
        ("a macro that does not parse", "|count| html!(<p>{count.get()}</p>)", "html!(<p>{count.get()}</p>)"),
    ];

    /// The body of a derived node's input after its reads are dereferenced.
    fn rewritten(input: &str) -> String {
        let parsed: NodeInput = syn::parse_str(input).expect("the input parses");
        let Expr::Closure(closure) = &parsed.value else {
            panic!("`{input}` is no derived node");
        };
        let plain: HashSet<String> = parsed.plain.clone().unwrap_or_default().into_iter().collect();
        let mut body: Expr = (*closure.body).clone();
        DerefReads::new(&plain, &parsed.paths).visit_expr_mut(&mut body);
        body.to_token_stream().to_string()
    }

    #[test]
    fn reads_of_dependencies_are_dereferenced() {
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
