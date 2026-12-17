// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The walk over a file's syntax tree that finds its sites, on tokens lexed by proc-macro2's fallback.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use proc_macro2::{Delimiter, LineColumn, Spacing, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Expr, GenericParam, Generics, Ident, ImplItemConst, ImplItemFn, Item, ItemConst, ItemFn,
    ItemImpl, ItemMod, ItemStatic, ItemTrait, Macro, Meta, Stmt, StmtMacro, Token, TraitItemConst, TraitItemFn,
    UseTree,
};

use super::naming::{self, Found};
use super::{Call, Declared, FileSites, Local, LocalKind, NotFound, Position};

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

fn walk(source: &str) -> Result<FileSites, NotFound> {
    let file: syn::File = syn::parse_file(source).map_err(|_: syn::Error| NotFound::Unparsed)?;
    let mut walker: Walker = Walker::default();
    walker.visit_file(&file);
    let Walker { mut found, calls, declared, chains, locals, .. }: Walker = walker;
    // A type declared in an item's body is in scope in all of it, before its declaration too, so a
    // site's locals are read once the whole file is walked.
    for site in &mut found {
        let chain: &[usize] = chains.get(&site.scope).map_or(&[], Vec::as_slice);
        site.locals = chain.iter().filter_map(|scope: &usize| locals.get(scope)).flatten().cloned().collect();
    }
    Ok(FileSites { sites: naming::number(found), calls, declared })
}

/// The position a span starts at.
fn position(span: Span) -> Position {
    let start: LineColumn = span.start();
    Position { line: start.line, column: start.column + 1 }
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

/// Tokens as a message shows them, as written: `Wrap<T>`, not `Wrap < T >` as they print.
fn shown(tokens: &TokenStream) -> String {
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

/// A `let` whose initializer is a `node!` call, waiting for the walk to reach the call.
struct Bound {
    position: Position,
    name: String,
    named: Option<String>,
}

/// A macro call found in tokens that do not parse: its path, its tokens, and where the walk goes on.
struct RawCall {
    position: Position,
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

/// The macro call that starts at `at` in `trees`, `path!(…)`; `macro_rules!` yields its name and no tokens.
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
        let tokens: TokenStream = TokenStream::new();
        return Some(RawCall { position: start, leading, path, tokens, next: next + 3 });
    }
    match trees.get(next + 1) {
        Some(TokenTree::Group(group)) if group.delimiter() != Delimiter::None => {
            Some(RawCall { position: start, leading, path, tokens: group.stream(), next: next + 2 })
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
    bound: Option<Bound>,
    found: Vec<Found>,
    calls: Vec<Call>,
    declared: Vec<Declared>,
    /// Each item's chain, by its number.
    chains: HashMap<usize, Vec<usize>>,
    /// The names each item brings into scope, by its number: its parameters, then the types its body declares.
    locals: HashMap<usize, Vec<Local>>,
}

impl Walker {
    /// A number for an item the walk enters.
    fn fresh_scope(&mut self) -> usize {
        self.scopes += 1;
        self.scopes
    }

    /// Walks the item `owner`, which adds `segments` to the item path and `locals` to the names in
    /// scope, with the `cfg`s among its `attrs`.
    fn within(
        &mut self,
        segments: Vec<String>,
        attrs: &[Attribute],
        owner: String,
        locals: Vec<Local>,
        walk: impl FnOnce(&mut Walker),
    ) {
        let (items, cfg_count, scope): (usize, usize, usize) = (self.item.len(), self.cfgs.len(), self.scope);
        let outer: String = std::mem::replace(&mut self.owner, owner);
        self.item.extend(segments);
        self.cfgs.extend(cfgs(attrs));
        self.depth += 1;
        self.scope = self.fresh_scope();
        self.chain.push(self.scope);
        self.chains.insert(self.scope, self.chain.clone());
        self.locals.insert(self.scope, locals);
        walk(self);
        self.item.truncate(items);
        self.cfgs.truncate(cfg_count);
        self.depth -= 1;
        self.chain.pop();
        self.scope = scope;
        self.owner = outer;
    }

    /// Walks what `attrs` mark, with their `cfg`s.
    fn marked(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Walker)) {
        let cfg_count: usize = self.cfgs.len();
        self.cfgs.extend(cfgs(attrs));
        walk(self);
        self.cfgs.truncate(cfg_count);
    }

    /// Records a call of `node!` or `types!()`, by its whole path, then walks its tokens; a call of
    /// another macro whose path ends in `node` is none of lithia's.
    fn call(&mut self, leading: bool, path: &[String], position: Position, tokens: &TokenStream) {
        if !leading && path == ["macro_rules"] {
            return;
        }
        match naming::lithia_macro(leading, path) {
            Some("node") => self.site(position, tokens),
            Some(_) => self.calls.push(Call { position, module: self.module.clone(), depth: self.depth }),
            None => {}
        }
        self.scan(tokens);
    }

    /// Records the `node!` call at `position`, bound if the `let` around it waits for it.
    fn site(&mut self, position: Position, tokens: &TokenStream) {
        let bound: Option<Bound> = self.bound.take_if(|bound: &mut Bound| bound.position == position);
        let (bound, named): (Option<String>, Option<String>) = match bound {
            Some(Bound { name, named, .. }) => (Some(name), named),
            None => (None, None),
        };
        self.found.push(Found {
            position,
            module: self.module.clone(),
            item: self.item.clone(),
            scope: self.scope,
            bound,
            named,
            cfgs: self.cfgs.clone(),
            tokens: tokens.to_string(),
            locals: Vec::new(),
        });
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
                self.call(call.leading, &call.path, call.position, &call.tokens);
                at = call.next;
                continue;
            }
            if let TokenTree::Group(group) = &trees[at] {
                self.scan(&group.stream());
            }
            at += 1;
        }
    }

    /// Records the names a module-level item declares in the type namespace.
    fn declare(&mut self, item: &Item) {
        let mut names: Vec<&Ident> = Vec::new();
        let (attrs, ident): (&[Attribute], Option<&Ident>) = match item {
            Item::Struct(item) => (&item.attrs, Some(&item.ident)),
            Item::Enum(item) => (&item.attrs, Some(&item.ident)),
            Item::Union(item) => (&item.attrs, Some(&item.ident)),
            Item::Trait(item) => (&item.attrs, Some(&item.ident)),
            Item::TraitAlias(item) => (&item.attrs, Some(&item.ident)),
            Item::Type(item) => (&item.attrs, Some(&item.ident)),
            Item::Mod(item) => (&item.attrs, Some(&item.ident)),
            Item::ExternCrate(item) => {
                let name: &Ident = item.rename.as_ref().map_or(&item.ident, |(_, rename): &(Token![as], Ident)| rename);
                (&item.attrs, (name != "_").then_some(name))
            }
            Item::Use(item) => {
                use_names(&item.tree, None, &mut names);
                (&item.attrs, None)
            }
            _ => return,
        };
        names.extend(ident);
        let mut item_cfgs: Vec<String> = self.cfgs.clone();
        item_cfgs.extend(cfgs(attrs));
        for name in names {
            self.declared.push(Declared {
                module: self.module.clone(),
                name: name.unraw().to_string(),
                position: position(name.span()),
                cfgs: item_cfgs.clone(),
            });
        }
    }

    /// Records a type an item's body declares, which a type defined at module level cannot name.
    fn declare_local(&mut self, item: &Item) {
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

/// An item's identifier as a segment of the item path, without `r#`.
fn segment(ident: &Ident) -> Vec<String> {
    vec![ident.unraw().to_string()]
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
        } else {
            self.declare_local(item);
        }
        match item {
            Item::Verbatim(tokens) => self.scan_trees(tokens),
            _ => visit::visit_item(self, item),
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let Some((_, items)): &Option<(syn::token::Brace, Vec<Item>)> = &module.content else { return };
        let (item, depth, scope, chain): (Vec<String>, usize, usize, Vec<usize>) =
            (std::mem::take(&mut self.item), self.depth, self.scope, std::mem::take(&mut self.chain));
        let cfg_count: usize = self.cfgs.len();
        self.module.push(module.ident.unraw().to_string());
        self.cfgs.extend(cfgs(&module.attrs));
        self.depth = 0;
        self.scope = self.fresh_scope();
        items.iter().for_each(|item: &Item| self.visit_item(item));
        self.module.pop();
        self.cfgs.truncate(cfg_count);
        (self.item, self.depth, self.scope, self.chain) = (item, depth, scope, chain);
    }

    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        let owner: String = format!("fn {}", function.sig.ident.unraw());
        let locals: Vec<Local> = parameters(&function.sig.generics, &owner);
        self.within(segment(&function.sig.ident), &function.attrs, owner, locals, |walker: &mut Walker| {
            visit::visit_item_fn(walker, function)
        });
    }

    fn visit_item_const(&mut self, item: &'ast ItemConst) {
        let owner: String = format!("const {}", item.ident.unraw());
        let locals: Vec<Local> = parameters(&item.generics, &owner);
        self.within(segment(&item.ident), &item.attrs, owner, locals, |walker: &mut Walker| {
            visit::visit_item_const(walker, item)
        });
    }

    fn visit_item_static(&mut self, item: &'ast ItemStatic) {
        let owner: String = format!("static {}", item.ident.unraw());
        self.within(segment(&item.ident), &item.attrs, owner, Vec::new(), |walker: &mut Walker| {
            visit::visit_item_static(walker, item)
        });
    }

    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        let path: Vec<String> = naming::impl_path(item);
        let mut header: TokenStream = TokenStream::new();
        if let Some((name, _)) = &item.trait_ {
            header.extend(quote::quote!(#name for));
        }
        item.self_ty.to_tokens(&mut header);
        let owner: String = format!("impl {}", shown(&header));
        let mut locals: Vec<Local> = parameters(&item.generics, &owner);
        locals.push(self_type(&owner));
        self.within(path, &item.attrs, owner, locals, |walker: &mut Walker| visit::visit_item_impl(walker, item));
    }

    fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
        let owner: String = format!("trait {}", item.ident.unraw());
        let mut locals: Vec<Local> = parameters(&item.generics, &owner);
        locals.push(self_type(&owner));
        self.within(segment(&item.ident), &item.attrs, owner, locals, |walker: &mut Walker| {
            visit::visit_item_trait(walker, item)
        });
    }

    fn visit_impl_item_fn(&mut self, method: &'ast ImplItemFn) {
        let owner: String = format!("fn {}", method.sig.ident.unraw());
        let locals: Vec<Local> = parameters(&method.sig.generics, &owner);
        self.within(segment(&method.sig.ident), &method.attrs, owner, locals, |walker: &mut Walker| {
            visit::visit_impl_item_fn(walker, method)
        });
    }

    fn visit_impl_item_const(&mut self, item: &'ast ImplItemConst) {
        let owner: String = format!("const {}", item.ident.unraw());
        let locals: Vec<Local> = parameters(&item.generics, &owner);
        self.within(segment(&item.ident), &item.attrs, owner, locals, |walker: &mut Walker| {
            visit::visit_impl_item_const(walker, item)
        });
    }

    fn visit_trait_item_fn(&mut self, method: &'ast TraitItemFn) {
        let owner: String = format!("fn {}", method.sig.ident.unraw());
        let locals: Vec<Local> = parameters(&method.sig.generics, &owner);
        self.within(segment(&method.sig.ident), &method.attrs, owner, locals, |walker: &mut Walker| {
            visit::visit_trait_item_fn(walker, method)
        });
    }

    fn visit_trait_item_const(&mut self, item: &'ast TraitItemConst) {
        let owner: String = format!("const {}", item.ident.unraw());
        let locals: Vec<Local> = parameters(&item.generics, &owner);
        self.within(segment(&item.ident), &item.attrs, owner, locals, |walker: &mut Walker| {
            visit::visit_trait_item_const(walker, item)
        });
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let Some(init) = &local.init
            && let Expr::Macro(call) = &*init.expr
            && naming::macro_of(&call.mac.path) == Some("node")
            && let Some((name, ty)) = naming::binding(&local.pat)
        {
            let named: Option<String> = ty.and_then(naming::named_type);
            self.bound = Some(Bound { position: path_start(&call.mac.path), name, named });
        }
        self.marked(&local.attrs, |walker: &mut Walker| visit::visit_local(walker, local));
        self.bound = None;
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
        self.call(call.path.leading_colon.is_some(), &path, path_start(&call.path), &call.tokens);
    }
}
