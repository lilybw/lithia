// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The walk over a file's syntax tree that finds its sites, on tokens lexed by proc-macro2's fallback.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use proc_macro2::{Delimiter, Spacing, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Block, Expr, ExprAsync, ExprClosure, ExprForLoop, ExprIf, ExprReturn, ExprWhile, FnArg,
    GenericParam, Generics, Ident, ImplItemConst, ImplItemFn, Item, ItemConst, ItemFn, ItemImpl, ItemMacro, ItemMod,
    ItemStatic, ItemTrait, Macro, MacroDelimiter, Meta, Pat, ReturnType, Signature, Stmt, StmtMacro, Token,
    TraitItemConst, TraitItemFn, Type, UseTree,
};

use super::bindings::{self, Bound, BoundBy, Init, NodeShape, Region, Scopes, end, start as position};
use super::include::{Include, Target};
use super::naming::{self, Found};
use super::{Call, Declaration, Declared, FileSites, InMacro, Local, LocalKind, NotFound, Position, infer};
use crate::macros::{is_node_macro, lithia_macro};
use crate::{Hosted, NodeInput, ungrouped};

/// Held while proc-macro2 is forced onto its fallback, which is global to the process.
// `force()` sets a flag of the process, read by every proc-macro2 call of the copy linked into
// lithia-macro, on every thread: whatever else that copy lexes while it is set gets fallback tokens,
// which no `proc_macro` API takes. That is safe only while one expansion runs at a time, as rustc and
// rust-analyzer expand a crate's macros today; the mutex keeps two reads apart, not a read and an expansion.
static FALLBACK: Mutex<()> = Mutex::new(());

/// Keeps proc-macro2 on its fallback, whose spans carry positions in lexed text, until dropped.
struct Fallback {
    _held: MutexGuard<'static, ()>,
}

impl Fallback {
    fn force() -> Fallback {
        let held: MutexGuard<'static, ()> = FALLBACK.lock().unwrap_or_else(PoisonError::into_inner);
        proc_macro2::fallback::force();
        Fallback { _held: held }
    }
}

impl Drop for Fallback {
    fn drop(&mut self) {
        proc_macro2::fallback::unforce();
    }
}

/// Reads the sites of `source`; every token is dropped before the fallback is released.
pub(super) fn read(source: &str) -> Result<FileSites, NotFound> {
    let _fallback: Fallback = Fallback::force();
    let sites: Result<FileSites, NotFound> = walk(source);
    // The sites are owned data, so the lexer's record of this thread's text can go: a long-lived
    // process, rust-analyzer's macro server, would otherwise keep every file it ever read. Forced
    // onto the fallback, proc-macro2 does not take this for a procedural macro's thread.
    proc_macro2::extra::invalidate_current_thread_spans();
    sites
}

/// `text` lexed by proc-macro2's fallback and printed as a site's tokens are, so tokens rustc printed
/// compare with a site's: rustc prints a doc comment as written, the fallback as `#[doc = "…"]`.
pub(super) fn relexed(text: &str) -> Option<String> {
    let _fallback: Fallback = Fallback::force();
    let printed: Option<String> = text.parse::<TokenStream>().ok().map(|tokens: TokenStream| tokens.to_string());
    proc_macro2::extra::invalidate_current_thread_spans();
    printed
}

/// Whether `text` parses as a file with a function `main` among its items, as rustdoc reads a doctest's code: a name
/// that starts with `main`, or `fn main` in a comment or a string, is none.
pub(super) fn has_main(text: &str) -> bool {
    let _fallback: Fallback = Fallback::force();
    let is_main = |item: &Item| -> bool { matches!(item, Item::Fn(function) if function.sig.ident == "main") };
    let found: bool = syn::parse_file(text).is_ok_and(|file: syn::File| file.items.iter().any(is_main));
    proc_macro2::extra::invalidate_current_thread_spans();
    found
}

fn walk(source: &str) -> Result<FileSites, NotFound> {
    // syn's reason is kept, which `types!()` shows: a file rustc reads and syn does not names every call by its
    // position (spec §4.3).
    let unparsed = |error: syn::Error| -> NotFound {
        NotFound::Unparsed { message: error.to_string(), at: position(error.span()) }
    };
    let file: syn::File = syn::parse_file(source).map_err(unparsed)?;
    let mut walker: Walker = Walker::default();
    walker.visit_file(&file);
    let Walker { mut found, calls, declared, chains, locals, regions, streams, includes, in_macros, modules, .. }: Walker =
        walker;
    // A type declared in an item's body is in scope in all of it, before its declaration too, so a
    // site's locals are read once the whole file is walked.
    for site in &mut found {
        let chain: &[usize] = chains.get(&site.scope).map_or(&[], Vec::as_slice);
        site.locals = chain.iter().filter_map(|scope: &usize| locals.get(scope)).flatten().cloned().collect();
    }
    let sites: Vec<super::Site> = naming::number(found);
    let by_position: HashMap<Position, usize> =
        sites.iter().enumerate().map(|(index, site): (usize, &super::Site)| (site.position, index)).collect();
    let mut regions: Scopes = regions;
    regions.index();
    let mut sites: FileSites = FileSites {
        sites,
        by_position,
        calls,
        declared,
        scopes: regions,
        includes,
        in_macros,
        modules,
        collided: HashMap::new(),
    };
    // What a named site's fields hold is read while its tokens still carry their positions.
    infer::fill(&mut sites, &streams);
    // Each module's collisions are found once, so a call's lookup costs no more as the file grows.
    sites.collided = sites.all_collisions();
    Ok(sites)
}

/// A type as a message and `Bound::ty` show it, as written: `DerivedNode<u32>`.
pub(super) fn type_text(ty: &Type) -> String {
    shown(&ty.to_token_stream())
}

/// Where an expression ends, read from its last brace where it has one rather than from all its tokens.
fn end_of(expr: &Expr) -> Position {
    match expr {
        Expr::Block(block) => end(block.block.brace_token.span.close()),
        Expr::Async(block) => end(block.block.brace_token.span.close()),
        Expr::Unsafe(block) => end(block.block.brace_token.span.close()),
        other => end(other.span()),
    }
}

/// The names the `let`s of a condition bind, `if let Some(a) = x && let Ok(b) = y`.
fn lets(cond: &Expr) -> Vec<Ident> {
    match ungrouped(cond) {
        Expr::Let(binding) => bindings::pattern_names(&binding.pat),
        Expr::Binary(binary) if matches!(binary.op, BinOp::And(_)) => {
            let mut names: Vec<Ident> = lets(&binary.left);
            names.extend(lets(&binary.right));
            names
        }
        _ => Vec::new(),
    }
}

/// The position a macro path starts at, its leading `::` included.
fn path_start(path: &syn::Path) -> Position {
    let first: Option<TokenTree> = path.to_token_stream().into_iter().next();
    position(first.map_or_else(Span::call_site, |token: TokenTree| token.span()))
}

/// The `#[cfg(…)]` among `attrs`, each written as an outer attribute, its predicate as its tokens
/// print: `#[cfg(not (unix))]`, which `naming::built_together` reads.
fn cfgs(attrs: &[Attribute]) -> impl Iterator<Item = String> + '_ {
    attrs.iter().filter(|attr: &&Attribute| attr.path().is_ident("cfg")).map(|attr: &Attribute| match &attr.meta {
        Meta::List(list) => format!("#[cfg({})]", list.tokens),
        other => format!("#[{}]", other.to_token_stream()),
    })
}

/// The names a `use` brings into its module; `self` in a group is the name before it.
fn use_names<'a>(tree: &'a UseTree, parent: Option<&'a Ident>, names: &mut Vec<&'a Ident>) {
    match tree {
        UseTree::Path(path) => use_names(&path.tree, Some(&path.ident), names),
        UseTree::Name(name) if name.ident == "self" => names.extend(parent),
        UseTree::Name(name) => names.push(&name.ident),
        UseTree::Rename(rename) if rename.rename != "_" => names.push(&rename.rename),
        UseTree::Group(group) => group.items.iter().for_each(|tree: &UseTree| use_names(tree, parent, names)),
        _ => {}
    }
}

/// The names a `use` brings into its module, each with what it imports as written below `prefix`, `other::Point
/// as Spot`; `self` in a group is the name before it.
fn use_imports<'a>(
    tree: &'a UseTree,
    prefix: &str,
    parent: Option<&'a Ident>,
    names: &mut Vec<(&'a Ident, Declaration)>,
) {
    let import = |path: String| -> Declaration { Declaration::Import(path) };
    match tree {
        UseTree::Path(path) => use_imports(&path.tree, &format!("{prefix}{}::", path.ident), Some(&path.ident), names),
        UseTree::Name(name) if name.ident == "self" => {
            names.extend(parent.map(|parent: &Ident| (parent, import(prefix.trim_end_matches("::").to_owned()))));
        }
        UseTree::Name(name) => names.push((&name.ident, import(format!("{prefix}{}", name.ident)))),
        UseTree::Rename(rename) if rename.rename != "_" => {
            names.push((&rename.rename, import(format!("{prefix}{} as {}", rename.ident, rename.rename))));
        }
        UseTree::Group(group) => {
            group.items.iter().for_each(|tree: &UseTree| use_imports(tree, prefix, parent, names));
        }
        _ => {}
    }
}

/// Tokens as a message shows them, as written: `Wrap<T>`, not `Wrap < T >` as they print.
pub(super) fn shown(tokens: &TokenStream) -> String {
    let chars: Vec<char> = tokens.to_string().chars().collect();
    let mut out: String = String::with_capacity(chars.len());
    for (at, c) in chars.iter().enumerate() {
        let before: char = at.checked_sub(1).and_then(|before: usize| chars.get(before)).copied().unwrap_or(' ');
        let after: char = chars.get(at + 1).copied().unwrap_or(' ');
        let call: bool = after == '(' && (before.is_alphanumeric() || before == '_');
        let tight: bool =
            matches!(after, '<' | '>' | ':' | ',' | ';' | ')' | ']') || matches!(before, '<' | ':' | '&' | '(' | '[');
        if *c == ' ' && (tight || call) {
            continue;
        }
        out.push(*c);
    }
    out
}

/// The names `generics` bring into scope, as parameters of `owner`.
fn parameters(generics: &Generics, owner: &str) -> Vec<Local> {
    let local = |name: String| -> Local { Local { name, kind: LocalKind::Parameter, owner: owner.to_owned() } };
    generics
        .params
        .iter()
        .map(|param: &GenericParam| match param {
            GenericParam::Type(ty) => local(ty.ident.unraw().to_string()),
            GenericParam::Lifetime(lifetime) => local(format!("'{}", lifetime.lifetime.ident)),
            GenericParam::Const(constant) => local(constant.ident.unraw().to_string()),
        })
        .collect()
}

/// A `let` whose value is a `node!` call, or the calls its branches end with, or the calls a function whose return
/// type names a type returns, waiting for the walk to reach them.
struct Pending {
    /// Where each call starts.
    positions: Vec<Position>,
    /// The name the `let` binds; `None` for a function's value.
    name: Option<String>,
    named: Option<String>,
    /// The first of its calls the walk reached, whose type the others share (spec §4.3).
    head: Option<Position>,
}

/// Where each `node!` call starts that `expr` may end with: the call itself, or those its branches, arms and
/// blocks end with, `if c { node!(…) } else { node!(…) }`.
fn tails(expr: &Expr) -> Vec<Position> {
    match ungrouped(expr) {
        Expr::Macro(call) if is_node_macro(&call.mac.path) => vec![path_start(&call.mac.path)],
        Expr::Paren(paren) => tails(&paren.expr),
        Expr::Block(block) => block_tails(&block.block),
        Expr::Unsafe(block) => block_tails(&block.block),
        Expr::If(branches) => {
            let mut found: Vec<Position> = block_tails(&branches.then_branch);
            if let Some((_, otherwise)) = &branches.else_branch {
                found.extend(tails(otherwise));
            }
            found
        }
        Expr::Match(choice) => choice.arms.iter().flat_map(|arm: &Arm| tails(&arm.body)).collect(),
        _ => Vec::new(),
    }
}

/// `tails` of the value a block ends with.
fn block_tails(block: &Block) -> Vec<Position> {
    match block.stmts.last() {
        Some(Stmt::Expr(expr, None)) => tails(expr),
        Some(Stmt::Macro(call)) if call.semi_token.is_none() && is_node_macro(&call.mac.path) => {
            vec![path_start(&call.mac.path)]
        }
        _ => Vec::new(),
    }
}

/// Finds where each `node!` call starts that a function's `return`s may return, past the closures, async blocks
/// and items in its body, whose `return`s are their own.
struct Returns(Vec<Position>);

impl<'ast> Visit<'ast> for Returns {
    fn visit_expr_return(&mut self, expr: &'ast ExprReturn) {
        if let Some(value) = &expr.expr {
            self.0.extend(tails(value));
        }
        visit::visit_expr_return(self, expr);
    }

    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}

    fn visit_expr_async(&mut self, _: &'ast ExprAsync) {}

    fn visit_item(&mut self, _: &'ast Item) {}
}

/// The `node!` calls a `macro_rules!` body writes under a `let` that names a type, `let p: Pos = node!(…)` or
/// `let p: $name = node!(…)`: where each call's path starts, and the type as written.
fn named_in_body(tokens: &TokenStream, found: &mut Vec<(Position, String)>) {
    let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
    let word = |at: usize, text: &str| -> bool { matches!(trees.get(at), Some(TokenTree::Ident(i)) if i == text) };
    let punct = |at: usize, c: char| -> bool { matches!(trees.get(at), Some(TokenTree::Punct(p)) if p.as_char() == c) };
    for at in 0..trees.len() {
        if let TokenTree::Group(group) = &trees[at] {
            named_in_body(&group.stream(), found);
        }
        if !word(at, "let") {
            continue;
        }
        let mut next: usize = at + 1 + usize::from(word(at + 1, "mut"));
        if !matches!(trees.get(next), Some(TokenTree::Ident(_))) || !punct(next + 1, ':') {
            continue;
        }
        next += 2;
        let named: String = match (trees.get(next), trees.get(next + 1)) {
            (Some(TokenTree::Punct(dollar)), Some(TokenTree::Ident(name))) if dollar.as_char() == '$' => {
                next += 2;
                format!("${name}")
            }
            (Some(TokenTree::Ident(name)), _) => {
                next += 1;
                name.to_string()
            }
            _ => continue,
        };
        if !punct(next, '=') {
            continue;
        }
        if let Some(call) = raw_call(&trees, next + 1)
            && lithia_macro(call.leading, &call.path) == Some("node")
        {
            found.push((call.position, named));
        }
    }
}

/// A macro call found in tokens that do not parse: its path, its tokens, and where the walk goes on.
struct RawCall {
    position: Position,
    /// The span of its delimiters and what they hold.
    span: Span,
    leading: bool,
    path: Vec<String>,
    tokens: TokenStream,
    next: usize,
}

/// Whether `trees` hold `::` at `at`.
fn path_sep(trees: &[TokenTree], at: usize) -> bool {
    let colon = |at: usize| -> Option<Spacing> {
        match trees.get(at) {
            Some(TokenTree::Punct(punct)) if punct.as_char() == ':' => Some(punct.spacing()),
            _ => None,
        }
    };
    colon(at) == Some(Spacing::Joint) && colon(at + 1).is_some()
}

/// The macro call that starts at `at` in `trees`, `path!(…)`; `macro_rules! name { … }` yields its name and body.
fn raw_call(trees: &[TokenTree], at: usize) -> Option<RawCall> {
    let leading: bool = path_sep(trees, at);
    let mut next: usize = if leading { at + 2 } else { at };
    let Some(TokenTree::Ident(first)): Option<&TokenTree> = trees.get(next) else { return None };
    let mut path: Vec<String> = vec![first.to_string()];
    next += 1;
    while path_sep(trees, next) {
        let Some(TokenTree::Ident(segment)): Option<&TokenTree> = trees.get(next + 2) else { return None };
        path.push(segment.to_string());
        next += 3;
    }
    let Some(TokenTree::Punct(bang)): Option<&TokenTree> = trees.get(next) else { return None };
    if bang.as_char() != '!' {
        return None;
    }
    let start: Position = position(trees[at].span());
    if !leading && path == ["macro_rules"] {
        // `macro_rules! name { … }`: its name, then its body, which the walk reads only for the named `let`s in it.
        let tokens: TokenStream = match (trees.get(next + 1), trees.get(next + 2)) {
            (Some(TokenTree::Ident(name)), Some(TokenTree::Group(body))) => {
                let mut tokens: TokenStream = TokenStream::from(TokenTree::Ident(name.clone()));
                tokens.extend([TokenTree::Group(body.clone())]);
                tokens
            }
            _ => TokenStream::new(),
        };
        return Some(RawCall { position: start, span: trees[at].span(), leading, path, tokens, next: next + 3 });
    }
    match trees.get(next + 1) {
        Some(TokenTree::Group(group)) if group.delimiter() != Delimiter::None => {
            Some(RawCall { position: start, span: group.span(), leading, path, tokens: group.stream(), next: next + 2 })
        }
        _ => None,
    }
}

/// Walks a file in the order it is written, keeping where it is: module, item, `cfg`s, and the names
/// its items bring into scope.
#[derive(Default)]
struct Walker {
    module: Vec<String>,
    item: Vec<String>,
    /// The items the walk is in, as a node path writes them: `Shop`, `cart`.
    item_path: Vec<String>,
    cfgs: Vec<String>,
    /// How many items the walk is inside; 0 directly in a module.
    depth: usize,
    /// The item the walk is in, as a number of its own.
    scope: usize,
    scopes: usize,
    /// The items the walk is in below its module, outermost first, by their numbers.
    chain: Vec<usize>,
    /// The item the walk is in, as messages name it: `fn make`.
    owner: String,
    /// The `let`s and functions around the walk whose `node!` calls it has yet to reach, innermost last.
    bound: Vec<Pending>,
    /// Each `node!` call that is a field's whole form, by where it starts: its outer call, and the field's name.
    field_calls: HashMap<Position, (Position, String)>,
    found: Vec<Found>,
    calls: Vec<Call>,
    declared: Vec<Declared>,
    /// Each item's chain, by its number.
    chains: HashMap<usize, Vec<usize>>,
    /// The names each item brings into scope, by its number: its parameters, then the types its body declares.
    locals: HashMap<usize, Vec<Local>>,
    /// The scopes of the file and the names bound in them.
    regions: Scopes,
    /// The scopes the walk is in, innermost last.
    open: Vec<usize>,
    /// Where each `node!` closure's `|` stands, whose parameters name its dependencies and bind nothing new.
    transparent: HashSet<Position>,
    /// Each named site's tokens, by its position, whose fields are read once the walk is done.
    streams: HashMap<Position, TokenStream>,
    /// The `include!` items among each module's (spec §4.3).
    includes: Vec<Include>,
    /// The `node!` calls `macro_rules!` bodies write under a `let` that names a type.
    in_macros: Vec<InMacro>,
    /// Each inline module's path, outermost first.
    modules: Vec<Vec<String>>,
}

impl Walker {
    /// A number for an item the walk enters.
    fn fresh_scope(&mut self) -> usize {
        self.scopes += 1;
        self.scopes
    }

    /// Walks the item `owner`, from `span.0` up to `span.1`, which adds `segments` to the item path, `path` to the
    /// node path's, and `locals` to the names in scope, with the `cfg`s among its `attrs`.
    fn within(
        &mut self,
        (segments, path): (Vec<String>, String),
        attrs: &[Attribute],
        (owner, locals): (String, Vec<Local>),
        span: (Position, Position),
        walk: impl FnOnce(&mut Walker),
    ) {
        let (items, cfg_count, scope): (usize, usize, usize) = (self.item.len(), self.cfgs.len(), self.scope);
        self.item_path.push(path);
        let outer: String = std::mem::replace(&mut self.owner, owner);
        self.item.extend(segments);
        self.cfgs.extend(cfgs(attrs));
        self.depth += 1;
        self.scope = self.fresh_scope();
        self.chain.push(self.scope);
        self.chains.insert(self.scope, self.chain.clone());
        self.locals.insert(self.scope, locals);
        self.scoped(span.0, span.1, Region::Item, walk);
        self.item.truncate(items);
        self.item_path.pop();
        self.cfgs.truncate(cfg_count);
        self.depth -= 1;
        self.chain.pop();
        self.scope = scope;
        self.owner = outer;
    }

    /// Walks `walk` in a scope from `start` up to `end`, whose bindings are those made until it returns.
    fn scoped(&mut self, start: Position, end: Position, region: Region, walk: impl FnOnce(&mut Walker)) {
        let scope: usize = self.regions.open(start, end, region);
        self.open.push(scope);
        walk(self);
        self.open.pop();
    }

    /// Binds `name` in the innermost scope, seen from `from` on; at a module's level, outside every
    /// item, nothing binds a name a `node!` reads.
    fn bind(&mut self, name: &Ident, from: Position, by: BoundBy, ty: Option<&Type>, init: Init) {
        let Some(&scope) = self.open.last() else { return };
        let bound: Bound = Bound { position: position(name.span()), by, ty: ty.map(type_text), init };
        self.regions.bind(scope, name, from, bound);
    }

    /// Binds what a parameter's pattern binds, from `from` on: its one name as a parameter, or each of
    /// its names as a pattern's.
    fn bind_param(&mut self, pat: &Pat, ty: Option<&Type>, from: Position) {
        match bindings::simple(pat) {
            Some((ident, written)) => self.bind(ident, from, BoundBy::Param, written.or(ty), Init::Unread),
            None => self.bind_pattern(pat, from),
        }
    }

    /// Binds each name a pattern binds, from `from` on, as a pattern's, which says nothing of its value.
    fn bind_pattern(&mut self, pat: &Pat, from: Position) {
        for ident in bindings::pattern_names(pat) {
            self.bind(&ident, from, BoundBy::Pattern, None, Init::Unread);
        }
    }

    /// Walks `walk`, a function's, while the `node!` calls its value may be, its body's tail's and its `return`s',
    /// wait to be named by `output`, its return type, where it names a type as an annotation does (spec §4.3).
    fn returning(&mut self, output: &ReturnType, body: &Block, walk: impl FnOnce(&mut Walker)) {
        let named: Option<String> = match output {
            ReturnType::Type(_, ty) => naming::named_type(ty),
            ReturnType::Default => None,
        };
        let mut positions: Vec<Position> = Vec::new();
        if named.is_some() {
            positions = block_tails(body);
            let mut returns: Returns = Returns(Vec::new());
            returns.visit_block(body);
            positions.extend(returns.0);
        }
        let pending: bool = !positions.is_empty();
        if pending {
            self.bound.push(Pending { positions, name: None, named, head: None });
        }
        walk(self);
        if pending {
            self.bound.pop();
        }
    }

    /// Binds a function's parameters in all of its scope.
    fn bind_inputs(&mut self, sig: &Signature) {
        let Some(&scope) = self.open.last() else { return };
        let from: Position = self.regions.start(scope);
        for input in &sig.inputs {
            if let FnArg::Typed(typed) = input {
                self.bind_param(&typed.pat, Some(&typed.ty), from);
            }
        }
    }

    /// Binds what the `node!` input at `at` binds in `scope`: its renamed dependencies, and each field, seen by the
    /// fields after it; a field's form binds its own renames (spec §3.7), and one that is a `node!` is the field's.
    fn node_bindings(&mut self, scope: usize, at: Position, tokens: &TokenStream) {
        let Ok(input): syn::Result<NodeInput> = syn::parse2(tokens.clone()) else { return };
        self.renames(scope, &input);
        let Some(Hosted::Fields(fields)) = &input.hosted else { return };
        for field in fields {
            if let Some(call) = naming::field_call(&field.form) {
                self.field_calls.insert(path_start(&call.path), (at, field.name.unraw().to_string()));
            }
            let trees: Vec<TokenTree> = field.form.clone().into_iter().collect();
            let (Some(first), Some(last)): (Option<&TokenTree>, Option<&TokenTree>) = (trees.first(), trees.last())
            else {
                continue;
            };
            let (begin, after): (Position, Position) = (position(first.span()), end(last.span()));
            let form: Option<NodeInput> = syn::parse2(field.form.clone()).ok();
            if let Some(form) = &form {
                let inner: usize = self.regions.open(begin, after, Region::Open);
                self.renames(inner, form);
            }
            let init: Init = form.as_ref().map_or(Init::Unread, |form: &NodeInput| Init::Node(bindings::shape(form)));
            let ty: Option<String> = field.ty.as_ref().map(type_text);
            let bound: Bound = Bound { position: position(field.name.span()), by: BoundBy::Field, ty, init };
            self.regions.bind(scope, &field.name, after, bound);
        }
    }

    /// Binds a `node!` closure's renamed dependencies in `scope`, and marks its closure, whose other
    /// parameters name the dependencies around it.
    fn renames(&mut self, scope: usize, input: &NodeInput) {
        if let Expr::Closure(closure) = &input.value {
            self.transparent.insert(position(closure.inputs_begin.spans[0]));
        }
        let from: Position = self.regions.start(scope);
        for rename in input.paths.iter().filter_map(|path: &crate::DepPath| path.rename.as_ref()) {
            let bound: Bound =
                Bound { position: position(rename.span()), by: BoundBy::Pattern, ty: None, init: Init::Unread };
            self.regions.bind(scope, rename, from, bound);
        }
    }

    /// Walks what `attrs` mark, with their `cfg`s.
    fn marked(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Walker)) {
        let cfg_count: usize = self.cfgs.len();
        self.cfgs.extend(cfgs(attrs));
        walk(self);
        self.cfgs.truncate(cfg_count);
    }

    /// Records a call of `node!` or `types!()`, by its whole path, then walks its tokens, which `span`
    /// encloses; a call of another macro whose path ends in `node` is none of lithia's.
    fn call(&mut self, leading: bool, path: &[String], at: Position, span: Span, tokens: &TokenStream) {
        if !leading && path == ["macro_rules"] {
            let mut trees: proc_macro2::token_stream::IntoIter = tokens.clone().into_iter();
            if let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(body))) = (trees.next(), trees.next()) {
                self.macro_rules(&name.to_string(), &body.stream());
            }
            return;
        }
        let (begin, after): (Position, Position) = (position(span), end(span));
        match lithia_macro(leading, path) {
            Some("node") => self.scoped(begin, after, Region::Open, |walker: &mut Walker| {
                let scope: usize = *walker.open.last().expect("the call's scope");
                walker.node_bindings(scope, at, tokens);
                walker.site(at, tokens);
                walker.scan(tokens);
            }),
            Some(_) => {
                self.calls.push(Call { position: at, module: self.module.clone(), depth: self.depth });
                self.scan(tokens);
            }
            // Another macro may bind names as it likes, so no name used in its call is resolved.
            None => {
                let name: String = path.last().cloned().unwrap_or_default();
                self.scoped(begin, after, Region::Macro(name), |walker: &mut Walker| walker.scan(tokens));
            }
        }
    }

    /// Records the `node!` call at `position`, bound if the `let` or function around it waits for it, or the field
    /// of the `node!` whose field's whole form it is.
    fn site(&mut self, position: Position, tokens: &TokenStream) {
        let pending: Option<&mut Pending> =
            self.bound.iter_mut().rev().find(|bound: &&mut Pending| bound.positions.contains(&position));
        let (bound, named, shared): (Option<String>, Option<String>, Option<Position>) = match pending {
            Some(pending) => {
                pending.positions.retain(|other: &Position| *other != position);
                let shared: Option<Position> = pending.head;
                pending.head = pending.head.or(Some(position));
                (pending.name.clone(), pending.named.clone(), shared)
            }
            None => (None, None, None),
        };
        let field: Option<(Position, String)> = self.field_calls.remove(&position);
        if named.is_some() {
            self.streams.insert(position, tokens.clone());
        }
        self.found.push(Found {
            position,
            module: self.module.clone(),
            item: self.item.clone(),
            item_path: self.item_path.clone(),
            scope: self.scope,
            bound,
            named,
            shared,
            field,
            cfgs: self.cfgs.clone(),
            tokens: tokens.to_string(),
            locals: Vec::new(),
        });
    }

    /// Records the `node!` calls the body of `macro_rules! name` writes under a `let` that names a type: they
    /// stand where the file has no call, and no `types!()` can read what the macro expands to (spec §4.3).
    fn macro_rules(&mut self, name: &str, body: &TokenStream) {
        let mut found: Vec<(Position, String)> = Vec::new();
        named_in_body(body, &mut found);
        for (position, named) in found {
            self.in_macros.push(InMacro { position, named, macro_name: name.to_owned() });
        }
    }

    /// Walks a macro's tokens: as statements, as expressions, or else token by token.
    fn scan(&mut self, tokens: &TokenStream) {
        if tokens.is_empty() {
            return;
        }
        if let Ok(stmts) = Block::parse_within.parse2(tokens.clone()) {
            stmts.iter().for_each(|stmt: &Stmt| self.visit_stmt(stmt));
        } else if let Ok(exprs) = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(tokens.clone()) {
            exprs.iter().for_each(|expr: &Expr| self.visit_expr(expr));
        } else {
            self.scan_trees(tokens);
        }
    }

    /// Walks tokens that parse as neither statements nor expressions, finding the macro calls among them.
    fn scan_trees(&mut self, tokens: &TokenStream) {
        let trees: Vec<TokenTree> = tokens.clone().into_iter().collect();
        let mut at: usize = 0;
        while at < trees.len() {
            if let Some(call) = raw_call(&trees, at) {
                self.call(call.leading, &call.path, call.position, call.span, &call.tokens);
                at = call.next;
                continue;
            }
            if let TokenTree::Group(group) = &trees[at] {
                let span: Span = group.span();
                self.scoped(position(span), end(span), Region::Open, |walker: &mut Walker| {
                    walker.scan(&group.stream());
                });
            }
            at += 1;
        }
    }

    /// Records the names a module-level item declares in the type namespace.
    fn declare(&mut self, item: &Item) {
        let mut names: Vec<(&Ident, Declaration)> = Vec::new();
        let kind = |kind: &'static str| -> Declaration { Declaration::Item(kind) };
        let (attrs, ident): (&[Attribute], Option<(&Ident, Declaration)>) = match item {
            Item::Struct(item) => (&item.attrs, Some((&item.ident, kind("struct")))),
            Item::Enum(item) => (&item.attrs, Some((&item.ident, kind("enum")))),
            Item::Union(item) => (&item.attrs, Some((&item.ident, kind("union")))),
            Item::Trait(item) => (&item.attrs, Some((&item.ident, kind("trait")))),
            Item::TraitAlias(item) => (&item.attrs, Some((&item.ident, kind("trait alias")))),
            Item::Type(item) => (&item.attrs, Some((&item.ident, Declaration::Alias(type_text(&item.ty))))),
            Item::Mod(item) => (&item.attrs, Some((&item.ident, kind("module")))),
            Item::ExternCrate(item) => {
                let name: &Ident = item.rename.as_ref().map_or(&item.ident, |(_, rename): &(Token![as], Ident)| rename);
                (&item.attrs, (name != "_").then_some((name, kind("crate"))))
            }
            Item::Use(item) => {
                let root: String = if item.leading_colon.is_some() { "::".to_owned() } else { String::new() };
                use_imports(&item.tree, &root, None, &mut names);
                (&item.attrs, None)
            }
            _ => return,
        };
        names.extend(ident);
        let mut item_cfgs: Vec<String> = self.cfgs.clone();
        item_cfgs.extend(cfgs(attrs));
        for (name, declaration) in names {
            self.declared.push(Declared {
                module: self.module.clone(),
                name: name.unraw().to_string(),
                position: position(name.span()),
                cfgs: item_cfgs.clone(),
                declaration,
            });
        }
    }

    /// Records a type an item's body declares or imports, which a type defined at module level cannot name.
    fn declare_local(&mut self, item: &Item) {
        if let Item::Use(import) = item {
            let mut names: Vec<&Ident> = Vec::new();
            use_names(&import.tree, None, &mut names);
            for name in names {
                let local: Local =
                    Local { name: name.unraw().to_string(), kind: LocalKind::Import, owner: self.owner.clone() };
                self.locals.entry(self.scope).or_default().push(local);
            }
            return;
        }
        let ident: &Ident = match item {
            Item::Struct(item) => &item.ident,
            Item::Enum(item) => &item.ident,
            Item::Union(item) => &item.ident,
            Item::Trait(item) => &item.ident,
            Item::TraitAlias(item) => &item.ident,
            Item::Type(item) => &item.ident,
            _ => return,
        };
        let local: Local = Local { name: ident.unraw().to_string(), kind: LocalKind::Item, owner: self.owner.clone() };
        self.locals.entry(self.scope).or_default().push(local);
    }
}

/// The attributes of an expression that may stand as a statement, `#[cfg(unix)] takes(node!(…));`.
fn expr_attrs(expr: &Expr) -> &[Attribute] {
    match expr {
        Expr::Assign(expr) => &expr.attrs,
        Expr::Await(expr) => &expr.attrs,
        Expr::Binary(expr) => &expr.attrs,
        Expr::Block(expr) => &expr.attrs,
        Expr::Call(expr) => &expr.attrs,
        Expr::Field(expr) => &expr.attrs,
        Expr::ForLoop(expr) => &expr.attrs,
        Expr::If(expr) => &expr.attrs,
        Expr::Loop(expr) => &expr.attrs,
        Expr::Macro(expr) => &expr.attrs,
        Expr::Match(expr) => &expr.attrs,
        Expr::MethodCall(expr) => &expr.attrs,
        Expr::Paren(expr) => &expr.attrs,
        Expr::Return(expr) => &expr.attrs,
        Expr::Try(expr) => &expr.attrs,
        Expr::Tuple(expr) => &expr.attrs,
        Expr::Unary(expr) => &expr.attrs,
        Expr::Unsafe(expr) => &expr.attrs,
        Expr::While(expr) => &expr.attrs,
        _ => &[],
    }
}

/// An item's identifier as a segment of the item path, and of its node path, without `r#`.
fn segment(ident: &Ident) -> (Vec<String>, String) {
    (vec![ident.unraw().to_string()], ident.unraw().to_string())
}

/// An `impl`'s segment of a node path, in Rust's own syntax: `Shop`, `<Wrap<T>>` for a self type with generic
/// arguments or of another kind, and `<Shop as From<u32>>` for a trait's impl, its types as written (spec §4.3).
fn impl_segment(item: &ItemImpl) -> String {
    let ty: String = shown(&item.self_ty.to_token_stream());
    let plain: bool = matches!(&*item.self_ty, Type::Path(path) if path.qself.is_none()
        && path.path.segments.iter().all(|segment: &syn::PathSegment| segment.arguments.is_none()));
    match &item.trait_ {
        Some((name, _)) => format!("<{ty} as {}>", shown(&name.to_token_stream())),
        None if plain => ty,
        None => format!("<{ty}>"),
    }
}

/// `Self`, as an impl or a trait `owner` brings it into scope.
fn self_type(owner: &str) -> Local {
    Local { name: "Self".to_owned(), kind: LocalKind::SelfType, owner: owner.to_owned() }
}

impl<'ast> Visit<'ast> for Walker {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.cfgs.extend(cfgs(&file.attrs));
        file.items.iter().for_each(|item: &Item| self.visit_item(item));
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if self.depth == 0 {
            self.declare(item);
            if let Item::Macro(call) = item
                && let Some(target) = Target::of(&call.mac)
            {
                let at: Position = path_start(&call.mac.path);
                self.includes.push(Include { module: self.module.clone(), position: at, target });
            }
        } else {
            self.declare_local(item);
        }
        match item {
            Item::Verbatim(tokens) => self.scan_trees(tokens),
            _ => visit::visit_item(self, item),
        }
    }

    fn visit_item_macro(&mut self, item: &'ast ItemMacro) {
        match &item.ident {
            Some(name) if item.mac.path.is_ident("macro_rules") => {
                self.macro_rules(&name.to_string(), &item.mac.tokens)
            }
            _ => visit::visit_item_macro(self, item),
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let Some((_, items)): &Option<(syn::token::Brace, Vec<Item>)> = &module.content else { return };
        let (item, depth, scope, chain): (Vec<String>, usize, usize, Vec<usize>) =
            (std::mem::take(&mut self.item), self.depth, self.scope, std::mem::take(&mut self.chain));
        let item_path: Vec<String> = std::mem::take(&mut self.item_path);
        let cfg_count: usize = self.cfgs.len();
        self.module.push(module.ident.unraw().to_string());
        self.modules.push(self.module.clone());
        self.cfgs.extend(cfgs(&module.attrs));
        self.depth = 0;
        self.scope = self.fresh_scope();
        items.iter().for_each(|item: &Item| self.visit_item(item));
        self.module.pop();
        self.cfgs.truncate(cfg_count);
        (self.item, self.depth, self.scope, self.chain) = (item, depth, scope, chain);
        self.item_path = item_path;
    }

    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        let owner: String = format!("fn {}", function.sig.ident.unraw());
        let locals: Vec<Local> = parameters(&function.sig.generics, &owner);
        let span: (Position, Position) =
            (position(function.sig.fn_token.span), end(function.block.brace_token.span.close()));
        self.within(segment(&function.sig.ident), &function.attrs, (owner, locals), span, |walker: &mut Walker| {
            walker.bind_inputs(&function.sig);
            walker.returning(&function.sig.output, &function.block, |walker: &mut Walker| {
                visit::visit_item_fn(walker, function)
            });
        });
    }

    fn visit_item_const(&mut self, item: &'ast ItemConst) {
        let owner: String = format!("const {}", item.ident.unraw());
        let locals: Vec<Local> = parameters(&item.generics, &owner);
        let span: (Position, Position) = (position(item.const_token.span), end(item.semi_token.spans[0]));
        self.within(segment(&item.ident), &item.attrs, (owner, locals), span, |walker: &mut Walker| {
            visit::visit_item_const(walker, item)
        });
    }

    fn visit_item_static(&mut self, item: &'ast ItemStatic) {
        let owner: String = format!("static {}", item.ident.unraw());
        let span: (Position, Position) = (position(item.static_token.span), end(item.semi_token.spans[0]));
        self.within(segment(&item.ident), &item.attrs, (owner, Vec::new()), span, |walker: &mut Walker| {
            visit::visit_item_static(walker, item)
        });
    }

    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        let path: (Vec<String>, String) = (naming::impl_path(item), impl_segment(item));
        let mut header: TokenStream = TokenStream::new();
        if let Some((name, _)) = &item.trait_ {
            header.extend(quote::quote!(#name for));
        }
        item.self_ty.to_tokens(&mut header);
        let owner: String = format!("impl {}", shown(&header));
        let mut locals: Vec<Local> = parameters(&item.generics, &owner);
        locals.push(self_type(&owner));
        let span: (Position, Position) = (position(item.impl_token.span), end(item.brace_token.span.close()));
        self.within(path, &item.attrs, (owner, locals), span, |walker: &mut Walker| {
            visit::visit_item_impl(walker, item)
        });
    }

    fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
        let owner: String = format!("trait {}", item.ident.unraw());
        let mut locals: Vec<Local> = parameters(&item.generics, &owner);
        locals.push(self_type(&owner));
        let span: (Position, Position) = (position(item.trait_token.span), end(item.brace_token.span.close()));
        self.within(segment(&item.ident), &item.attrs, (owner, locals), span, |walker: &mut Walker| {
            visit::visit_item_trait(walker, item)
        });
    }

    fn visit_impl_item_fn(&mut self, method: &'ast ImplItemFn) {
        let owner: String = format!("fn {}", method.sig.ident.unraw());
        let locals: Vec<Local> = parameters(&method.sig.generics, &owner);
        let span: (Position, Position) =
            (position(method.sig.fn_token.span), end(method.block.brace_token.span.close()));
        self.within(segment(&method.sig.ident), &method.attrs, (owner, locals), span, |walker: &mut Walker| {
            walker.bind_inputs(&method.sig);
            walker.returning(&method.sig.output, &method.block, |walker: &mut Walker| {
                visit::visit_impl_item_fn(walker, method)
            });
        });
    }

    fn visit_impl_item_const(&mut self, item: &'ast ImplItemConst) {
        let owner: String = format!("const {}", item.ident.unraw());
        let locals: Vec<Local> = parameters(&item.generics, &owner);
        let span: (Position, Position) = (position(item.const_token.span), end(item.semi_token.spans[0]));
        self.within(segment(&item.ident), &item.attrs, (owner, locals), span, |walker: &mut Walker| {
            visit::visit_impl_item_const(walker, item)
        });
    }

    fn visit_trait_item_fn(&mut self, method: &'ast TraitItemFn) {
        let owner: String = format!("fn {}", method.sig.ident.unraw());
        let locals: Vec<Local> = parameters(&method.sig.generics, &owner);
        let after: Position = match (&method.default, &method.semi_token) {
            (Some(block), _) => end(block.brace_token.span.close()),
            (None, Some(semi)) => end(semi.spans[0]),
            (None, None) => end(method.sig.span()),
        };
        let span: (Position, Position) = (position(method.sig.fn_token.span), after);
        self.within(segment(&method.sig.ident), &method.attrs, (owner, locals), span, |walker: &mut Walker| {
            walker.bind_inputs(&method.sig);
            match &method.default {
                Some(body) => walker.returning(&method.sig.output, body, |walker: &mut Walker| {
                    visit::visit_trait_item_fn(walker, method)
                }),
                None => visit::visit_trait_item_fn(walker, method),
            }
        });
    }

    fn visit_trait_item_const(&mut self, item: &'ast TraitItemConst) {
        let owner: String = format!("const {}", item.ident.unraw());
        let locals: Vec<Local> = parameters(&item.generics, &owner);
        let span: (Position, Position) = (position(item.const_token.span), end(item.semi_token.spans[0]));
        self.within(segment(&item.ident), &item.attrs, (owner, locals), span, |walker: &mut Walker| {
            visit::visit_trait_item_const(walker, item)
        });
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let (open, close): (Span, Span) = (block.brace_token.span.open(), block.brace_token.span.close());
        self.scoped(position(open), end(close), Region::Open, |walker: &mut Walker| visit::visit_block(walker, block));
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        let mut pending: bool = false;
        if let Some(init) = &local.init
            && let Some((name, ty)) = naming::binding(&local.pat)
        {
            let named: Option<String> = ty.and_then(naming::named_type);
            let positions: Vec<Position> = match &*init.expr {
                Expr::Macro(call) if is_node_macro(&call.mac.path) => {
                    vec![path_start(&call.mac.path)]
                }
                // A `let` that names a type names each `node!` its value may end with (spec §4.3).
                value if named.is_some() => tails(value),
                _ => Vec::new(),
            };
            if !positions.is_empty() {
                self.bound.push(Pending { positions, name: Some(name), named, head: None });
                pending = true;
            }
        }
        self.marked(&local.attrs, |walker: &mut Walker| visit::visit_local(walker, local));
        if pending {
            self.bound.pop();
        }
        // What a `let` binds is seen after it, so `let d = d.clone();` reads the `d` before it.
        let from: Position = end(local.semi_token.spans[0]);
        match bindings::simple(&local.pat) {
            Some((ident, ty)) => {
                let init: Init = match local.init.as_ref().map(|init: &syn::LocalInit| bindings::init_of(&init.expr)) {
                    Some(Init::Node(NodeShape::Graph(_))) => {
                        Init::Node(NodeShape::Graph(ty.and_then(naming::named_type)))
                    }
                    Some(init) => init,
                    None => Init::Unread,
                };
                self.bind(ident, from, BoundBy::Let, ty, init);
            }
            None => self.bind_pattern(&local.pat, from),
        }
    }

    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        let begin: Position = position(closure.inputs_begin.spans[0]);
        let transparent: bool = self.transparent.contains(&begin);
        self.scoped(begin, end_of(&closure.body), Region::Open, |walker: &mut Walker| {
            // A `node!` closure's parameters name its dependencies, the names around it (spec §3.1).
            if !transparent {
                closure.inputs.iter().for_each(|input: &Pat| walker.bind_param(input, None, begin));
            }
            visit::visit_expr_closure(walker, closure)
        });
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        let begin: Position = position(arm.pat.span());
        self.scoped(begin, end_of(&arm.body), Region::Open, |walker: &mut Walker| {
            walker.bind_pattern(&arm.pat, begin);
            visit::visit_arm(walker, arm)
        });
    }

    fn visit_expr_if(&mut self, expr: &'ast ExprIf) {
        // A condition's `let`s bind names seen in the branch it guards, and in the conditions after them.
        let begin: Position = position(expr.if_token.span);
        self.scoped(begin, end(expr.then_branch.brace_token.span.close()), Region::Open, |walker: &mut Walker| {
            for ident in lets(&expr.cond) {
                walker.bind(&ident, begin, BoundBy::Pattern, None, Init::Unread);
            }
            walker.visit_expr(&expr.cond);
            walker.visit_block(&expr.then_branch);
        });
        if let Some((_, otherwise)) = &expr.else_branch {
            self.visit_expr(otherwise);
        }
    }

    fn visit_expr_while(&mut self, expr: &'ast ExprWhile) {
        let begin: Position = position(expr.while_token.span);
        self.scoped(begin, end(expr.body.brace_token.span.close()), Region::Open, |walker: &mut Walker| {
            for ident in lets(&expr.cond) {
                walker.bind(&ident, begin, BoundBy::Pattern, None, Init::Unread);
            }
            visit::visit_expr_while(walker, expr)
        });
    }

    fn visit_expr_for_loop(&mut self, expr: &'ast ExprForLoop) {
        self.visit_pat(&expr.pat);
        self.visit_expr(&expr.expr);
        let (open, close): (Span, Span) = (expr.body.brace_token.span.open(), expr.body.brace_token.span.close());
        let begin: Position = position(open);
        self.scoped(begin, end(close), Region::Open, |walker: &mut Walker| {
            walker.bind_pattern(&expr.pat, begin);
            walker.visit_block(&expr.body)
        });
    }

    fn visit_stmt_macro(&mut self, stmt: &'ast StmtMacro) {
        self.marked(&stmt.attrs, |walker: &mut Walker| visit::visit_stmt_macro(walker, stmt));
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::Verbatim(tokens) => self.scan_trees(tokens),
            _ => self.marked(expr_attrs(expr), |walker: &mut Walker| visit::visit_expr(walker, expr)),
        }
    }

    fn visit_macro(&mut self, call: &'ast Macro) {
        let path: Vec<String> =
            call.path.segments.iter().map(|segment: &syn::PathSegment| segment.ident.to_string()).collect();
        let span: Span = match &call.delimiter {
            MacroDelimiter::Paren(paren) => paren.span.join(),
            MacroDelimiter::Brace(brace) => brace.span.join(),
            MacroDelimiter::Bracket(bracket) => bracket.span.join(),
        };
        self.call(call.path.leading_colon.is_some(), &path, path_start(&call.path), span, &call.tokens);
    }
}
