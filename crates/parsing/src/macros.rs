// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The macros lithia's analyses know: lithia's own `node!` and `types!()`, by the paths [spec §4.3] names, and the
//! one table of other macros, with parsers for those whose arguments are read as code ([spec §3.7], [§4.2]).
//!
//! [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
//! [spec §3.7]: https://lilybw.com/lithia/spec/#37-outputs-and-fields
//! [§4.2]: https://lilybw.com/lithia/spec/#42-automatic-capture

use std::cell::RefCell;

use proc_macro2::{Ident, Spacing, TokenStream, TokenTree};
use quote::ToTokens;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::visit::Visit;
use syn::{Block, Expr, Pat, Path, Stmt, Token};

thread_local! {
    /// The crate names other than `lithia` that the crate being expanded reaches lithia by: a renamed dependency's,
    /// a facade's.
    static NAMES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Sets the crate names a path to lithia's macros may start with besides `lithia`, for the crate whose calls this
/// thread expands next: `["reactive"]` where it depends on `reactive = { package = "lithia-core" }` ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub fn set_lithia_names(names: &[String]) {
    let others: Vec<String> = names.iter().filter(|name: &&String| *name != "lithia").cloned().collect();
    NAMES.with(|known: &RefCell<Vec<String>>| *known.borrow_mut() = others);
}

/// The crate names `set_lithia_names` set, besides `lithia`.
pub(crate) fn lithia_names() -> Vec<String> {
    NAMES.with(|known: &RefCell<Vec<String>>| known.borrow().clone())
}

/// Whether `krate` names lithia: `lithia`, or a name `set_lithia_names` set.
fn names_lithia(krate: &str) -> bool {
    krate == "lithia"
        || NAMES.with(|known: &RefCell<Vec<String>>| known.borrow().iter().any(|name: &String| name == krate))
}

/// Which of lithia's macros, `node` or `types`, a path of `segments` calls, `::` before them if `leading`; any other
/// path calls neither (spec §4.3).
pub(crate) fn lithia_macro(leading: bool, segments: &[String]) -> Option<&'static str> {
    // Written bare, as `lithia::node` or as `::lithia::node`, `lithia` or a name the crate reaches it by.
    let name: &str = match segments {
        [name] if !leading => name,
        [krate, name] if names_lithia(krate) => name,
        _ => return None,
    };
    ["node", "types"].into_iter().find(|known: &&str| *known == name)
}

/// Which of lithia's macros a macro path calls, as `lithia_macro` reads it.
pub(crate) fn macro_of(path: &Path) -> Option<&'static str> {
    let segments: Vec<String> =
        path.segments.iter().map(|segment: &syn::PathSegment| segment.ident.to_string()).collect();
    lithia_macro(path.leading_colon.is_some(), &segments)
}

/// Whether a macro's path calls lithia's `node!`: `node`, `lithia::node` or `::lithia::node`, or so under a name
/// the crate reaches lithia by, and no other path that ends in `node`, as `other::node` ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub fn is_node_macro(path: &Path) -> bool {
    macro_of(path) == Some("node")
}

/// The index just past the call of lithia's `node!` whose path starts at `at` in `trees`, its delimited input
/// included: a path `is_node_macro` takes, not the end of a longer one, then `!` and a group ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub fn node_call_at(trees: &[TokenTree], at: usize) -> Option<usize> {
    // A path that goes on from tokens before it, as `node` in `other::node`, is another path.
    let continued: bool = match path_sep(trees, at) {
        true => at.checked_sub(1).is_some_and(|before: usize| segment_ident(&trees[before])),
        false => at >= 2 && path_sep(trees, at - 2),
    };
    if continued {
        return None;
    }
    let TokenPath { leading, segments, next }: TokenPath = path_at(trees, at)?;
    let bang: bool = matches!(trees.get(next), Some(TokenTree::Punct(p)) if p.as_char() == '!');
    let group: bool = matches!(trees.get(next + 1), Some(TokenTree::Group(_)));
    (bang && group && lithia_macro(leading, &segments) == Some("node")).then_some(next + 2)
}

/// A path read from tokens, `::lithia::node`: whether `::` leads it, its segments, and the index just past it.
pub(crate) struct TokenPath {
    pub(crate) leading: bool,
    pub(crate) segments: Vec<String>,
    pub(crate) next: usize,
}

/// The path that starts at `at` in `trees`, whatever comes before it; `None` where a segment is no identifier, or a
/// keyword no path holds, as the `return` of `return ::lithia::node!(…)`, which is no part of the path after it.
pub(crate) fn path_at(trees: &[TokenTree], at: usize) -> Option<TokenPath> {
    let leading: bool = path_sep(trees, at);
    let mut next: usize = if leading { at + 2 } else { at };
    let mut segments: Vec<String> = Vec::new();
    loop {
        let segment: &TokenTree = trees.get(next).filter(|tree: &&TokenTree| segment_ident(tree))?;
        segments.push(segment.to_string());
        next += 1;
        if !path_sep(trees, next) {
            return Some(TokenPath { leading, segments, next });
        }
        next += 2;
    }
}

/// Whether `trees` hold `::` at `at`.
fn path_sep(trees: &[TokenTree], at: usize) -> bool {
    matches!(trees.get(at), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Joint)
        && matches!(trees.get(at + 1), Some(TokenTree::Punct(p)) if p.as_char() == ':')
}

/// Whether `tree` can be a path's segment before `::`: an identifier other than a keyword, or `self`, `super`,
/// `crate` or `Self`, so `return ::lithia::node!(…)` starts a path at `::` and `a ::lithia::node!(…)` does not.
pub fn segment_ident(tree: &TokenTree) -> bool {
    let TokenTree::Ident(ident) = tree else { return false };
    let name: String = ident.to_string();
    matches!(name.as_str(), "self" | "super" | "crate" | "Self")
        || syn::parse2::<syn::Ident>(TokenTree::Ident(ident.clone()).into()).is_ok()
}

/// A macro lithia's analyses know by its name, its path's last segment, and what each reads of its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KnownMacro {
    /// Its name: `println`, `info`.
    pub name: &'static str,
    /// The argument that holds its format string, whose `{name}`s use values inline; `None` where it has none.
    pub formats_at: Option<usize>,
    /// Whether it never leaves the body it stands in by itself, though its arguments may
    /// ([spec §3.7](https://lilybw.com/lithia/spec/#37-outputs-and-fields) rule 5).
    pub never_leaves: bool,
    /// Whether its arguments are plain expressions, evaluated as written.
    pub transparent: bool,
    /// Whether it is one of `tracing`'s (and `log`'s) event and span macros, whose fields take `%` and `?`.
    pub tracing: bool,
}

impl KnownMacro {
    /// A macro that formats with its format string at `at`; `never_leaves` unless it may return early, as `bail!`.
    const fn formats(name: &'static str, at: usize, never_leaves: bool) -> KnownMacro {
        KnownMacro { name, formats_at: Some(at), never_leaves, transparent: false, tracing: false }
    }

    /// A macro that never leaves and that lithia reads no further.
    const fn stays(name: &'static str) -> KnownMacro {
        KnownMacro { name, formats_at: None, never_leaves: true, transparent: false, tracing: false }
    }

    /// A macro whose arguments are expressions, evaluated as written, and which never leaves.
    const fn transparent(name: &'static str) -> KnownMacro {
        KnownMacro { name, formats_at: None, never_leaves: true, transparent: true, tracing: false }
    }

    /// One of `tracing`'s event and span macros, which never leave.
    const fn tracing(name: &'static str) -> KnownMacro {
        KnownMacro { name, formats_at: None, never_leaves: true, transparent: false, tracing: true }
    }

    /// Whether no string in its arguments is a format string, as in `vec!` and `stringify!`, so that `{name}` in one is
    /// text ([spec §4.2](https://lilybw.com/lithia/spec/#42-automatic-capture)).
    pub fn formats_nothing(&self) -> bool {
        self.formats_at.is_none() && !self.tracing
    }
}

/// The macros lithia's analyses know: the standard library's, `anyhow`'s, `eyre`'s and `tracing`'s.
pub const KNOWN: &[KnownMacro] = &[
    KnownMacro::formats("print", 0, true),
    KnownMacro::formats("println", 0, true),
    KnownMacro::formats("eprint", 0, true),
    KnownMacro::formats("eprintln", 0, true),
    KnownMacro::formats("format", 0, true),
    KnownMacro::formats("format_args", 0, true),
    KnownMacro::formats("panic", 0, true),
    KnownMacro::formats("unreachable", 0, true),
    KnownMacro::formats("todo", 0, true),
    KnownMacro::formats("unimplemented", 0, true),
    KnownMacro::formats("anyhow", 0, false),
    KnownMacro::formats("bail", 0, false),
    KnownMacro::formats("eyre", 0, false),
    KnownMacro::formats("write", 1, true),
    KnownMacro::formats("writeln", 1, true),
    KnownMacro::formats("assert", 1, true),
    KnownMacro::formats("debug_assert", 1, true),
    KnownMacro::formats("ensure", 1, false),
    KnownMacro::formats("assert_eq", 2, true),
    KnownMacro::formats("assert_ne", 2, true),
    KnownMacro::formats("debug_assert_eq", 2, true),
    KnownMacro::formats("debug_assert_ne", 2, true),
    KnownMacro::transparent("vec"),
    KnownMacro::transparent("dbg"),
    KnownMacro::stays("matches"),
    KnownMacro::stays("concat"),
    KnownMacro::stays("stringify"),
    KnownMacro::stays("line"),
    KnownMacro::stays("column"),
    KnownMacro::stays("file"),
    KnownMacro::stays("module_path"),
    KnownMacro::stays("cfg"),
    KnownMacro::stays("env"),
    KnownMacro::stays("option_env"),
    KnownMacro::stays("include_str"),
    KnownMacro::stays("include_bytes"),
    KnownMacro::tracing("trace"),
    KnownMacro::tracing("debug"),
    KnownMacro::tracing("info"),
    KnownMacro::tracing("warn"),
    KnownMacro::tracing("error"),
    KnownMacro::tracing("event"),
    KnownMacro::tracing("span"),
    KnownMacro::tracing("trace_span"),
    KnownMacro::tracing("debug_span"),
    KnownMacro::tracing("info_span"),
    KnownMacro::tracing("warn_span"),
    KnownMacro::tracing("error_span"),
];

/// The name a macro's path calls it by, its last segment: `select` for `tokio::select`.
pub fn macro_name(path: &Path) -> String {
    path.segments.last().map(|segment: &syn::PathSegment| segment.ident.to_string()).unwrap_or_default()
}

/// What `KNOWN` says of the macro a path calls, by its name.
pub fn known(path: &Path) -> Option<&'static KnownMacro> {
    let name: String = macro_name(path);
    KNOWN.iter().find(|known: &&KnownMacro| known.name == name)
}

/// The arguments of a macro no other parser here reads, taken as code, kept whole so they print back as written
/// ([spec §4.2](https://lilybw.com/lithia/spec/#42-automatic-capture)).
pub enum MacroArguments {
    /// Expressions, `a, b`, as `dbg!` takes them.
    Expressions(Punctuated<Expr, Token![,]>),
    /// A value and its count, `value; count`, as `vec!` takes them.
    Repeat(Box<Expr>, Token![;], Box<Expr>),
    /// Statements, as `tokio::pin!` takes them.
    Statements(Vec<Stmt>),
}

impl MacroArguments {
    /// The arguments `tokens` are, or `None` where they are no code: `a => b`.
    pub fn read(tokens: &TokenStream) -> Option<MacroArguments> {
        let statements = || Block::parse_within.parse2(tokens.clone()).ok().map(MacroArguments::Statements);
        // A `let` starts a statement, which `syn` reads as an expression too: `let a = b && c` as `(let a = b) && c`.
        // One that can be no statement is read on as a let-chain, which reads it whole among expressions
        // or before `; expression`; with `let a` or `let _`, the two cannot be told apart.
        if matches!(tokens.clone().into_iter().next(), Some(TokenTree::Ident(word)) if word == "let")
            && let Some(MacroArguments::Statements(stmts)) = statements()
            && !opens_let_chain(&stmts)
        {
            return Some(MacroArguments::Statements(stmts));
        }
        if let Ok(args) = Punctuated::parse_terminated.parse2(tokens.clone()) {
            return Some(MacroArguments::Expressions(args));
        }
        let repeat = |input: ParseStream<'_>| -> syn::Result<MacroArguments> {
            Ok(MacroArguments::Repeat(input.parse()?, input.parse()?, input.parse()?))
        };
        if let Ok(repeat) = repeat.parse2(tokens.clone()) {
            return Some(repeat);
        }
        statements()
    }

    /// Has `visitor` visit each expression or statement.
    pub(crate) fn visit<'ast>(&'ast self, visitor: &mut impl Visit<'ast>) {
        match self {
            MacroArguments::Expressions(args) => args.iter().for_each(|arg: &Expr| visitor.visit_expr(arg)),
            MacroArguments::Repeat(value, _, count) => {
                visitor.visit_expr(value);
                visitor.visit_expr(count);
            }
            MacroArguments::Statements(stmts) => stmts.iter().for_each(|stmt: &Stmt| visitor.visit_stmt(stmt)),
        }
    }
}

/// Whether `stmts` start with a `let` of `a && b`, a `bool`, by a pattern no `bool` matches, as `let Some(x) = v && w`.
fn opens_let_chain(stmts: &[Stmt]) -> bool {
    let Some(Stmt::Local(syn::Local { pat, init: Some(init), .. })) = stmts.first() else {
        return false;
    };
    matches!(&*init.expr, Expr::Binary(syn::ExprBinary { op: syn::BinOp::And(_), .. }))
        && init.diverge.is_none()
        && !may_match_a_bool(pat)
}

/// Whether `pat` may match any `bool`: a binding, `_`, `true | false`, a typed pattern, or a macro, which cannot be
/// seen into.
fn may_match_a_bool(pat: &Pat) -> bool {
    match pat {
        Pat::Ident(binding) => binding.subpat.as_ref().is_none_or(|(_, bound)| may_match_a_bool(bound)),
        Pat::Wild(_) | Pat::Type(_) | Pat::Macro(_) => true,
        Pat::Paren(inner) => may_match_a_bool(&inner.pat),
        Pat::Or(either) => [true, false].iter().all(|literal: &bool| {
            either.cases.iter().any(|case: &Pat| {
                matches!(case, Pat::Lit(syn::PatLit { lit: syn::Lit::Bool(found), .. }) if found.value == *literal)
            })
        }),
        _ => false,
    }
}

impl ToTokens for MacroArguments {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        match self {
            MacroArguments::Expressions(args) => args.to_tokens(tokens),
            MacroArguments::Repeat(value, semi, count) => {
                value.to_tokens(tokens);
                semi.to_tokens(tokens);
                count.to_tokens(tokens);
            }
            MacroArguments::Statements(stmts) => stmts.iter().for_each(|stmt: &Stmt| stmt.to_tokens(tokens)),
        }
    }
}

/// `matches!`'s arguments, `value, pattern if guard`, kept whole so they print back as written.
pub struct Matches {
    /// The value matched.
    pub value: Expr,
    comma: Token![,],
    /// The pattern.
    pub pat: Pat,
    /// The guard, which sees the pattern's bindings.
    pub guard: Option<(Token![if], Expr)>,
    trailing: Option<Token![,]>,
}

impl Parse for Matches {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let value: Expr = input.parse()?;
        let comma: Token![,] = input.parse()?;
        let pat: Pat = Pat::parse_multi_with_leading_vert(input)?;
        let guard: Option<(Token![if], Expr)> =
            if input.peek(Token![if]) { Some((input.parse()?, input.parse()?)) } else { None };
        let trailing: Option<Token![,]> = input.parse()?;
        Ok(Matches { value, comma, pat, guard, trailing })
    }
}

impl ToTokens for Matches {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        self.value.to_tokens(tokens);
        self.comma.to_tokens(tokens);
        self.pat.to_tokens(tokens);
        if let Some((if_token, guard)) = &self.guard {
            if_token.to_tokens(tokens);
            guard.to_tokens(tokens);
        }
        self.trailing.to_tokens(tokens);
    }
}

/// A `select!`'s arms after an optional `biased;`, kept whole so they print back as written: `tokio::select!`'s and
/// `futures::select!`'s.
pub struct Select {
    biased: Option<(Ident, Token![;])>,
    /// Its arms, in order.
    pub arms: Vec<SelectArm>,
}

/// One arm of a `select!`: `pattern = future [, if condition] => handler`, or an `else`, `default`
/// or `complete` arm without a future.
pub struct SelectArm {
    bare: Option<TokenTree>,
    /// Its pattern, which its handler sees the bindings of; `None` for a bare arm.
    pub pat: Option<Pat>,
    eq: Option<Token![=]>,
    /// Its future; `None` for a bare arm.
    pub future: Option<Expr>,
    /// Its precondition, `, if condition`.
    pub condition: Option<(Token![,], Token![if], Expr)>,
    arrow: Token![=>],
    /// Its handler.
    pub handler: Expr,
    comma: Option<Token![,]>,
}

impl Parse for Select {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let biased: Option<(Ident, Token![;])> = if input.peek(syn::Ident) && input.peek2(Token![;]) {
            Some((input.parse()?, input.parse()?))
        } else {
            None
        };
        let mut arms: Vec<SelectArm> = Vec::new();
        while !input.is_empty() {
            let bare: bool = input.peek(Token![else])
                || input.peek(Token![default])
                || (input.peek(syn::Ident) && input.peek2(Token![=>]));
            let mut arm: SelectArm = SelectArm {
                bare: None,
                pat: None,
                eq: None,
                future: None,
                condition: None,
                arrow: Default::default(),
                handler: Expr::Verbatim(TokenStream::new()),
                comma: None,
            };
            if bare {
                arm.bare = Some(input.parse()?);
            } else {
                arm.pat = Some(Pat::parse_single(input)?);
                arm.eq = Some(input.parse()?);
                arm.future = Some(input.parse()?);
                if input.peek(Token![,]) && input.peek2(Token![if]) {
                    arm.condition = Some((input.parse()?, input.parse()?, input.parse()?));
                }
            }
            arm.arrow = input.parse()?;
            arm.handler = input.parse()?;
            arm.comma = input.parse()?;
            arms.push(arm);
        }
        Ok(Select { biased, arms })
    }
}

impl ToTokens for Select {
    fn to_tokens(&self, tokens: &mut TokenStream) {
        if let Some((name, semi)) = &self.biased {
            name.to_tokens(tokens);
            semi.to_tokens(tokens);
        }
        for arm in &self.arms {
            arm.bare.to_tokens(tokens);
            arm.pat.to_tokens(tokens);
            arm.eq.to_tokens(tokens);
            arm.future.to_tokens(tokens);
            if let Some((comma, if_token, condition)) = &arm.condition {
                comma.to_tokens(tokens);
                if_token.to_tokens(tokens);
                condition.to_tokens(tokens);
            }
            arm.arrow.to_tokens(tokens);
            arm.handler.to_tokens(tokens);
            arm.comma.to_tokens(tokens);
        }
    }
}

/// One comma-separated part of a `tracing` macro's arguments.
pub enum TracingPart {
    /// A field, a named argument, `target: …` or a format argument: the tokens before its value,
    /// such as `name = %`, and the value.
    Value(TokenStream, Box<Expr>),
    /// The message, whose `{name}`s are inline arguments.
    Message(syn::LitStr),
    /// Nothing, as after a trailing comma.
    Empty,
}

/// The parts of a `tracing` macro's arguments, or `None` if a value does not parse.
pub fn tracing_parts(tokens: TokenStream) -> Option<Vec<TracingPart>> {
    let mut message: bool = false;
    let mut parts: Vec<TracingPart> = Vec::new();
    for part in split_commas(tokens) {
        let trees: Vec<TokenTree> = part.into_iter().collect();
        if trees.is_empty() {
            parts.push(TracingPart::Empty);
            continue;
        }
        // `target: …`, `parent: …` and `name: …` take an expression.
        if let [TokenTree::Ident(_), TokenTree::Punct(colon), rest @ ..] = &trees[..]
            && colon.as_char() == ':'
            && colon.spacing() == Spacing::Alone
            && !message
        {
            let value: Expr = syn::parse2(rest.iter().cloned().collect()).ok()?;
            parts.push(TracingPart::Value(trees[..2].iter().cloned().collect(), Box::new(value)));
            continue;
        }
        if !message
            && let [TokenTree::Literal(_)] = &trees[..]
            && let Ok(text) = syn::parse2::<syn::LitStr>(trees.iter().cloned().collect())
        {
            message = true;
            parts.push(TracingPart::Message(text));
            continue;
        }
        // A field or named argument: the name before `=` names nothing in the body.
        let mut start: usize = field_value_start(&trees);
        if let Some(TokenTree::Punct(sigil)) = trees.get(start)
            && matches!(sigil.as_char(), '%' | '?')
        {
            start += 1;
        }
        let value: Expr = syn::parse2(trees[start..].iter().cloned().collect()).ok()?;
        parts.push(TracingPart::Value(trees[..start].iter().cloned().collect(), Box::new(value)));
    }
    Some(parts)
}

/// The tokens of a `tracing` macro's parts, joined by commas.
pub fn tracing_tokens(parts: &[TracingPart]) -> TokenStream {
    let mut tokens: TokenStream = TokenStream::new();
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            <Token![,]>::default().to_tokens(&mut tokens);
        }
        match part {
            TracingPart::Value(before, value) => {
                tokens.extend(before.clone());
                value.to_tokens(&mut tokens);
            }
            TracingPart::Message(text) => text.to_tokens(&mut tokens),
            TracingPart::Empty => {}
        }
    }
    tokens
}

/// A token stream split at its top-level commas.
fn split_commas(tokens: TokenStream) -> Vec<TokenStream> {
    let mut parts: Vec<TokenStream> = vec![TokenStream::new()];
    for tree in tokens {
        match &tree {
            TokenTree::Punct(p) if p.as_char() == ',' => parts.push(TokenStream::new()),
            _ => {
                if let Some(last) = parts.last_mut() {
                    last.extend(std::iter::once(tree));
                }
            }
        }
    }
    parts
}

/// Where a field's value starts: after its top-level `=` (not `==`, `=>`, `<=`, `>=` or `!=`), else 0.
fn field_value_start(trees: &[TokenTree]) -> usize {
    for (index, tree) in trees.iter().enumerate() {
        if let TokenTree::Punct(p) = tree
            && p.as_char() == '='
            && p.spacing() == Spacing::Alone
        {
            let joined: bool = index
                .checked_sub(1)
                .and_then(|at: usize| match &trees[at] {
                    TokenTree::Punct(prev) if prev.spacing() == Spacing::Joint => Some(prev.as_char()),
                    _ => None,
                })
                .is_some();
            if !joined {
                return index + 1;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use proc_macro2::{TokenStream, TokenTree};
    use syn::Path;

    use super::{KNOWN, KnownMacro, is_node_macro, known, node_call_at};

    #[test]
    fn each_known_macro_is_known_once_by_its_last_segment_and_leaves_only_where_it_may_return() {
        let mut names: Vec<&str> = KNOWN.iter().map(|known: &KnownMacro| known.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), KNOWN.len(), "a macro is known twice");
        let of = |path: &str| -> Option<&'static KnownMacro> { known(&syn::parse_str::<Path>(path).expect("a path")) };
        assert_eq!(of("std::println").and_then(|known: &KnownMacro| known.formats_at), Some(0));
        assert_eq!(of("assert_eq").and_then(|known: &KnownMacro| known.formats_at), Some(2));
        assert!(of("tracing::info").is_some_and(|known: &KnownMacro| known.tracing && known.never_leaves));
        assert!(of("vec").is_some_and(|known: &KnownMacro| known.transparent && known.never_leaves));
        let leaving: Vec<&str> = KNOWN
            .iter()
            .filter(|known: &&KnownMacro| !known.never_leaves)
            .map(|known: &KnownMacro| known.name)
            .collect();
        assert_eq!(leaving, ["anyhow", "bail", "eyre", "ensure"]);
        assert!(of("tokio::select").is_none() && of("my_macro").is_none());
    }

    #[test]
    fn only_the_three_paths_the_spec_names_call_node() {
        let node = |path: &str| -> bool { is_node_macro(&syn::parse_str::<Path>(path).expect("a path")) };
        assert!(node("node") && node("lithia::node") && node("::lithia::node"));
        let others: [&str; 6] = ["other::node", "::node", "crate::node", "lithia::types", "lithia::x::node", "nodes"];
        assert!(others.iter().all(|path: &&str| !node(path)), "{others:?}");
    }

    #[test]
    fn a_name_the_crate_reaches_lithia_by_calls_node_too() {
        let node = |path: &str| -> bool { is_node_macro(&syn::parse_str::<Path>(path).expect("a path")) };
        assert!(!node("reactive::node"));
        super::set_lithia_names(&["lithia".to_owned(), "reactive".to_owned()]);
        let found: [bool; 4] =
            [node("reactive::node"), node("::reactive::node"), node("lithia::node"), node("other::node")];
        let trees: Vec<TokenTree> =
            "::reactive::node!(1)".parse::<TokenStream>().expect("tokens").into_iter().collect();
        let past: Option<usize> = node_call_at(&trees, 0);
        super::set_lithia_names(&[]);
        assert_eq!(found, [true, true, true, false]);
        assert_eq!(past, Some(8));
        assert!(!node("reactive::node"));
    }

    #[test]
    fn a_call_in_tokens_is_found_by_where_its_path_starts() {
        let trees =
            |text: &str| -> Vec<TokenTree> { text.parse::<TokenStream>().expect("tokens").into_iter().collect() };
        // Each case: the tokens, where to look, and the index past the call, if one of lithia's starts there.
        let cases: &[(&str, usize, Option<usize>)] = &[
            ("node!(1) + 1", 0, Some(3)),
            ("lithia::node!(1)", 0, Some(6)),
            ("::lithia::node!(1)", 0, Some(8)),
            ("return ::lithia::node!(1)", 1, Some(9)),
            ("other::node!(1)", 0, None),
            ("other::node!(1)", 3, None),
            ("lithia::node!(1)", 3, None),
            ("a ::lithia::node!(1)", 1, None),
            ("node!", 0, None),
            ("node (1)", 0, None),
            ("lithia::types!()", 0, None),
        ];
        for (text, at, past) in cases {
            assert_eq!(node_call_at(&trees(text), *at), *past, "{text} at {at}");
        }
    }
}
