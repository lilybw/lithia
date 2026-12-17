// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The walk over a file's syntax tree that finds its sites, on tokens lexed by proc-macro2's fallback.

use std::sync::{Mutex, MutexGuard, PoisonError};

use proc_macro2::{Delimiter, LineColumn, Spacing, Span, TokenStream, TokenTree};
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Expr, Ident, ImplItemConst, ImplItemFn, Item, ItemConst, ItemFn, ItemImpl, ItemMod, ItemStatic,
    ItemTrait, Local, Macro, Stmt, StmtMacro, Token, TraitItemConst, TraitItemFn, UseTree,
};

use super::naming::{self, Found};
use super::{Call, Declared, FileSites, NotFound, Position};

/// Held while proc-macro2 is forced onto its fallback, which is global to the process.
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

fn walk(source: &str) -> Result<FileSites, NotFound> {
    let file: syn::File = syn::parse_file(source).map_err(|_: syn::Error| NotFound::Unparsed)?;
    let mut walker: Walker = Walker::default();
    walker.visit_file(&file);
    let Walker { found, calls, declared, .. }: Walker = walker;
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

/// The `#[cfg(…)]` among `attrs`, each written as an outer attribute.
fn cfgs(attrs: &[Attribute]) -> impl Iterator<Item = String> + '_ {
    attrs
        .iter()
        .filter(|attr: &&Attribute| attr.path().is_ident("cfg"))
        .map(|attr: &Attribute| format!("#[{}]", attr.meta.to_token_stream()))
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

/// A `let` whose initializer is a `node!` call, waiting for the walk to reach the call.
struct Bound {
    position: Position,
    name: String,
    named: Option<String>,
}

/// A macro call found in tokens that do not parse: its name, its tokens, and where the walk goes on.
struct RawCall {
    position: Position,
    name: String,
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
    let mut next: usize = if path_sep(trees, at) { at + 2 } else { at };
    let Some(TokenTree::Ident(first)): Option<&TokenTree> = trees.get(next) else { return None };
    let mut name: &Ident = first;
    next += 1;
    while path_sep(trees, next) {
        let Some(TokenTree::Ident(segment)): Option<&TokenTree> = trees.get(next + 2) else { return None };
        name = segment;
        next += 3;
    }
    let Some(TokenTree::Punct(bang)): Option<&TokenTree> = trees.get(next) else { return None };
    if bang.as_char() != '!' {
        return None;
    }
    let start: Position = position(trees[at].span());
    if name == "macro_rules" {
        let tokens: TokenStream = TokenStream::new();
        return Some(RawCall { position: start, name: name.to_string(), tokens, next: next + 3 });
    }
    match trees.get(next + 1) {
        Some(TokenTree::Group(group)) if group.delimiter() != Delimiter::None => {
            Some(RawCall { position: start, name: name.to_string(), tokens: group.stream(), next: next + 2 })
        }
        _ => None,
    }
}

/// Walks a file in the order it is written, keeping where it is: module, item, `cfg`s.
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
    bound: Option<Bound>,
    found: Vec<Found>,
    calls: Vec<Call>,
    declared: Vec<Declared>,
}

impl Walker {
    /// A number for an item the walk enters.
    fn fresh_scope(&mut self) -> usize {
        self.scopes += 1;
        self.scopes
    }

    /// Walks an item that adds `segments` to the item path, with the `cfg`s among its `attrs`.
    fn within(&mut self, segments: Vec<String>, attrs: &[Attribute], walk: impl FnOnce(&mut Walker)) {
        let (items, cfg_count, scope): (usize, usize, usize) = (self.item.len(), self.cfgs.len(), self.scope);
        self.item.extend(segments);
        self.cfgs.extend(cfgs(attrs));
        self.depth += 1;
        self.scope = self.fresh_scope();
        walk(self);
        self.item.truncate(items);
        self.cfgs.truncate(cfg_count);
        self.depth -= 1;
        self.scope = scope;
    }

    /// Walks what `attrs` mark, with their `cfg`s.
    fn marked(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Walker)) {
        let cfg_count: usize = self.cfgs.len();
        self.cfgs.extend(cfgs(attrs));
        walk(self);
        self.cfgs.truncate(cfg_count);
    }

    /// Records a macro call by its path's last segment, then walks its tokens.
    fn call(&mut self, name: &str, position: Position, tokens: &TokenStream) {
        match name {
            "macro_rules" => return,
            "node" => self.site(position, tokens),
            "types" => self.calls.push(Call { position, module: self.module.clone() }),
            _ => {}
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
                self.call(&call.name, call.position, &call.tokens);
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
}

/// An item's identifier as a segment of the item path, without `r#`.
fn segment(ident: &Ident) -> Vec<String> {
    vec![ident.unraw().to_string()]
}

impl<'ast> Visit<'ast> for Walker {
    fn visit_file(&mut self, file: &'ast syn::File) {
        self.cfgs.extend(cfgs(&file.attrs));
        file.items.iter().for_each(|item: &Item| self.visit_item(item));
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if self.depth == 0 {
            self.declare(item);
        }
        match item {
            Item::Verbatim(tokens) => self.scan_trees(tokens),
            _ => visit::visit_item(self, item),
        }
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let Some((_, items)): &Option<(syn::token::Brace, Vec<Item>)> = &module.content else { return };
        let (item, depth, scope): (Vec<String>, usize, usize) =
            (std::mem::take(&mut self.item), self.depth, self.scope);
        let cfg_count: usize = self.cfgs.len();
        self.module.push(module.ident.unraw().to_string());
        self.cfgs.extend(cfgs(&module.attrs));
        self.depth = 0;
        self.scope = self.fresh_scope();
        items.iter().for_each(|item: &Item| self.visit_item(item));
        self.module.pop();
        self.cfgs.truncate(cfg_count);
        (self.item, self.depth, self.scope) = (item, depth, scope);
    }

    fn visit_item_fn(&mut self, function: &'ast ItemFn) {
        self.within(segment(&function.sig.ident), &function.attrs, |walker: &mut Walker| {
            visit::visit_item_fn(walker, function)
        });
    }

    fn visit_item_const(&mut self, item: &'ast ItemConst) {
        self.within(segment(&item.ident), &item.attrs, |walker: &mut Walker| visit::visit_item_const(walker, item));
    }

    fn visit_item_static(&mut self, item: &'ast ItemStatic) {
        self.within(segment(&item.ident), &item.attrs, |walker: &mut Walker| visit::visit_item_static(walker, item));
    }

    fn visit_item_impl(&mut self, item: &'ast ItemImpl) {
        let path: Vec<String> = naming::impl_path(item);
        self.within(path, &item.attrs, |walker: &mut Walker| visit::visit_item_impl(walker, item));
    }

    fn visit_item_trait(&mut self, item: &'ast ItemTrait) {
        self.within(segment(&item.ident), &item.attrs, |walker: &mut Walker| visit::visit_item_trait(walker, item));
    }

    fn visit_impl_item_fn(&mut self, method: &'ast ImplItemFn) {
        self.within(segment(&method.sig.ident), &method.attrs, |walker: &mut Walker| {
            visit::visit_impl_item_fn(walker, method)
        });
    }

    fn visit_impl_item_const(&mut self, item: &'ast ImplItemConst) {
        self.within(segment(&item.ident), &item.attrs, |walker: &mut Walker| {
            visit::visit_impl_item_const(walker, item)
        });
    }

    fn visit_trait_item_fn(&mut self, method: &'ast TraitItemFn) {
        self.within(segment(&method.sig.ident), &method.attrs, |walker: &mut Walker| {
            visit::visit_trait_item_fn(walker, method)
        });
    }

    fn visit_trait_item_const(&mut self, item: &'ast TraitItemConst) {
        self.within(segment(&item.ident), &item.attrs, |walker: &mut Walker| {
            visit::visit_trait_item_const(walker, item)
        });
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init
            && let Expr::Macro(call) = &*init.expr
            && naming::is_node(&call.mac.path)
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
            _ => visit::visit_expr(self, expr),
        }
    }

    fn visit_macro(&mut self, call: &'ast Macro) {
        let Some(last): Option<&syn::PathSegment> = call.path.segments.last() else { return };
        self.call(&last.ident.to_string(), path_start(&call.path), &call.tokens);
    }
}
