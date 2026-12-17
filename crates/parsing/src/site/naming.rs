// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The naming rule: which item and binding name a site, the name they give, and which names collide.

use std::collections::HashMap;

use syn::ext::IdentExt;
use syn::{
    Expr, GenericArgument, ItemImpl, Lit, Pat, PatIdent, PatType, Path, PathArguments, Stmt, Type, TypeParamBound,
};

use super::{Binding, Collision, Declared, Position, Rival, Site};
use crate::NodeInput;

/// A site as the walk finds it, before its ordinal is counted.
pub(super) struct Found {
    pub(super) position: Position,
    pub(super) module: Vec<String>,
    pub(super) item: Vec<String>,
    /// The item it stands in, one number for each item the walk enters.
    pub(super) scope: usize,
    /// The name its `let` binds, if the `let`'s initializer is the call itself.
    pub(super) bound: Option<String>,
    pub(super) named: Option<String>,
    pub(super) cfgs: Vec<String>,
    pub(super) tokens: String,
}

/// Whether a macro path calls `node!`: it ends in `node`.
pub(super) fn is_node(path: &Path) -> bool {
    path.segments.last().is_some_and(|segment: &syn::PathSegment| segment.ident == "node")
}

/// The identifier a `let` binds and its annotation, where its pattern is `x` or `mut x`.
pub(super) fn binding(pat: &Pat) -> Option<(String, Option<&Type>)> {
    let (pat, ty): (&Pat, Option<&Type>) = match pat {
        Pat::Type(PatType { pat, ty, .. }) => (pat, Some(ty)),
        other => (other, None),
    };
    match pat {
        Pat::Ident(PatIdent { by_ref: None, subpat: None, ident, .. }) => Some((ident.unraw().to_string(), ty)),
        _ => None,
    }
}

/// The name an annotation gives its site: a bare identifier other than `Self`, with no path or generics.
pub(super) fn named_type(ty: &Type) -> Option<String> {
    let Type::Path(path): &Type = ty else { return None };
    if path.qself.is_some() || path.path.leading_colon.is_some() || path.path.segments.len() != 1 {
        return None;
    }
    let segment: &syn::PathSegment = &path.path.segments[0];
    let bare: bool = matches!(segment.arguments, PathArguments::None) && segment.ident != "Self";
    bare.then(|| segment.ident.unraw().to_string())
}

/// An `impl`'s part of an item path: its self type, then its trait, each spelled with its generic
/// arguments, so two impls' names collide only where the impls would: `impl From<u32> for Shop` is `Shop`, `FromU32`.
pub(super) fn impl_path(item: &ItemImpl) -> Vec<String> {
    let mut path: Vec<String> = Vec::with_capacity(2);
    path.extend(spelled(|out: &mut String| spell_type(&item.self_ty, out)));
    path.extend(
        item.trait_.as_ref().and_then(|(name, _): &(Path, _)| spelled(|out: &mut String| spell_path(name, out))),
    );
    path
}

/// What `spell` writes, made a fixed point of `pascal` so the name and the URL show it alike; `None` if empty.
fn spelled(spell: impl FnOnce(&mut String)) -> Option<String> {
    let mut out: String = String::new();
    spell(&mut out);
    (!out.is_empty()).then(|| pascal(&out))
}

/// Spells a type as identifiers in PascalCase, in the order written, its lifetimes left out:
/// `&mut [Vec<u8>; 4]` is `RefMutArray4VecU8`, `(A, B)` is `TupleAB`, `dyn Fn(u32) -> bool` is `DynFnU32Bool`.
fn spell_type(ty: &Type, out: &mut String) {
    match ty {
        Type::Path(path) => {
            if let Some(qself) = &path.qself {
                spell_type(&qself.ty, out);
                // `<T as Trait>::Item` is `T`, `Trait`, `Item`: the trait by its last identifier, as any path.
                let trait_end: usize = qself.position.min(path.path.segments.len());
                path.path
                    .segments
                    .iter()
                    .skip(trait_end.saturating_sub(1))
                    .for_each(|segment: &syn::PathSegment| spell_segment(segment, out));
            } else {
                spell_path(&path.path, out);
            }
        }
        Type::Reference(reference) => {
            out.push_str(if reference.mutability.is_some() { "RefMut" } else { "Ref" });
            spell_type(&reference.elem, out);
        }
        Type::Ptr(pointer) => {
            out.push_str(match pointer.mutability {
                syn::PointerMutability::Const(_) => "ConstPtr",
                syn::PointerMutability::Mut(_) => "MutPtr",
            });
            spell_type(&pointer.elem, out);
        }
        Type::Slice(slice) => {
            out.push_str("Slice");
            spell_type(&slice.elem, out);
        }
        Type::Array(array) => {
            out.push_str("Array");
            spell_expr(&array.len, out);
            spell_type(&array.elem, out);
        }
        Type::Tuple(tuple) if tuple.elems.is_empty() => out.push_str("Unit"),
        Type::Tuple(tuple) => {
            out.push_str("Tuple");
            tuple.elems.iter().for_each(|elem: &Type| spell_type(elem, out));
        }
        Type::Paren(paren) => spell_type(&paren.elem, out),
        Type::Group(group) => spell_type(&group.elem, out),
        Type::TraitObject(object) => {
            out.push_str("Dyn");
            spell_bounds(object.bounds.iter(), out);
        }
        Type::ImplTrait(bounds) => {
            out.push_str("Impl");
            spell_bounds(bounds.bounds.iter(), out);
        }
        Type::FnPtr(function) => {
            out.push_str("Fn");
            function.inputs.iter().for_each(|input: &syn::NamedArg| spell_type(&input.ty, out));
            if let syn::ReturnType::Type(_, output) = &function.output {
                spell_type(output, out);
            }
        }
        Type::Never(_) => out.push_str("Never"),
        Type::Macro(call) => {
            spell_ident(call.mac.path.segments.last().map(|segment: &syn::PathSegment| &segment.ident), out)
        }
        _ => {}
    }
}

/// Spells a path by its last segment, with that segment's generic arguments.
fn spell_path(path: &Path, out: &mut String) {
    if let Some(last) = path.segments.last() {
        spell_segment(last, out);
    }
}

/// Spells a path segment: its identifier, then its arguments in order, `Fn(A) -> B` as `FnAB`.
fn spell_segment(segment: &syn::PathSegment, out: &mut String) {
    spell_ident(Some(&segment.ident), out);
    match &segment.arguments {
        PathArguments::None => {}
        PathArguments::AngleBracketed(arguments) => spell_arguments(arguments, out),
        PathArguments::Parenthesized(arguments) => {
            arguments.inputs.iter().for_each(|input: &syn::NamedArg| spell_type(&input.ty, out));
            if let syn::ReturnType::Type(_, output) = &arguments.output {
                spell_type(output, out);
            }
        }
    }
}

/// Spells angle-bracketed arguments in order; `Item = u32` is `ItemU32`, a lifetime nothing.
fn spell_arguments(arguments: &syn::AngleBracketedGenericArguments, out: &mut String) {
    for argument in &arguments.args {
        match argument {
            GenericArgument::Type(ty) => spell_type(ty, out),
            GenericArgument::Const(value) => spell_expr(value, out),
            GenericArgument::AssocType(assoc) => {
                spell_ident(Some(&assoc.ident), out);
                assoc
                    .generics
                    .iter()
                    .for_each(|generics: &syn::AngleBracketedGenericArguments| spell_arguments(generics, out));
                spell_type(&assoc.ty, out);
            }
            GenericArgument::AssocConst(assoc) => {
                spell_ident(Some(&assoc.ident), out);
                assoc
                    .generics
                    .iter()
                    .for_each(|generics: &syn::AngleBracketedGenericArguments| spell_arguments(generics, out));
                spell_expr(&assoc.value, out);
            }
            GenericArgument::Constraint(constraint) => {
                spell_ident(Some(&constraint.ident), out);
                constraint
                    .generics
                    .iter()
                    .for_each(|generics: &syn::AngleBracketedGenericArguments| spell_arguments(generics, out));
                spell_bounds(constraint.bounds.iter(), out);
            }
            _ => {}
        }
    }
}

/// Spells the traits among bounds, in order; lifetimes and `use<…>` are left out.
fn spell_bounds<'a>(bounds: impl Iterator<Item = &'a TypeParamBound>, out: &mut String) {
    for bound in bounds {
        if let TypeParamBound::Trait(bound) = bound {
            spell_path(&bound.path, out);
        }
    }
}

/// Spells a const argument or an array's length: a literal's digits or `True`/`False`, a path's last
/// identifier, a block's one expression; any other expression is left out.
fn spell_expr(expr: &Expr, out: &mut String) {
    match expr {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Int(int) => out.push_str(int.base10_digits()),
            Lit::Bool(boolean) => out.push_str(if boolean.value { "True" } else { "False" }),
            _ => {}
        },
        Expr::Path(path) if path.qself.is_none() => spell_path(&path.path, out),
        Expr::Block(block) => {
            if let [Stmt::Expr(inner, None)] = block.block.stmts.as_slice() {
                spell_expr(inner, out);
            }
        }
        Expr::Group(group) => spell_expr(&group.expr, out),
        Expr::Paren(paren) => spell_expr(&paren.expr, out),
        _ => {}
    }
}

/// Spells an identifier in PascalCase, without `r#`.
fn spell_ident(ident: Option<&syn::Ident>, out: &mut String) {
    if let Some(ident) = ident {
        out.push_str(&pascal(&ident.unraw().to_string()));
    }
}

/// Counts each item's repeated bindings and unbound sites, in the order they are written.
pub(super) fn number(mut found: Vec<Found>) -> Vec<Site> {
    found.sort_by_key(|found: &Found| found.position);
    let mut unbound: HashMap<usize, usize> = HashMap::new();
    let mut bound: HashMap<(usize, String), usize> = HashMap::new();
    let mut sites: Vec<Site> = Vec::with_capacity(found.len());
    for Found { position, module, item, scope, bound: name, named, cfgs, tokens } in found {
        let binding: Binding = match name {
            Some(name) => {
                let ordinal: &mut usize = bound.entry((scope, pascal(&name))).or_insert(0);
                *ordinal += 1;
                Binding::Let { name, ordinal: *ordinal }
            }
            None => {
                let ordinal: &mut usize = unbound.entry(scope).or_insert(0);
                *ordinal += 1;
                Binding::Unbound(*ordinal)
            }
        };
        sites.push(Site { position, module, item, binding, named, cfgs, tokens });
    }
    sites
}

/// A snake_case, SCREAMING_CASE or PascalCase identifier in PascalCase: `make_store` is `MakeStore`.
pub(crate) fn pascal(word: &str) -> String {
    let mut pascal: String = String::new();
    for part in word.strip_prefix("r#").unwrap_or(word).split('_') {
        let shouted: bool = !part.chars().any(char::is_lowercase);
        let mut chars: std::str::Chars<'_> = part.chars();
        pascal.extend(chars.next().map(char::to_uppercase).into_iter().flatten());
        if shouted {
            pascal.extend(chars.flat_map(char::to_lowercase));
        } else {
            pascal.push_str(chars.as_str());
        }
    }
    pascal
}

impl Site {
    /// The name of the site's types: the type its `let` names, else its item path then its binding.
    /// `let todos = node!(…)` in `fn make_store` is `MakeStoreTodos`; a second `todos` is `MakeStoreTodos2`.
    pub fn name(&self) -> String {
        if let Some(named) = &self.named {
            return named.clone();
        }
        let mut name: String = self.item.iter().map(|segment: &String| pascal(segment)).collect();
        match &self.binding {
            Binding::Let { name: binding, ordinal } => {
                name.push_str(&pascal(binding));
                if *ordinal > 1 {
                    name.push_str(&ordinal.to_string());
                }
            }
            Binding::Unbound(ordinal) => name.push_str(&format!("Node{ordinal}")),
        }
        name
    }

    /// The site's route below its module: its item path, `_` where it has none, then its binding.
    /// `let todos = node!(…)` in `fn make_store` is `make_store/todos`, whatever module it is in.
    pub fn url(&self) -> String {
        let binding: String = match &self.binding {
            Binding::Let { name, ordinal: 1 } => name.clone(),
            Binding::Let { name, ordinal } => format!("{name}-{ordinal}"),
            Binding::Unbound(ordinal) => format!("node-{ordinal}"),
        };
        let item: String = if self.item.is_empty() { "_".to_owned() } else { self.item.join("/") };
        format!("{item}/{binding}")
    }

    /// Whether the site's tokens are `tokens`, a macro's input as it prints, whitespace aside.
    pub fn written_as(&self, tokens: &str) -> bool {
        let tight = |text: &'_ str| -> String { text.chars().filter(|c: &char| !c.is_whitespace()).collect() };
        tight(&self.tokens) == tight(tokens)
    }

    /// The call's input, parsed; `None` if it does not parse, which its `node!` reports.
    pub fn input(&self) -> Option<NodeInput> {
        syn::parse_str(&self.tokens).ok()
    }

    /// Whether the call makes a sub-graph, which has a type and a name; a leaf has neither, and its
    /// annotation, as in `let n: Count = node!(0)`, names a type declared elsewhere.
    pub fn makes_sub_graph(&self) -> bool {
        self.input().is_some_and(|input: NodeInput| input.hosted.is_some())
    }
}

/// What a `node!` call's sub-graph type is known by: its name, and its route below its module (spec §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Naming {
    /// The type's name: `Site::name()`, or the fallback's.
    pub name: String,
    /// The item path and binding joined with `/`, which follow `module_path!()` in the type's URL.
    pub route: String,
    /// The type the site's `let` names, which its module's `types!()` defines; `None` for an unnamed site.
    pub named: Option<Named>,
}

/// A site named by its `let`, `let pos: Pos = node!(…)`, and whether its module's `types!()` defines `Pos` (spec §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// The type's name, `Pos`.
    pub name: String,
    /// Whether the site's module calls `types!()`.
    pub declared: bool,
    /// What takes the name before the site: an item the module declares, or an earlier named site.
    pub taken: Option<Rival>,
}

impl Naming {
    /// The naming of a site found in `sites`, the sites of its file.
    pub fn of(sites: &super::FileSites, site: &Site) -> Naming {
        let named: Option<Named> = site.named.as_ref().map(|name: &String| Named {
            name: name.clone(),
            declared: sites.declares_types(&site.module),
            taken: sites.taken(site),
        });
        Naming { name: site.name(), route: site.url(), named }
    }

    /// The naming of a call whose site is not found: `Node` and its position, `NodeL12C5`, with the item `_`.
    /// It is stable only while nothing above the call moves; see `Naming::of_call` for when it applies.
    pub fn fallback(line: usize, column: usize) -> Naming {
        let name: String = format!("NodeL{line}C{column}");
        Naming { route: format!("_/{name}"), name, named: None }
    }

    /// Names the call at `line` and `column` of `file`, whose input prints as `tokens`; falls back without error.
    /// `Naming::of_call(None, 3, 9, "5")` is `Naming::fallback(3, 9)`.
    pub fn of_call(file: Option<&std::path::Path>, line: usize, column: usize, tokens: &str) -> Naming {
        // The fallback, in one place. The call's site is read from its file, by the position its span
        // gives, and taken only if its tokens are the macro's own input. Anything else falls back:
        // a file the compiler names but cannot be read (rust-analyzer, a remapped path), a file that
        // does not parse, a position no call of the file starts at (a call `macro_rules!` or another
        // macro writes, a field's form, which its sub-graph's own `node!` reads), and a call whose
        // tokens differ from the site's (`include!`, a doctest's shifted lines, a body that rewrote a
        // nested call's tokens). A fallback is never an error.
        let sites: Option<std::sync::Arc<super::FileSites>> =
            file.and_then(|file: &std::path::Path| super::file_sites(file).ok());
        let found: Option<Site> =
            sites.as_ref().and_then(|sites: &std::sync::Arc<super::FileSites>| sites.locate(line, column).ok());
        match (sites, found) {
            (Some(sites), Some(site)) if site.written_as(tokens) => Naming::of(&sites, &site),
            _ => Naming::fallback(line, column),
        }
    }
}

/// Whether two places are built together wherever the one with fewer `cfg`s is: one's include the other's.
pub(super) fn built_together(a: &[String], b: &[String]) -> bool {
    a.iter().all(|cfg: &String| b.contains(cfg)) || b.iter().all(|cfg: &String| a.contains(cfg))
}

/// What takes a named site's name before it: an item the module declares, or an earlier named site of
/// the module built together with it; `sites` are the module's sub-graph sites, in order.
pub(super) fn taken(site: &Site, sites: &[Site], declared: &[&Declared]) -> Option<Rival> {
    let name: &String = site.named.as_ref()?;
    let item: Option<Rival> = declared
        .iter()
        .find(|item: &&&Declared| item.name == *name && built_together(&item.cfgs, &site.cfgs))
        .map(|item: &&Declared| Rival::Item(item.position));
    item.or_else(|| {
        sites
            .iter()
            .take_while(|other: &&Site| other.position < site.position)
            .find(|other: &&Site| other.named.as_ref() == Some(name) && built_together(&other.cfgs, &site.cfgs))
            .map(|other: &Site| Rival::Site(other.position))
    })
}

/// Each site of one module whose name an earlier site takes, or, for a named site, an item the module
/// declares; `sites` are the module's sub-graph sites, as only a sub-graph has a name.
pub(super) fn collisions(sites: &[Site], declared: &[&Declared]) -> Vec<Collision> {
    let names: Vec<String> = sites.iter().map(Site::name).collect();
    let mut collisions: Vec<Collision> = Vec::new();
    for (at, site) in sites.iter().enumerate() {
        let name: &String = &names[at];
        let earlier: Option<&Site> = sites[..at]
            .iter()
            .zip(&names)
            .find(|(other, other_name): &(&Site, &String)| {
                *other_name == name && built_together(&other.cfgs, &site.cfgs)
            })
            .map(|(other, _): (&Site, &String)| other);
        let rival: Option<Rival> = match earlier {
            Some(other) => Some(Rival::Site(other.position)),
            None if site.named.is_some() => declared
                .iter()
                .find(|item: &&&Declared| item.name == *name && built_together(&item.cfgs, &site.cfgs))
                .map(|item: &&Declared| Rival::Item(item.position)),
            None => None,
        };
        if let Some(rival) = rival {
            collisions.push(Collision { name: name.clone(), site: site.position, rival });
        }
    }
    collisions
}
