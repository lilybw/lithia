// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Free-identifier analysis for automatic capture (spec §4.2).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use proc_macro2::{Ident, Span, TokenStream, TokenTree};
use syn::buffer::Cursor;
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Block, Expr, Macro, Pat, Stmt, Token};

use lithia_parsing::input::NodeInput;
use lithia_parsing::macros::{
    KnownMacro, MacroArguments, Matches, Select, TracingPart, is_node_macro, known, macro_name, tracing_parts,
};
use lithia_parsing::syntax::{imported_names, pattern_names, single_name, ungroup_all};

mod self_;

pub(crate) use self_::RewriteSelf;

/// Keywords a token walk never takes for a name.
const KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
    "for", "gen", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
    "static", "struct", "super", "trait", "true", "try", "type", "unsafe", "use", "where", "while", "yield",
];

/// The named fields that follow a captured name, as in `state.rows.selected`.
pub(crate) type FieldPath = Vec<Ident>;
/// The names bound in one block scope.
type Bindings = HashSet<String>;

/// How the analysis read a macro's arguments: which string of theirs it scanned for inline names, and whether it
/// reads the macros they call (spec §4.2).
#[derive(Clone, Copy)]
enum ArgumentReading {
    /// As tokens alone: no string in them is scanned, and no macro they call is read.
    Tokens,
    /// As code, with where among the macro's token trees the string it scanned stands, if it scanned one.
    Code { format_string_at: Option<usize> },
}

/// Collects free, lowercase identifiers in expression position, in first-use order.
#[derive(Default)]
pub(crate) struct CaptureAnalyzer {
    scopes: Vec<Bindings>,
    seen: HashSet<String>,
    pub(crate) found: Vec<Ident>,
    /// The free names called as functions, which are no captures.
    pub(crate) called: Vec<Ident>,
    pub(crate) uses_self: bool,
    /// What the values of the keys among a macro's tokens name, as in `"id": user.id`, for `compared` alone.
    after_a_key: Vec<(FieldPath, bool)>,
    /// Whether a macro's arguments were read as tokens alone, where a name after a `:` is no capture.
    pub(crate) read_as_tokens: bool,
    /// How each captured name, `self` included, is used.
    uses: HashMap<String, Uses>,
    /// Depth of macros the analysis cannot see into; every use inside one may write.
    opaque: u32,
    /// Depth of what the code evaluating the expression leaves alone: async blocks, each run once it is polled, and
    /// handles it only writes.
    unevaluated: u32,
}

/// The uses of one captured name.
#[derive(Default)]
struct Uses {
    /// Used other than through a field path.
    direct: bool,
    /// Used directly other than to read it.
    written: bool,
    /// Field paths used, each with whether a use of it may write.
    paths: Vec<(FieldPath, bool)>,
    /// Those of them the code that evaluates the expression uses, other than to write them.
    evaluated_paths: Vec<FieldPath>,
    /// Used by the code that evaluates the expression, other than to write it.
    evaluated: bool,
}

/// How a capture's handles are classified for writer edges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CaptureClass {
    /// A handle the body only reads.
    ReadOnly,
    /// Everything recorded inside it may be written.
    Write,
    /// Used only through field paths; each path that may write, by its fields.
    Paths { all: Vec<FieldPath>, written: Vec<FieldPath> },
}

/// Methods that only read a handle.
const READ_METHODS: &[&str] = &["get", "try_get", "changes", "accessor"];

/// Methods that only write a handle; `update` and `modify` hand its value on, which is a read.
const WRITE_METHODS: &[&str] = &["set", "try_set"];

/// Methods of a handle's `node` that only read the handle: `x.node.state()` reads `x`; `handle()` lends what may
/// write (spec §3.3).
const NODE_READS: &[&str] = &["get", "try_get", "changes", "site", "state", "error", "id", "subtle_names"];

/// Whether a name is lowercase in the capture rule's sense: not a constant, type or variant. Leading
/// underscores are skipped, so `_LIMIT` is a constant and `_count` a variable.
fn is_lowercase(name: &str) -> bool {
    let name: &str = name.strip_prefix("r#").unwrap_or(name);
    if name == "_" || name == "self" || name == "crate" || name == "super" {
        return false;
    }
    match name.trim_start_matches('_').chars().next() {
        Some(first) => first.is_lowercase() || first.is_ascii_digit(),
        None => true,
    }
}

impl CaptureAnalyzer {
    pub(crate) fn new() -> CaptureAnalyzer {
        CaptureAnalyzer { scopes: vec![HashSet::new()], ..CaptureAnalyzer::default() }
    }

    fn is_bound(&self, name: &str) -> bool {
        self.scopes.iter().any(|scope: &Bindings| scope.contains(name))
    }

    pub(crate) fn bind(&mut self, name: &Ident) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string());
        }
    }

    pub(crate) fn push(&mut self) {
        self.scopes.push(HashSet::new());
    }

    pub(crate) fn pop(&mut self) {
        self.scopes.pop();
    }

    /// Records `ident` as captured if it is free and lowercase; the use may write it.
    pub(crate) fn use_ident(&mut self, ident: &Ident) {
        if let Some(uses) = self.capture(ident) {
            uses.direct = true;
            uses.written = true;
        }
    }

    /// Records `ident` as captured, used only to read it.
    pub(crate) fn read_ident(&mut self, ident: &Ident) {
        if self.opaque > 0 {
            return self.use_ident(ident);
        }
        if let Some(uses) = self.capture(ident) {
            uses.direct = true;
        }
    }

    /// Records a use of the field path `base.fields…`; `read` when the use only reads it.
    fn path_use(&mut self, base: &Ident, fields: FieldPath, read: bool) {
        let written: bool = !read || self.opaque > 0;
        let evaluated: bool = self.unevaluated == 0;
        if let Some(uses) = self.capture(base) {
            uses.evaluated_paths.extend(evaluated.then(|| fields.clone()));
            match uses.paths.iter_mut().find(|(known, _): &&mut (FieldPath, bool)| *known == fields) {
                Some((_, was)) => *was |= written,
                None => uses.paths.push((fields, written)),
            }
        }
    }

    /// How a captured name (or `self`) is classified.
    pub(crate) fn class(&self, name: &str) -> CaptureClass {
        let Some(uses) = self.uses.get(name) else {
            return CaptureClass::ReadOnly;
        };
        if uses.direct || uses.paths.is_empty() {
            let written: bool = uses.written || uses.paths.iter().any(|(_, written): &(FieldPath, bool)| *written);
            return if written { CaptureClass::Write } else { CaptureClass::ReadOnly };
        }
        CaptureClass::Paths {
            all: uses.paths.iter().map(|(fields, _): &(FieldPath, bool)| fields.clone()).collect(),
            written: uses
                .paths
                .iter()
                .filter(|(_, written): &&(FieldPath, bool)| *written)
                .map(|(fields, _): &(FieldPath, bool)| fields.clone())
                .collect(),
        }
    }

    /// What a keyed node compares of what is captured, `self` last, each with whether the code evaluating the expression
    /// may use its value: a name used only through field paths by those, any other name whole (spec §4.7).
    pub(crate) fn compared(&self) -> Vec<(FieldPath, bool)> {
        let own: Option<Ident> = self.uses_self.then(|| Ident::new("self", Span::call_site()));
        let mut compared: Vec<(FieldPath, bool)> = Vec::new();
        for name in self.found.iter().chain(&own) {
            let uses: &Uses = &self.uses[&name.to_string()];
            // Tokens may name more of it than was seen.
            if uses.direct || self.read_as_tokens {
                compared.push((vec![name.clone()], uses.evaluated));
                continue;
            }
            compared.extend(uses.paths.iter().map(|(fields, _): &(FieldPath, bool)| {
                let path: FieldPath = [std::slice::from_ref(name), fields].concat();
                (path, uses.evaluated_paths.contains(fields))
            }));
        }
        // Last, as a load goes by the first that its expression names.
        [compared, self.after_a_key.clone()].concat()
    }

    fn capture(&mut self, ident: &Ident) -> Option<&mut Uses> {
        let name: String = ident.to_string();
        if name == "self" {
            self.uses_self = true;
        } else if !is_lowercase(&name) || self.is_bound(&name) || (self.opaque > 0 && name == "null") {
            return None;
        } else if self.seen.insert(name.clone()) {
            self.found.push(ident.clone());
        }
        let uses: &mut Uses = self.uses.entry(name).or_default();
        uses.evaluated |= self.unevaluated == 0;
        Some(uses)
    }

    /// A field path: a captured name, or `self`, followed by named fields only; read through parentheses and the
    /// invisible group a `macro_rules!` expression arrives in.
    fn field_path(expr: &Expr) -> Option<(&Ident, FieldPath)> {
        match expr {
            Expr::Field(field) => {
                let syn::Member::Named(member) = &field.member else {
                    return None;
                };
                let (base, mut fields): (&Ident, FieldPath) = match ungroup_all(&field.base) {
                    Expr::Field(_) => CaptureAnalyzer::field_path(&field.base)?,
                    other => (CaptureAnalyzer::bare_name(other)?, Vec::new()),
                };
                fields.push(member.clone());
                Some((base, fields))
            }
            Expr::Paren(paren) => CaptureAnalyzer::field_path(&paren.expr),
            Expr::Group(group) => CaptureAnalyzer::field_path(&group.expr),
            _ => None,
        }
    }

    /// The single name an expression is, if it is a bare path.
    fn bare_name(expr: &Expr) -> Option<&Ident> {
        match ungroup_all(expr) {
            Expr::Path(path) => single_name(path),
            Expr::Paren(paren) => CaptureAnalyzer::bare_name(&paren.expr),
            _ => None,
        }
    }

    /// Visits `expr` as a read: a bare name or field path, or a read method call on one, counts as a read.
    fn read_expr(&mut self, expr: &Expr) {
        if let Some(ident) = CaptureAnalyzer::bare_name(expr) {
            return self.read_ident(ident);
        }
        if let Some((base, fields)) = CaptureAnalyzer::field_path(expr) {
            return self.path_use(base, fields, true);
        }
        self.expr(expr)
    }

    pub(crate) fn expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Path(path) => {
                if let Some(name) = single_name(path) {
                    self.use_ident(name);
                }
            }
            Expr::Call(call) => {
                // A function called by its path is no capture.
                match ungroup_all(&call.func) {
                    Expr::Path(function) => self.called.extend(
                        single_name(function).filter(|name: &&Ident| !self.is_bound(&name.to_string())).cloned(),
                    ),
                    _ => self.expr(&call.func),
                }
                for arg in &call.args {
                    self.expr(arg);
                }
            }
            Expr::MethodCall(call) => {
                let method: String = call.method.to_string();
                // A method of a handle's `node` is a use of the handle: `x.node.get()` reads `x`, `x.node.set(v)`
                // may write it, as `x.get()` and `x.set(v)` do.
                let (handle, read_methods): (&Expr, &[&str]) = match ungroup_all(&call.receiver) {
                    Expr::Field(field) if matches!(&field.member, syn::Member::Named(member) if member == "node") => {
                        (&field.base, NODE_READS)
                    }
                    _ => (&call.receiver, READ_METHODS),
                };
                if call.args.is_empty() && read_methods.contains(&method.as_str()) {
                    self.read_expr(handle);
                } else {
                    let only_writes: bool = WRITE_METHODS.contains(&method.as_str())
                        && (CaptureAnalyzer::bare_name(handle).is_some()
                            || CaptureAnalyzer::field_path(handle).is_some());
                    self.unevaluated += u32::from(only_writes);
                    self.expr(handle);
                    self.unevaluated -= u32::from(only_writes);
                }
                for arg in &call.args {
                    self.expr(arg);
                }
            }
            Expr::Field(field) => match CaptureAnalyzer::field_path(expr) {
                Some((base, fields)) => self.path_use(base, fields, false),
                None => self.expr(&field.base),
            },
            Expr::Closure(closure) => {
                self.push();
                for input in &closure.inputs {
                    self.pat(input);
                }
                self.expr(&closure.body);
                self.pop();
            }
            Expr::Block(block) => self.block(&block.block),
            Expr::Async(block) => {
                self.unevaluated += 1;
                self.block(&block.block);
                self.unevaluated -= 1;
            }
            Expr::Unsafe(block) => self.block(&block.block),
            Expr::Const(block) => self.block(&block.block),
            Expr::TryBlock(block) => self.block(&block.block),
            Expr::Let(binding) => {
                self.expr(&binding.expr);
                self.pat(&binding.pat);
            }
            Expr::If(branch) => {
                self.push();
                self.expr(&branch.cond);
                self.block(&branch.then_branch);
                self.pop();
                if let Some((_, otherwise)) = &branch.else_branch {
                    self.expr(otherwise);
                }
            }
            Expr::While(lp) => {
                self.push();
                self.expr(&lp.cond);
                self.block(&lp.body);
                self.pop();
            }
            Expr::ForLoop(lp) => {
                self.expr(&lp.expr);
                self.push();
                self.pat(&lp.pat);
                self.block(&lp.body);
                self.pop();
            }
            Expr::Loop(lp) => self.block(&lp.body),
            Expr::Match(matched) => {
                self.expr(&matched.expr);
                for arm in &matched.arms {
                    self.push();
                    self.pat(&arm.pat);
                    self.expr(&arm.body);
                    self.pop();
                }
            }
            Expr::Macro(mac) => self.mac(&mac.mac, false),
            Expr::Struct(lit) => {
                for field in &lit.fields {
                    self.expr(&field.expr);
                }
                if let Some(rest) = &lit.rest {
                    self.expr(rest);
                }
            }
            Expr::Assign(assign) => {
                self.expr(&assign.left);
                self.expr(&assign.right);
            }
            Expr::Binary(binary) => {
                self.expr(&binary.left);
                self.expr(&binary.right);
            }
            Expr::Unary(unary) => self.expr(&unary.expr),
            Expr::Index(index) => {
                self.expr(&index.expr);
                self.expr(&index.index);
            }
            Expr::Range(range) => {
                if let Some(start) = &range.start {
                    self.expr(start);
                }
                if let Some(end) = &range.end {
                    self.expr(end);
                }
            }
            Expr::Reference(reference) => self.expr(&reference.expr),
            Expr::RawAddr(raw) => self.expr(&raw.expr),
            Expr::Paren(paren) => self.expr(&paren.expr),
            Expr::Group(group) => self.expr(&group.expr),
            Expr::Tuple(tuple) => {
                for elem in &tuple.elems {
                    self.expr(elem);
                }
            }
            Expr::Array(array) => {
                for elem in &array.elems {
                    self.expr(elem);
                }
            }
            Expr::Repeat(repeat) => {
                self.expr(&repeat.expr);
                self.expr(&repeat.len);
            }
            Expr::Return(ret) => {
                if let Some(value) = &ret.expr {
                    self.expr(value);
                }
            }
            Expr::Break(brk) => {
                if let Some(value) = &brk.expr {
                    self.expr(value);
                }
            }
            Expr::Cast(cast) => self.expr(&cast.expr),
            Expr::Try(attempt) => self.expr(&attempt.expr),
            Expr::Await(awaited) => self.expr(&awaited.base),
            _ => {}
        }
    }

    pub(crate) fn block(&mut self, block: &Block) {
        self.push();
        // Items are visible throughout their block.
        for stmt in &block.stmts {
            if let Stmt::Item(item) = stmt {
                self.item_name(item);
            }
        }
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
        self.pop();
    }

    fn item_name(&mut self, item: &syn::Item) {
        match item {
            syn::Item::Fn(f) => self.bind(&f.sig.ident),
            syn::Item::Const(c) => self.bind(&c.ident),
            syn::Item::Static(s) => self.bind(&s.ident),
            syn::Item::Use(import) => {
                imported_names(import).iter().for_each(|(name, _): &(&Ident, String)| self.bind(name));
            }
            _ => {}
        }
    }

    pub(crate) fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::Local(local) => {
                if let Some(init) = &local.init {
                    self.expr(&init.expr);
                    if let Some((_, diverge)) = &init.diverge {
                        self.expr(diverge);
                    }
                }
                self.pat(&local.pat);
            }
            Stmt::Item(_) => {}
            Stmt::Expr(expr, _) => self.expr(expr),
            Stmt::Macro(mac) => self.mac(&mac.mac, true),
        }
    }

    /// Binds every name a pattern introduces, then visits its guards, which see them.
    pub(crate) fn pat(&mut self, pat: &Pat) {
        struct Guards<'a>(&'a mut CaptureAnalyzer);
        impl<'ast> Visit<'ast> for Guards<'_> {
            fn visit_pat_guard(&mut self, guarded: &'ast syn::PatGuard) {
                self.visit_pat(&guarded.pat);
                self.0.expr(&guarded.guard);
            }

            fn visit_expr(&mut self, _: &'ast Expr) {}
        }
        pattern_names(pat).iter().for_each(|name: &Ident| self.bind(name));
        Guards(self).visit_pat(pat);
    }

    /// Visits a macro call. A `let` in its arguments binds inside them alone, unless it stands as a `statement`, whose
    /// bindings reach the statements after it, as `tokio::pin!`'s do (spec §4.2).
    fn mac(&mut self, mac: &Macro, statement: bool) {
        if !statement {
            self.push();
        }
        self.mac_arguments(mac);
        if !statement {
            self.pop();
        }
    }

    /// Visits a macro's arguments as the analysis reads that macro's, and returns how it read them.
    fn mac_arguments(&mut self, mac: &Macro) -> ArgumentReading {
        let found: Option<&KnownMacro> = known(&mac.path);
        let read: Option<ArgumentReading> = match macro_name(&mac.path).as_str() {
            _ if is_node_macro(&mac.path) => {
                syn::parse2::<NodeInput>(mac.tokens.clone()).ok().map(|nested: NodeInput| {
                    crate::node::visit_captures(&nested, self);
                    ArgumentReading::Code { format_string_at: None }
                })
            }
            "matches" => self.matches_mac(mac).then_some(ArgumentReading::Code { format_string_at: None }),
            "select" => self.select_mac(mac).then_some(ArgumentReading::Code { format_string_at: None }),
            _ => match found {
                Some(KnownMacro { tracing: true, .. }) => self.tracing_mac(mac),
                Some(KnownMacro { formats_at: Some(at), .. }) => self.format_mac(mac, *at),
                _ => None,
            },
        };
        if let Some(reading) = read {
            return reading;
        }
        if found.is_some_and(|known: &KnownMacro| known.transparent) {
            return self.opaque_mac(mac);
        }
        // Other macros: best effort, and every use inside may write.
        self.opaque += 1;
        let reading: ArgumentReading = self.opaque_mac(mac);
        self.opaque -= 1;
        reading
    }

    /// Arguments that are expressions, only read, with the format string that is argument `at` scanned for inline
    /// names; `None` if they do not parse.
    fn format_mac(&mut self, mac: &Macro, at: usize) -> Option<ArgumentReading> {
        let args: Punctuated<Expr, Token![,]> = Punctuated::parse_terminated.parse2(mac.tokens.clone()).ok()?;
        let mut named: HashSet<String> = HashSet::new();
        for arg in &args {
            if let Expr::Assign(assign) = arg
                && let Expr::Path(path) = &*assign.left
                && let Some(ident) = path.path.get_ident()
            {
                named.insert(ident.to_string());
                self.read_expr(&assign.right);
                continue;
            }
            self.read_expr(arg);
        }
        let format_string_at: Option<usize> = self.scan_format(&mac.tokens, &args, Some(at), &named);
        Some(ArgumentReading::Code { format_string_at })
    }

    /// Reads the names a format string uses inline, the argument `at` or else the first string literal of `args`, and
    /// returns where it stands among the trees of `tokens`, which `args` were parsed from.
    fn scan_format(
        &mut self,
        tokens: &TokenStream,
        args: &Punctuated<Expr, Token![,]>,
        at: Option<usize>,
        named: &HashSet<String>,
    ) -> Option<usize> {
        let argument: usize = at.or_else(|| args.iter().position(|arg: &Expr| string_literal(arg).is_some()))?;
        let text: &syn::LitStr = args.iter().nth(argument).and_then(string_literal)?;
        for name in inline_args(&text.value()) {
            if !named.contains(&name) {
                self.read_ident(&Ident::new(&name, text.span()));
            }
        }
        argument_starts(tokens).get(argument).copied()
    }

    /// `matches!(value, pattern if guard)`: the guard sees the pattern's bindings.
    fn matches_mac(&mut self, mac: &Macro) -> bool {
        let Ok(matches) = syn::parse2::<Matches>(mac.tokens.clone()) else {
            return false;
        };
        self.expr(&matches.value);
        self.push();
        self.pat(&matches.pat);
        if let Some((_, guard)) = &matches.guard {
            self.expr(guard);
        }
        self.pop();
        true
    }

    /// `tokio::select!` and `futures::select!`: `pattern = future [, if condition] => handler`, with
    /// `else`, `default` or `complete` arms; each handler sees its pattern's bindings.
    fn select_mac(&mut self, mac: &Macro) -> bool {
        let Ok(select) = syn::parse2::<Select>(mac.tokens.clone()) else {
            return false;
        };
        for arm in &select.arms {
            if let Some(future) = &arm.future {
                self.expr(future);
            }
            if let Some((_, _, condition)) = &arm.condition {
                self.expr(condition);
            }
            self.push();
            if let Some(pat) = &arm.pat {
                self.pat(pat);
            }
            self.expr(&arm.handler);
            self.pop();
        }
        true
    }

    /// `tracing`'s fields: `name = %value`, `?value`, `target: …`, then a format string and its
    /// arguments; everything is only read. `None` if a part does not parse.
    fn tracing_mac(&mut self, mac: &Macro) -> Option<ArgumentReading> {
        let parts: Vec<TracingPart> = tracing_parts(mac.tokens.clone())?;
        for part in &parts {
            match part {
                TracingPart::Value(_, value) => self.read_expr(value),
                TracingPart::Message(text) => {
                    for name in inline_args(&text.value()) {
                        self.read_ident(&Ident::new(&name, text.span()));
                    }
                }
                TracingPart::Empty => {}
            }
        }
        Some(ArgumentReading::Code { format_string_at: lone_string_at(&mac.tokens) })
    }

    fn opaque_mac(&mut self, mac: &Macro) -> ArgumentReading {
        match MacroArguments::read(&mac.tokens) {
            Some(MacroArguments::Expressions(args)) => {
                args.iter().for_each(|arg: &Expr| self.expr(arg));
                // A macro known to format nothing keeps its strings as text (spec §4.2).
                let formats_nothing: bool = known(&mac.path).is_some_and(KnownMacro::formats_nothing);
                let format_string_at: Option<usize> = match formats_nothing {
                    true => None,
                    false => self.scan_format(&mac.tokens, &args, None, &HashSet::new()),
                };
                ArgumentReading::Code { format_string_at }
            }
            Some(MacroArguments::Repeat(value, _, count)) => {
                self.expr(&value);
                self.expr(&count);
                ArgumentReading::Code { format_string_at: None }
            }
            Some(MacroArguments::Statements(stmts)) => {
                stmts.iter().for_each(|stmt: &Stmt| self.stmt(stmt));
                ArgumentReading::Code { format_string_at: None }
            }
            // Unparsable: every name that could be a variable is taken for one the macro may write.
            None => {
                self.read_as_tokens = true;
                self.opaque += 1;
                self.token_walk(mac.tokens.clone(), true);
                self.opaque -= 1;
                ArgumentReading::Tokens
            }
        }
    }

    /// Takes every free lowercase name in `tokens` that is not a field, method, path segment, macro
    /// name, label, keyword or binding's type annotation for a use that may write; with `keys`, reads those too.
    fn token_walk(&mut self, tokens: TokenStream, keys: bool) {
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        // Where the last key's value ends, whose own keys were read with it, by the names it binds.
        let mut read_to: usize = 0;
        for (index, tree) in trees.iter().enumerate() {
            match tree {
                TokenTree::Group(group) => self.token_walk(group.stream(), keys && index >= read_to),
                // The value of a key, which a keyed node is compared by though the body doesn't capture it.
                TokenTree::Literal(key)
                    if keys && key.to_string().contains('"') && trees.get(index + 1).and_then(punct) == Some(':') =>
                {
                    let value = |input: ParseStream<'_>| Ok((input.parse::<Expr>()?, input.parse::<TokenStream>()?));
                    if let Ok((value, rest)) = value.parse2(trees[index + 2..].iter().cloned().collect()) {
                        read_to = trees.len() - rest.into_iter().count();
                        let (scopes, unevaluated): (Vec<Bindings>, u32) = (self.scopes.clone(), self.unevaluated);
                        let mut read: CaptureAnalyzer =
                            CaptureAnalyzer { scopes, unevaluated, opaque: 1, ..CaptureAnalyzer::default() };
                        read.expr(&value);
                        self.after_a_key.extend(read.compared());
                    }
                }
                TokenTree::Ident(ident) => {
                    let before: Option<char> = index.checked_sub(1).and_then(|at: usize| punct(&trees[at]));
                    let after: Option<&TokenTree> = trees.get(index + 1);
                    let named_after: bool = matches!(after.and_then(punct), Some('!' | ':'));
                    let skip: bool = matches!(before, Some('.' | ':' | '\''))
                        || named_after
                        || KEYWORDS.contains(&ident.to_string().as_str());
                    if !skip {
                        self.use_ident(ident);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Where among the trees of `tokens`, expressions between commas, each expression starts: a comma inside one, as a
/// turbofish's, is none between them.
fn argument_starts(tokens: &TokenStream) -> Vec<usize> {
    let starts = |input: ParseStream<'_>| -> syn::Result<Vec<usize>> {
        let mut found: Vec<usize> = Vec::new();
        // One cursor follows the parser, tree by tree, so each tree is counted once.
        let mut counted: Cursor<'_> = input.cursor();
        let mut trees: usize = 0;
        while !input.is_empty() {
            while counted < input.cursor() {
                let Some((_, next)) = counted.token_tree() else { break };
                counted = next;
                trees += 1;
            }
            found.push(trees);
            input.parse::<Expr>()?;
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(found)
    };
    starts.parse2(tokens.clone()).unwrap_or_default()
}

/// Where among the trees of `tokens` the first string literal stands that is all there is between its commas, as
/// `tracing`'s message is.
fn lone_string_at(tokens: &TokenStream) -> Option<usize> {
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let bounds = |at: Option<usize>| -> bool {
        at.and_then(|at: usize| trees.get(at)).is_none_or(|tree: &TokenTree| punct(tree) == Some(','))
    };
    (0..trees.len()).find(|&at: &usize| {
        matches!(trees[at], TokenTree::Literal(_))
            && syn::parse2::<syn::LitStr>(trees[at].clone().into()).is_ok()
            && bounds(at.checked_sub(1))
            && bounds(Some(at + 1))
    })
}

fn string_literal(expr: &Expr) -> Option<&syn::LitStr> {
    match expr {
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(text), .. }) => Some(text),
        _ => None,
    }
}

fn punct(tree: &TokenTree) -> Option<char> {
    match tree {
        TokenTree::Punct(p) => Some(p.as_char()),
        _ => None,
    }
}

/// Where `text`, a format string or the literal that writes it, names a value inline: `{name}`, `{name:…}`, and
/// a width or precision, `name$` (spec §4.2).
fn inline_names(text: &str) -> Vec<Range<usize>> {
    let bytes: &[u8] = text.as_bytes();
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i: usize = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' if bytes.get(i + 1) == Some(&b'{') => i += 2,
            b'}' if bytes.get(i + 1) == Some(&b'}') => i += 2,
            b'{' => {
                let Some(close) = text[i + 1..].find('}') else {
                    break;
                };
                let inner: &str = &text[i + 1..i + 1 + close];
                let (name, spec): (&str, &str) = inner.split_once(':').unwrap_or((inner, ""));
                let name_at: usize = i + 1 + name.len() - name.trim_start().len();
                out.push(name_at..name_at + name.trim().len());
                // Width and precision may name arguments too: `{:>width$}`, `{:.prec$}`.
                let spec_at: usize = i + 1 + close - spec.len();
                for (end, _) in spec.match_indices('$') {
                    let run: usize =
                        spec[..end].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_').len();
                    // A `0` before a width is its flag, and no name starts with a digit.
                    let length: usize = spec[run..end].trim_start_matches(|c: char| c.is_ascii_digit()).len();
                    out.push(spec_at + end - length..spec_at + end);
                }
                i += close + 2;
            }
            _ => i += 1,
        }
    }
    out
}

/// The names a format string uses inline that may be captured, each once.
pub(crate) fn inline_args(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    inline_names(text).into_iter().for_each(|at: Range<usize>| push_name(&mut out, &text[at]));
    out
}

fn push_name(out: &mut Vec<String>, name: &str) {
    let valid: bool = name.chars().next().is_some_and(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c: char| c.is_ascii_alphanumeric() || c == '_');
    // `{self}` names the receiver, which a body captures as a clone.
    if valid && (is_lowercase(name) || name == "self") && !out.iter().any(|existing: &String| existing == name) {
        out.push(name.to_string());
    }
}

#[cfg(test)]
mod tests {
    use proc_macro2::{Delimiter, Group, Ident, Span, TokenStream};
    use quote::{ToTokens, quote};
    use syn::Expr;

    use super::{CaptureAnalyzer, CaptureClass, FieldPath, inline_args};

    #[test]
    fn what_an_async_block_uses_and_what_is_only_written_is_not_evaluated() {
        let compared = |block: &str| -> Vec<(String, bool)> {
            let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
            captures.expr(&syn::parse_str(block).unwrap());
            let written = |path: FieldPath| path.iter().map(Ident::to_string).collect::<Vec<String>>().join(".");
            captures.compared().into_iter().map(|(path, by): (FieldPath, bool)| (written(path), by)).collect()
        };
        let of = |all: &[(&str, bool)]| -> Vec<(String, bool)> {
            all.iter().map(|(path, by): &(&str, bool)| ((*path).to_owned(), *by)).collect()
        };
        assert_eq!(
            compared("{ a.get(); n.set(1); s.n.node.set(f); load(async move { b.get(); a.get(); self.c.get() }) }"),
            of(&[("a", true), ("n", false), ("s.n", false), ("f", true), ("b", false), ("self.c", false)])
        );
        assert_eq!(
            compared("{ self.saved.set(1); self.c.get(); app.user.id; whole.id; pass(whole) }"),
            of(&[("app.user.id", true), ("whole", true), ("self.saved", false), ("self.c", true)])
        );
        assert_eq!(compared("{ a.b.get(); json!({ \"id\": a.c }) }"), of(&[("a", true), ("a.c", true)]));
        assert_eq!(
            compared(
                "json!({ \"a\": a[0], \"b\": f(null), \"c\": m::g(), \"d\": null, \"e\": [self.e, 2], 1: h, k: i })"
            ),
            of(&[("a", true), ("self.e", true)])
        );
    }

    fn captured(src: &str) -> Vec<String> {
        let expr: Expr = syn::parse_str(src).expect("parses");
        let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
        captures.expr(&expr);
        captures.found.iter().map(|i: &Ident| i.to_string()).collect()
    }

    #[test]
    fn collects_free_lowercase_names() {
        assert_eq!(captured("json!({ \"id\": id, \"ids\": [other, null] })"), vec!["other"]);
        assert_eq!(captured("(json!([null, id]), json!(null))"), vec!["id"]);
        assert_eq!(captured("a.get() + b * MAX"), vec!["a", "b"]);
        assert_eq!(captured("{ let x = y; x + z }"), vec!["y", "z"]);
        assert_eq!(captured("max(a, b)"), vec!["a", "b"]);
        assert_eq!(captured("|n: &u32| n + k"), vec!["k"]);
        assert_eq!(captured("for i in 1..=*count.get() { log(i); }"), vec!["count"]);
        assert_eq!(captured("match v { Some(x) => x, None => d }"), vec!["v", "d"]);
        assert_eq!(captured("Point { x, y: w }"), vec!["x", "w"]);
    }

    #[test]
    fn scans_format_strings() {
        assert_eq!(captured("println!(\"{count} {other:?} {0} {{lit}}\", x)"), vec!["x", "count", "other"]);
        assert_eq!(captured("format!(\"{v}\", v = w)"), vec!["w"]);
    }

    #[test]
    fn sees_into_nested_effects() {
        assert_eq!(captured("Some(node!(|n| n.update(|v: &u32| v + 1)))"), vec!["n"]);
        assert_eq!(captured("node!(async |id| { cache.set(id.get()); })"), vec!["id", "cache"]);
    }

    #[test]
    fn reads_into_lithias_node_only() {
        // Another crate's `node!` is a macro it cannot read, where every use may write (spec §4.3).
        assert_eq!(classes("lithia::node!(|a| *a.get() + 1)"), vec![("a".into(), CaptureClass::ReadOnly)]);
        assert_eq!(classes("node!(count.get() + 1)"), vec![("count".into(), CaptureClass::ReadOnly)]);
        assert_eq!(classes("other::node!(count.get() + 1)"), vec![("count".into(), CaptureClass::Write)]);
    }

    #[test]
    fn sees_match_guards() {
        assert_eq!(captured("match x { Some(v) if v > limit.get() => v, w => w }"), vec!["x", "limit"]);
        assert_eq!(classes("match 1 { _ if a.set(1) => 0, _ => 1 }"), vec![("a".into(), CaptureClass::Write)]);
    }

    #[test]
    fn sees_keys_of_nested_effects() {
        // A key closure's parameters name variables of the enclosing body, read by reference.
        assert_eq!(
            captured("node!(|tick| *tick.get(), { key: |row, user| (row.id, user.0) })"),
            vec!["tick", "row", "user"]
        );
        assert_eq!(captured("node!(title.clone(), { key: row.id })"), vec!["title", "row"]);
    }

    #[test]
    fn a_let_in_a_macros_arguments_binds_inside_them_alone() {
        // `value; count` and a lone expression read a `let` as an expression too.
        assert_eq!(captured("{ let x = m!(let y = f(z); y); g(y) }"), vec!["z", "y"]);
        assert_eq!(captured("{ let x = m!(let y = z); g(y) }"), vec!["z", "y"]);
        assert_eq!(captured("{ let x = vec![let y = z; y]; g(y) }"), vec!["z", "y"]);
        // As a statement, a macro binds for the statements after it.
        assert_eq!(captured("{ m!(let y = f(z); y); g(y) }"), vec!["z"]);
    }

    #[test]
    fn a_let_chain_in_a_macros_arguments_binds_for_the_rest_of_it() {
        assert_eq!(captured("m!(let Some(x) = v && x > 1; x)"), vec!["v"]);
        assert_eq!(captured("m!(let (x, _) = v && x > 1 && w; x)"), vec!["v", "w"]);
        // A binding alone may match a `bool`, so it stays a statement, `x` bound only after it.
        assert_eq!(captured("m!(let x = v && x; x)"), vec!["v", "x"]);
    }

    fn classes(src: &str) -> Vec<(String, CaptureClass)> {
        let expr: Expr = syn::parse_str(src).expect("parses");
        let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
        captures.expr(&expr);
        let mut names: Vec<String> = captures.found.iter().map(|i: &Ident| i.to_string()).collect();
        if captures.uses_self {
            names.push("self".to_string());
        }
        names.into_iter().map(|name: String| (name.clone(), captures.class(&name))).collect()
    }

    /// A `$value:expr` fragment as an expansion receives it: inside an invisible group.
    fn fragment(value: TokenStream) -> Group {
        Group::new(Delimiter::None, value)
    }

    #[test]
    fn reads_through_the_group_a_macro_rules_expression_arrives_in() {
        let (count, rows, state): (Group, Group, Group) =
            (fragment(quote!(count)), fragment(quote!(state.rows)), fragment(quote!(state)));
        let node: Group = fragment(quote!(flag.node));
        let twice: Group = fragment(fragment(quote!(label)).into_token_stream());
        let body: Expr = syn::parse2(quote!({
            #count.get();
            #rows.get();
            #state.total.get();
            #node.state();
            println!("{}", #twice);
        }))
        .expect("parses");
        let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
        captures.expr(&body);
        assert_eq!(captures.class("count"), CaptureClass::ReadOnly);
        let paths: Vec<FieldPath> = fields(&[&["rows"], &["total"]]);
        assert_eq!(captures.class("state"), CaptureClass::Paths { all: paths, written: Vec::new() });
        assert_eq!(captures.class("flag"), CaptureClass::ReadOnly);
        assert_eq!(captures.class("label"), CaptureClass::ReadOnly);
    }

    #[test]
    fn a_function_called_through_a_macro_rules_expression_is_no_capture() {
        // `$f(x)` with `$f:expr` captures what `f(x)` does.
        let call: Group = fragment(quote!(helper));
        let body: Expr = syn::parse2(quote!(#call(x))).expect("parses");
        let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
        captures.expr(&body);
        assert_eq!(captures.found.iter().map(Ident::to_string).collect::<Vec<String>>(), ["x"]);
    }

    fn fields(paths: &[&[&str]]) -> Vec<FieldPath> {
        paths
            .iter()
            .map(|path: &&[&str]| path.iter().map(|f: &&str| Ident::new(f, Span::call_site())).collect())
            .collect()
    }

    #[test]
    fn classifies_reads_and_writes() {
        let read: CaptureClass = CaptureClass::ReadOnly;
        let write: CaptureClass = CaptureClass::Write;
        assert_eq!(
            classes("(a.get(), b.try_get(), c.changes(), d.accessor())"),
            vec![
                ("a".into(), read.clone()),
                ("b".into(), read.clone()),
                ("c".into(), read.clone()),
                ("d".into(), read.clone())
            ]
        );
        assert_eq!(
            classes("println!(\"{a} {}\", b.get())"),
            vec![("b".into(), read.clone()), ("a".into(), read.clone())]
        );
        assert_eq!(classes("println!(\"{:?}\", a.set(1))"), vec![("a".into(), write.clone())]);
        assert_eq!(classes("helper(&a)"), vec![("a".into(), write.clone())]);
        assert_eq!(classes("items.get(0).unwrap().set(5)"), vec![("items".into(), write.clone())]);
        assert_eq!(classes("my_macro!(a.get())"), vec![("a".into(), write)]);
        assert_eq!(classes("vec![a.get()]"), vec![("a".into(), read.clone())]);
        assert_eq!(classes("node!(|a| b.get())"), vec![("a".into(), read.clone()), ("b".into(), read)]);
    }

    #[test]
    fn classifies_field_paths() {
        assert_eq!(
            classes("{ self.total.set(1); self.theme.get() }"),
            vec![(
                "self".into(),
                CaptureClass::Paths { all: fields(&[&["total"], &["theme"]]), written: fields(&[&["total"]]) }
            )]
        );
        assert_eq!(
            classes("app.user.name.get()"),
            vec![("app".into(), CaptureClass::Paths { all: fields(&[&["user", "name"]]), written: Vec::new() })]
        );
        assert_eq!(classes("{ self.theme.get(); self.notify(1) }"), vec![("self".into(), CaptureClass::Write)]);
        assert_eq!(classes("(host.node.get(), host.y.get())"), vec![("host".into(), CaptureClass::ReadOnly)]);
        assert_eq!(classes("(host.node.get(), host.y.set(1))"), vec![("host".into(), CaptureClass::Write)]);
        assert_eq!(
            classes("pair.items[0].get()"),
            vec![("pair".into(), CaptureClass::Paths { all: fields(&[&["items"]]), written: fields(&[&["items"]]) })]
        );
        assert_eq!(classes("pair.0.get()"), vec![("pair".into(), CaptureClass::Write)]);
    }

    #[test]
    fn a_method_of_a_handles_node_is_a_use_of_the_handle() {
        let read: CaptureClass = CaptureClass::ReadOnly;
        assert_eq!(
            classes("(a.node.get(), b.node.site(), c.node.state().get(), d.node.error())"),
            vec![
                ("a".into(), read.clone()),
                ("b".into(), read.clone()),
                ("c".into(), read.clone()),
                ("d".into(), read)
            ]
        );
        assert_eq!(
            classes("(a.node.try_get(), b.node.changes(), c.node.id(), d.node.subtle_names())"),
            vec![
                ("a".into(), CaptureClass::ReadOnly),
                ("b".into(), CaptureClass::ReadOnly),
                ("c".into(), CaptureClass::ReadOnly),
                ("d".into(), CaptureClass::ReadOnly)
            ]
        );
        assert_eq!(classes("a.node.set(1)"), vec![("a".into(), CaptureClass::Write)]);
        // The host-node's handle it lends may be written through, as a sub-graph's `node.update(…)` writes.
        assert_eq!(classes("a.node.handle().set(1)"), vec![("a".into(), CaptureClass::Write)]);
        assert_eq!(classes("a.node.update(|v: &u32| v + 1)"), vec![("a".into(), CaptureClass::Write)]);
        assert_eq!(
            classes("{ app.user.node.state(); app.cart.node.set(2) }"),
            vec![(
                "app".into(),
                CaptureClass::Paths { all: fields(&[&["user"], &["cart"]]), written: fields(&[&["cart"]]) }
            )]
        );
        // The `node` itself, passed on, is no handle: the capture may be written through it.
        assert_eq!(
            classes("helper(&a.node)"),
            vec![("a".into(), CaptureClass::Paths { all: fields(&[&["node"]]), written: fields(&[&["node"]]) })]
        );
    }

    #[test]
    fn underscored_constants_and_used_names() {
        assert_eq!(captured("_LIMIT + _count + __CAP"), vec!["_count"]);
        assert_eq!(captured("ä + Ö"), vec!["ä"]);
        assert_eq!(
            captured("{ use std::f64::consts::PI as pi; use a::{b, c as d, e::{self}}; pi * r + b + d + e }"),
            vec!["r"]
        );
    }

    #[test]
    fn statement_macros_bind_for_later_statements() {
        assert_eq!(captured("{ tokio::pin! { let fut = source(a); } fut.poll() }"), vec!["a"]);
        assert_eq!(captured("{ let x = m!({ let y = 1; y }); y }"), vec!["y"]);
    }

    #[test]
    fn scans_only_the_format_string() {
        assert_eq!(captured("assert_eq!(x, \"{name}\")"), vec!["x"]);
        assert_eq!(captured("assert_eq!(a, b, \"{c} {}\", d)"), vec!["a", "b", "d", "c"]);
        assert_eq!(captured("write!(out, \"{v}\")"), vec!["out", "v"]);
        assert_eq!(captured("anyhow!(\"{err}\")"), vec!["err"]);
        assert_eq!(captured("my_log!(level, \"{v}\")"), vec!["level", "v"]);
    }

    #[test]
    fn scans_no_string_of_a_known_macro_that_formats_nothing() {
        for source in ["vec![\"{v}\"]", "dbg!(\"{v}\")", "concat!(\"{v}\", 1)", "stringify!(\"{v}\")"] {
            assert_eq!(captured(source), Vec::<String>::new(), "{source}");
        }
        // What their arguments use is captured as before.
        assert_eq!(captured("vec![a.get(), format!(\"{v}\")]"), vec!["a", "v"]);
    }

    #[test]
    fn sees_into_matches_select_and_tracing() {
        assert_eq!(
            classes("matches!(x, Some(v) if { t.set(v); true })"),
            vec![("x".into(), CaptureClass::Write), ("t".into(), CaptureClass::Write)]
        );
        assert_eq!(captured("tokio::select! { biased; v = rx.recv() => out.set(v), else => {} }"), vec!["rx", "out"]);
        assert_eq!(
            captured("tokio::select! { Some(v) = rx.recv(), if open.get() => { v } _ = sleep(d) => 0 }"),
            vec!["rx", "open", "d"]
        );
        assert_eq!(
            classes("tracing::info!(target: \"t\", c = %target.get(), ?other, \"{count:?} {}\", n.get())"),
            vec![
                ("target".into(), CaptureClass::ReadOnly),
                ("other".into(), CaptureClass::ReadOnly),
                ("count".into(), CaptureClass::ReadOnly),
                ("n".into(), CaptureClass::ReadOnly)
            ]
        );
    }

    #[test]
    fn unparsable_macros_capture_every_name_as_written() {
        assert_eq!(
            classes("weird!(@ a.b => c::D, 'l: { e } f: G)"),
            vec![("a".into(), CaptureClass::Write), ("e".into(), CaptureClass::Write)]
        );
    }

    #[test]
    fn inline_arg_parsing() {
        assert_eq!(inline_args("{a} {b:>4} {} {0} {{c}} {Upper}"), vec!["a", "b"]);
        assert_eq!(inline_args("{:>width$} {v:.prec$} {0:1$}"), vec!["width", "v", "prec"]);
        // The `0` before a width is its flag; a fill may take more than a byte.
        assert_eq!(inline_args("{:0width$} {x :é>w$}"), vec!["width", "x", "w"]);
    }

    #[test]
    fn self_inline_in_a_format_string_is_a_use_of_self() {
        let expr: Expr = syn::parse_str(r#"format!("{self:?} {{self}}")"#).expect("parses");
        let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
        captures.expr(&expr);
        assert!(captures.uses_self);
        let nested: Expr =
            syn::parse_str("{ struct T(u8); impl T { fn f(&self) -> u8 { self.0 } } 1 }").expect("parses");
        let mut captures: CaptureAnalyzer = CaptureAnalyzer::new();
        captures.expr(&nested);
        assert!(!captures.uses_self, "a nested item's `self` is its own");
    }
}
