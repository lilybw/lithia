// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The naming rule: which item and binding name a site, the name they give, and which names collide.

use std::collections::HashMap;

use syn::ext::IdentExt;
use syn::{ItemImpl, Pat, PatIdent, PatType, Path, PathArguments, Type, TypeParamBound};

use super::{Binding, Collision, Declared, Position, Rival, Site};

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

/// An `impl`'s part of an item path: its self type, then its trait, each by its last identifier.
pub(super) fn impl_path(item: &ItemImpl) -> Vec<String> {
    let mut path: Vec<String> = type_name(&item.self_ty).into_iter().collect();
    path.extend(item.trait_.as_ref().and_then(|(name, _): &(Path, _)| last_ident(name)));
    path
}

/// The last identifier of a path, without `r#`.
fn last_ident(path: &Path) -> Option<String> {
    path.segments.last().map(|segment: &syn::PathSegment| segment.ident.unraw().to_string())
}

/// The identifier a type is known by: its path's last, through references, pointers and slices.
fn type_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(path) => last_ident(&path.path),
        Type::Reference(reference) => type_name(&reference.elem),
        Type::Ptr(pointer) => type_name(&pointer.elem),
        Type::Paren(paren) => type_name(&paren.elem),
        Type::Group(group) => type_name(&group.elem),
        Type::Slice(slice) => type_name(&slice.elem),
        Type::Array(array) => type_name(&array.elem),
        Type::TraitObject(object) => object.bounds.iter().find_map(|bound: &TypeParamBound| match bound {
            TypeParamBound::Trait(bound) => last_ident(&bound.path),
            _ => None,
        }),
        _ => None,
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
pub(super) fn pascal(word: &str) -> String {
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

    /// The site's path inside its file: its modules, its item and its binding, joined with `/`.
    /// `let todos = node!(…)` in `fn make_store` of `mod store` is `store/make_store/todos`.
    pub fn url(&self) -> String {
        let binding: String = match &self.binding {
            Binding::Let { name, ordinal: 1 } => name.clone(),
            Binding::Let { name, ordinal } => format!("{name}-{ordinal}"),
            Binding::Unbound(ordinal) => format!("node-{ordinal}"),
        };
        let parts: Vec<&str> =
            self.module.iter().chain(&self.item).map(String::as_str).chain([binding.as_str()]).collect();
        parts.join("/")
    }
}

/// Whether two places are built together wherever the one with fewer `cfg`s is: one's include the other's.
fn built_together(a: &[String], b: &[String]) -> bool {
    a.iter().all(|cfg: &String| b.contains(cfg)) || b.iter().all(|cfg: &String| a.contains(cfg))
}

/// Each site of one module whose name an earlier site takes, or, for a named site, an item the module declares.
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
