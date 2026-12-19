// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The naming rule: which item and binding name a site, the name they give, and which names collide.

use std::collections::HashMap;

use syn::ext::IdentExt;
use syn::{
    Expr, GenericArgument, ItemImpl, Lit, Pat, PatIdent, PatType, Path, PathArguments, Stmt, Type, TypeParamBound,
};

use super::{Binding, Collision, Declared, Local, Position, Rival, Site};
use crate::NodeInput;

/// A site as the walk finds it, before its ordinal is counted.
pub(super) struct Found {
    pub(super) position: Position,
    pub(super) module: Vec<String>,
    pub(super) item: Vec<String>,
    /// The items it stands in as a node path writes them, `Shop`, `cart`.
    pub(super) item_path: Vec<String>,
    /// The item it stands in, one number for each item the walk enters.
    pub(super) scope: usize,
    /// The name its `let` binds, if the `let`'s value is the call itself or ends with it.
    pub(super) bound: Option<String>,
    /// The type its `let` names, or with no `let`, its function's return type, where the call is the function's value.
    pub(super) named: Option<String>,
    /// The earlier site whose `let` this one's is, or whose function's value it is too.
    pub(super) shared: Option<Position>,
    /// The outer `node!` of fields whose field's whole form the call is, and the field's name without `r#`.
    pub(super) field: Option<(Position, String)>,
    pub(super) cfgs: Vec<String>,
    pub(super) tokens: String,
    pub(super) locals: Vec<Local>,
}

/// Which of lithia's macros a path of `segments` calls, `::` before them if `leading`: `node` or `types`,
/// written bare, as `lithia::node` or as `::lithia::node`; any other path calls neither.
pub(super) fn lithia_macro(leading: bool, segments: &[String]) -> Option<&'static str> {
    let name: &str = match segments {
        [name] if !leading => name,
        [krate, name] if krate == "lithia" => name,
        _ => return None,
    };
    ["node", "types"].into_iter().find(|known: &&str| *known == name)
}

/// Which of lithia's macros a macro path calls, as `lithia_macro` reads it.
pub(super) fn macro_of(path: &Path) -> Option<&'static str> {
    let segments: Vec<String> =
        path.segments.iter().map(|segment: &syn::PathSegment| segment.ident.to_string()).collect();
    lithia_macro(path.leading_colon.is_some(), &segments)
}

/// The `node!` call a field's form is, whole, as in `x: node!(5u32)`: lithia's, by its path (spec §4.3).
/// `field_call(&quote!(node!(5u32)))` is that call, and `field_call(&quote!(node!(5u32) + 1))` is `None`.
pub fn field_call(form: &proc_macro2::TokenStream) -> Option<syn::Macro> {
    match syn::parse2::<Expr>(form.clone()).ok()? {
        Expr::Macro(call) if macro_of(&call.mac.path) == Some("node") && call.attrs.is_empty() => Some(call.mac),
        _ => None,
    }
}

/// How a message names what names a `let`'s site's type, after "whose".
pub(super) const LET: &str = "`let`";

/// How a message names what names the type of a site its function returns, after "whose".
const RETURN: &str = "function's return type";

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

/// What `spell` writes, made a fixed point of `pascal` so names show it alike; `None` if empty.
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

/// A site counted already: its `cfg`s and its ordinal.
type Numbered = (Vec<String>, usize);

/// Counts each item's repeated bindings and unbound sites: one more than the greatest earlier ordinal built
/// together, so alternatives under `#[cfg(p)]` and `#[cfg(not(p))]` take one ordinal on every platform.
pub(super) fn number(mut found: Vec<Found>) -> Vec<Site> {
    found.sort_by_key(|found: &Found| found.position);
    let mut earlier: HashMap<(usize, Option<String>), Vec<Numbered>> = HashMap::new();
    // A site that shares its `let` with an earlier one takes that one's ordinal (spec §4.3).
    let mut ordinals: HashMap<Position, usize> = HashMap::new();
    // Each site's name and node path, and whether it is a type of a named site, which a field's `node!` takes from.
    let mut outers: HashMap<Position, (String, String, bool)> = HashMap::new();
    let mut sites: Vec<Site> = Vec::with_capacity(found.len());
    for Found { position, module, item, item_path, scope, bound: name, named, shared, field, cfgs, tokens, locals } in
        found
    {
        let sub_graph: bool = syn::parse_str::<NodeInput>(&tokens).is_ok_and(|input: NodeInput| input.hosted.is_some());
        // A field's `node!` is its outer's, which stands before it, and takes no ordinal of its item (spec §4.3).
        let outer: Option<(&(String, String, bool), String)> = field.and_then(|(outer, field): (Position, String)| {
            outers.get(&outer).map(|named: &(String, String, bool)| (named, field))
        });
        // Whether the site is a named sub-graph's type, or a type nested in one, which names its fields' nested types.
        let mut typed: bool = sub_graph && named.is_some();
        let binding: Binding = match (outer, name) {
            (Some(((outer, path, outer_typed), field)), _) => {
                // A sub-graph in a named one is a type nested in it, `pos::Size`; any other is named as its node.
                let nested: Option<String> =
                    if *outer_typed && sub_graph { crate::nested_shown(outer, &field).ok() } else { None };
                typed = nested.is_some();
                let name: String = nested.unwrap_or_else(|| format!("{outer}{}", pascal(&field)));
                Binding::Field { name, path: format!("{path}.{field}") }
            }
            // A call no `let` binds whose type is named is its function's value, which takes no ordinal.
            (None, None) if named.is_some() => Binding::Returned,
            (None, name) => {
                let before: &mut Vec<Numbered> = earlier.entry((scope, name.clone())).or_default();
                let ordinal: usize = match shared.and_then(|head: Position| ordinals.get(&head)) {
                    Some(head) => *head,
                    None => {
                        let ordinal: usize = 1 + before
                            .iter()
                            .filter(|(other, _): &&Numbered| built_together(other, &cfgs))
                            .map(|(_, ordinal): &Numbered| *ordinal)
                            .max()
                            .unwrap_or(0);
                        before.push((cfgs.clone(), ordinal));
                        ordinal
                    }
                };
                ordinals.insert(position, ordinal);
                match name {
                    Some(name) => Binding::Let { name, ordinal },
                    None => Binding::Unbound(ordinal),
                }
            }
        };
        let inferred: Vec<super::Inferred> = Vec::new();
        let site: Site = Site {
            position,
            module,
            item,
            item_path,
            binding,
            named,
            cfgs,
            tokens,
            sub_graph,
            locals,
            inferred,
            shared,
        };
        outers.insert(position, (site.name(), site.path(), typed));
        sites.push(site);
    }
    sites
}

/// A snake_case, SCREAMING_CASE or PascalCase identifier in PascalCase: `make_store` is `MakeStore`.
pub fn pascal(word: &str) -> String {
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
            Binding::Field { name, .. } => return name.clone(),
            Binding::Returned => name.push_str("Return"),
            Binding::Unbound(ordinal) => name.push_str(&format!("Node{ordinal}")),
        }
        name
    }

    /// A leaf's handle's type as its file says it, `DerivedNode<u64>`, else `SourceNode<T>` (spec §4.3).
    pub fn handle(&self) -> String {
        let leaf: Option<&super::Inferred> = self.inferred.iter().find(|leaf: &&super::Inferred| leaf.path.is_empty());
        match leaf {
            Some(super::Inferred { handle: super::Handle::Named(name), .. }) => name.clone(),
            Some(leaf) => {
                format!("{}<{}>", super::infer::spelled_handle(&leaf.handle), leaf.ty.as_deref().unwrap_or("T"))
            }
            None => "SourceNode<T>".to_owned(),
        }
    }

    /// What names the site's type, as a message says it after "whose": "`let`", or "function's return type" for
    /// the value its function returns (spec §4.3).
    pub fn namer(&self) -> &'static str {
        if matches!(self.binding, Binding::Returned) { RETURN } else { LET }
    }

    /// The names a named site's types take in its module: its type's, `Pos`, its views', `PosAccessor`, `PosSetter`
    /// and `PosDto`, and a sub-graph's trait's, `PosView`; none for an unnamed site (spec §4.3).
    pub fn type_names(&self) -> Vec<String> {
        let Some(name) = &self.named else { return Vec::new() };
        let mut names: Vec<String> = vec![name.clone()];
        names.extend(VIEW_SUFFIXES.iter().map(|suffix: &&str| format!("{name}{suffix}")));
        if self.sub_graph {
            names.push(format!("{name}{TRAIT_SUFFIX}"));
        }
        names
    }

    /// The site's node path below its module: its item path in Rust's syntax, then `@` and its binding.
    /// `let todos = node!(…)` in `fn make_store` is `make_store@todos`, whatever module it is in (spec §4.3).
    pub fn path(&self) -> String {
        let binding: String = match &self.binding {
            Binding::Let { name, ordinal: 1 } => name.clone(),
            Binding::Let { name, ordinal } => format!("{name}-{ordinal}"),
            Binding::Field { path, .. } => return path.clone(),
            Binding::Returned => "return".to_owned(),
            Binding::Unbound(ordinal) => ordinal.to_string(),
        };
        format!("{}@{binding}", self.item_path.join("::"))
    }

    /// Whether the site's tokens are `tokens`, a macro's input as rustc prints it, whitespace aside; a doc
    /// comment however printed and `self` renamed `__self` by a body around the call change nothing.
    pub fn written_as(&self, tokens: &str) -> bool {
        let relexed: String = super::walk::relexed(tokens).unwrap_or_else(|| tokens.to_owned());
        comparable(&self.tokens) == comparable(&relexed)
    }

    /// The call's input, parsed; `None` if it does not parse, which its `node!` reports.
    pub fn input(&self) -> Option<NodeInput> {
        syn::parse_str(&self.tokens).ok()
    }
}

/// `tokens`, as proc-macro2's fallback prints them, without whitespace, `\'` as `'`, which a doc attribute
/// may escape, and `__self` as `self`, which a `node!` body renames in the calls nested in it.
fn comparable(tokens: &str) -> String {
    let mut out: String = String::with_capacity(tokens.len());
    let chars: Vec<char> = tokens.chars().collect();
    let ident = |c: char| -> bool { c == '_' || c.is_alphanumeric() };
    let mut at: usize = 0;
    while at < chars.len() {
        let c: char = chars[at];
        if c.is_whitespace() {
            at += 1;
        } else if c == '\\' && chars.get(at + 1) == Some(&'\'') {
            out.push('\'');
            at += 2;
        } else if c == '\\' {
            // An escape's second character is never the start of one.
            out.push(c);
            out.extend(chars.get(at + 1));
            at += 2;
        } else if chars[at..].starts_with(&['_', '_', 's', 'e', 'l', 'f'])
            && (at == 0 || !ident(chars[at - 1]))
            && chars.get(at + 6).is_none_or(|next: &char| !ident(*next))
        {
            out.push_str("self");
            at += 6;
        } else {
            out.push(c);
            at += 1;
        }
    }
    out
}

/// A named site whose call's tokens are not the file's at its position, which `node!` reports rather
/// than build the sub-graph unnamed (spec §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    /// The type the site's `let` names.
    pub name: String,
    /// The `macro_rules!` whose body writes the call, where one does: its expansion is no site of the file.
    pub in_macro: Option<String>,
    /// Whether the type is named by its function's return type, where no unannotated `let` can leave it unnamed.
    pub returned: bool,
}

/// What a `node!` call and its sub-graph's type are known by: its name, and its node path below its module (spec §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Naming {
    /// The type's name: `Site::name()`, or the fallback's.
    pub name: String,
    /// Its node path after `module_path!()`: `make@pos`, after `::`, or `@L12C5` for the fallback, which has no item.
    pub path: String,
    /// The type the site's `let` names, which its module's `types!()` defines; `None` for an unnamed site.
    pub named: Option<Named>,
}

/// A site named by its `let`, `let pos: Pos = node!(…)`, or its function's return type, and whether its module's
/// `types!()` defines `Pos` (spec §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// The type's name, `Pos`.
    pub name: String,
    /// Whether a `types!()` defines the type: its module's, or that of the module that `include!`s its file.
    pub declared: bool,
    /// Where `types!()` is missing, where it is.
    pub missing: Missing,
    /// What takes one of its types before the site: an item the module declares, or an earlier named site.
    pub taken: Option<Taken>,
    /// What each of its fields holds, as its file says (spec §4.3).
    pub fields: Vec<super::Inferred>,
    /// Where the site shares its `let` with an earlier one whose type differs: the first difference.
    pub differs: Option<String>,
    /// What names the type, as a message says it after "whose": "`let`" or "function's return type".
    pub namer: &'static str,
    /// The name its `let` binds; `None` for a function's value.
    pub bound: Option<String>,
    /// A leaf's handle's type as its file says it, `SourceNode<u32>`, or `SourceNode<T>` where it says no value's
    /// type; `None` for a sub-graph, whose type no handle spells.
    pub handle: Option<String>,
}

/// One of a named site's types, which something takes before it (spec §4.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    /// The type taken: the site's own, `Pos`, or one of its views' or its trait's, `PosDto`.
    pub name: String,
    /// What takes it.
    pub rival: Rival,
    /// The type a rival site's `let` names, which takes it among its own.
    pub by: Option<String>,
    /// What names a rival site's type, as a message says it after "whose": "`let`" or "function's return type".
    pub namer: &'static str,
    /// What the module's item or import that takes it is, for a rival of either.
    pub declaration: Option<Declaration>,
}

/// What declares a name in a module's type namespace, as a message tells it (spec §4.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Declaration {
    /// A type alias, `type Count = SourceNode<u32>;`, and the type it names as written.
    Alias(String),
    /// Another item, by what it is: "struct", "enum", "union", "trait", "trait alias", "module" or "crate".
    Item(&'static str),
    /// A `use` that brings it in by name, and what it imports as written, `other::Point as Spot`.
    Import(String),
}

impl Declaration {
    /// What it declares, as a message says it before the name: "the struct", "the type alias", "the import".
    pub fn what(&self) -> String {
        match self {
            Declaration::Alias(_) => "the type alias".to_owned(),
            Declaration::Item(kind) => format!("the {kind}"),
            Declaration::Import(_) => "the import".to_owned(),
        }
    }
}

/// The names of a named type's views after its own, `Pos`: `PosAccessor`, `PosSetter` and `PosDto` (spec §4.3).
pub const VIEW_SUFFIXES: [&str; 3] = ["Accessor", "Setter", "Dto"];

/// The name of a named sub-graph's trait after its type's, `PosView` (spec §4.3).
pub const TRAIT_SUFFIX: &str = "View";

/// Where the `types!()` that would define a named site's type goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Among the items of the site's module.
    Module,
    /// In the module whose `include!` of the site's file stands at this place, `file:line:column`.
    Includer(String),
    /// In the module that includes the site's file, which a build script wrote and no file of the package names.
    Generated,
}

impl Named {
    /// `ty` written where the type's name stands, as its `let` or its function writes it: `let count: ty = …` or
    /// `-> ty`.
    pub fn in_place(&self, ty: &str) -> String {
        match &self.bound {
            Some(bound) => format!("`let {bound}: {ty} = …`"),
            None => format!("`-> {ty}`"),
        }
    }

    /// What names the type, as a message says it with `subject`, "this `node!`": "the `let` of this `node!`", or
    /// "the return type of the function whose value is this `node!`".
    pub fn naming(&self, subject: &str) -> String {
        match self.bound {
            Some(_) => format!("the `let` of {subject}"),
            None => format!("the return type of the function whose value is {subject}"),
        }
    }

    /// Why the module's own alias or import of the type's name takes it, where one does: what it is, at the place
    /// `at` gives, what names it for `subject`, "this `node!`", and the fix (spec §4.3, §4.6).
    pub fn declared_here(&self, subject: &str, at: &dyn Fn(Position) -> String) -> Option<String> {
        let taken: &Taken = self.taken.as_ref().filter(|taken: &&Taken| taken.name == self.name)?;
        let name: &str = &self.name;
        let naming: String = self.naming(subject);
        // Without `types!()` in the module, the fix adds it too.
        let defines = |what: &str| -> String {
            match self.declared {
                true => format!(", and `lithia::types!()` defines {what}"),
                false => format!(" and add `lithia::types!();` among this module's items, which defines {what}"),
            }
        };
        match (&taken.declaration, taken.rival) {
            (Some(Declaration::Alias(target)), Rival::Item(place)) => Some(format!(
                "`{name}` is this module's own type alias of `{target}`, at {}, and {naming} names it: lithia defines \
                 the types of nodes itself, so write the handle in place of `{name}`, as {}, or remove the alias{}",
                at(place),
                self.in_place(target),
                defines(&format!("`{name}`"))
            )),
            (Some(Declaration::Import(path)), Rival::Import(place)) => {
                // A leaf's handle can stand in its place; a sub-graph's type is built only where its `node!` names it.
                let (why, fix): (&str, String) = match &self.handle {
                    Some(handle) => (
                        "lithia defines the types of nodes itself",
                        format!("write the handle in place of `{name}`, as {}", self.in_place(handle)),
                    ),
                    None => (
                        "lithia defines a sub-graph's type only where its `node!` names it",
                        format!("make `{name}` by the `node!` that names it and call that"),
                    ),
                };
                Some(format!(
                    "`{name}` is a name this module imports, `{path}`, at {}, and {naming} names it: {why}, so {fix}, \
                     or give the `node!` a name of its own{}",
                    at(place),
                    defines("its type")
                ))
            }
            _ => None,
        }
    }
}

impl Naming {
    /// The naming of a site found in `sites`, the sites of its file.
    pub fn of(sites: &super::FileSites, site: &Site) -> Naming {
        Naming::of_in(None, sites, site)
    }

    /// The naming of a site found in `sites`, the sites of `file`: a site of the file's root that calls no
    /// `types!()` takes its types from the module that `include!`s the file, where one does (spec §4.3).
    pub fn of_in(file: Option<&std::path::Path>, sites: &super::FileSites, site: &Site) -> Naming {
        let named: Option<Named> = site.named.as_ref().map(|name: &String| {
            let mut declared: bool = sites.declares_types(&site.module);
            let mut missing: Missing = Missing::Module;
            if !declared
                && site.module.is_empty()
                && let Some(file) = file
            {
                match super::includer(file) {
                    Some(includer) if includer.types => declared = true,
                    Some(includer) => {
                        let at: super::Position = includer.position;
                        missing = Missing::Includer(format!("{}:{}:{}", includer.file.display(), at.line, at.column));
                    }
                    None if super::generated(file) => missing = Missing::Generated,
                    None => {}
                }
            }
            Named {
                name: name.clone(),
                declared,
                missing,
                taken: sites.taken(site),
                fields: site.inferred.clone(),
                differs: sites.differs(site),
                namer: site.namer(),
                bound: match &site.binding {
                    Binding::Let { name, .. } => Some(name.clone()),
                    _ => None,
                },
                handle: (!site.sub_graph).then(|| site.handle()),
            }
        });
        Naming { name: site.name(), path: site.path(), named }
    }

    /// The naming of a call whose site is not found: `Node` and its position, `NodeL12C5`, node path `@L12C5`, with no
    /// item. It is stable only while nothing above the call moves; see `Naming::of_call` for when it applies.
    pub fn fallback(line: usize, column: usize) -> Naming {
        Naming { name: format!("NodeL{line}C{column}"), path: format!("@L{line}C{column}"), named: None }
    }

    /// Names the call at `line` and `column` of `file`, whose input prints as `tokens`; falls back, except
    /// for a named site whose tokens differ. `Naming::of_call(None, 3, 9, "5")` is `Ok(Naming::fallback(3, 9))`.
    pub fn of_call(
        file: Option<&std::path::Path>,
        line: usize,
        column: usize,
        tokens: &str,
    ) -> Result<Naming, Mismatch> {
        // The fallback, in one place. The call's site is read from its file, by the position its span
        // gives, and taken only if its tokens are the macro's own input. Anything else falls back:
        // a file the compiler names but cannot be read (rust-analyzer, a remapped path), a file that
        // does not parse, a position no call of the file starts at (a call `macro_rules!` or another
        // macro writes), and a call whose tokens differ from the site's (`include!`, a doctest's
        // shifted lines, a macro around the call that rewrote its tokens). Only the last is an error,
        // and only at a named site, whose type would otherwise go unbuilt while its `let` names it.
        let looked: Option<(std::sync::Arc<super::FileSites>, super::Position)> = file
            .and_then(|file: &std::path::Path| super::sites_of(file, line, column, super::Looked::Node(tokens)).ok());
        let found: Option<Site> =
            looked.as_ref().and_then(|(sites, at): &(std::sync::Arc<super::FileSites>, super::Position)| {
                sites.locate(at.line, at.column).ok()
            });
        if let (Some((sites, _)), None) = (&looked, &found)
            && let Some((name, in_macro)) = sites.in_macro(line, column)
        {
            return Err(Mismatch { name, in_macro: Some(in_macro), returned: false });
        }
        match (looked, found) {
            (Some((sites, _)), Some(site)) if site.written_as(tokens) => Ok(Naming::of_in(file, &sites, &site)),
            (Some(_), Some(Site { named: Some(name), sub_graph: true, binding, .. })) => {
                Err(Mismatch { name, in_macro: None, returned: matches!(binding, Binding::Returned) })
            }
            _ => Ok(Naming::fallback(line, column)),
        }
    }

    /// Names the leaf at `line` and `column` of `file`, whose input prints as `tokens`, as `of_call` does a
    /// sub-graph, with the type its `let` names (spec §4.3); it falls back where the tokens differ, and is
    /// `Mismatch` where a `macro_rules!` body names it.
    pub fn of_leaf(
        file: Option<&std::path::Path>,
        line: usize,
        column: usize,
        tokens: &str,
    ) -> Result<Naming, Mismatch> {
        let looked: Option<(std::sync::Arc<super::FileSites>, super::Position)> = file
            .and_then(|file: &std::path::Path| super::sites_of(file, line, column, super::Looked::Node(tokens)).ok());
        let Some((sites, at)) = looked else { return Ok(Naming::fallback(line, column)) };
        let Ok(site) = sites.locate(at.line, at.column) else {
            return match sites.in_macro(line, column) {
                Some((name, in_macro)) => Err(Mismatch { name, in_macro: Some(in_macro), returned: false }),
                None => Ok(Naming::fallback(line, column)),
            };
        };
        if site.sub_graph || !site.written_as(tokens) {
            return Ok(Naming::fallback(line, column));
        }
        Ok(Naming::of_in(file, &sites, &site))
    }
}

/// Whether two places of `cfgs` as `Site::cfgs` holds them are built together: they are, unless one
/// carries `#[cfg(p)]` and the other `#[cfg(not(p))]`, `p` written alike; `cfg(unix)` and `cfg(test)` are.
pub fn built_together(a: &[String], b: &[String]) -> bool {
    !a.iter().any(|x: &String| b.iter().any(|y: &String| negates(x, y) || negates(y, x)))
}

/// Whether the `cfg` attribute `other` is `#[cfg(not(p))]` for `cfg`'s `#[cfg(p)]`, as the walk prints them.
fn negates(cfg: &str, other: &str) -> bool {
    let predicate = |cfg: &'_ str| -> Option<String> {
        cfg.strip_prefix("#[cfg(")?.strip_suffix(")]").map(|text: &str| text.trim().to_owned())
    };
    let (Some(p), Some(q)) = (predicate(cfg), predicate(other)) else { return false };
    let inner: Option<&str> = q
        .strip_prefix("not")
        .map(str::trim_start)
        .and_then(|rest: &str| rest.strip_prefix('(').and_then(|rest: &str| rest.strip_suffix(')')).map(str::trim));
    inner == Some(p.as_str())
}

/// Each site of one module that collides with an earlier one built together with it: a sub-graph by node path, a named
/// one by one of its types' names or with an item or import of it; an unnamed site's name is only its `NAME`.
pub(super) fn collisions(sites: &[&Site], declared: &[&Declared]) -> Vec<Collision> {
    let paths: Vec<String> = sites.iter().map(|site: &&Site| site.path()).collect();
    let names: Vec<Vec<String>> = sites.iter().map(|site: &&Site| site.type_names()).collect();
    // The earlier sites of each node path and each name, so a site is compared only with those that may collide.
    let mut by_path: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut items: HashMap<&str, Vec<&Declared>> = HashMap::new();
    for item in declared {
        items.entry(item.name.as_str()).or_default().push(item);
    }
    let mut collisions: Vec<Collision> = Vec::new();
    for (at, site) in sites.iter().enumerate() {
        let together = |other: usize| -> bool { built_together(&sites[other].cfgs, &site.cfgs) };
        // Only a sub-graph's node path is compared; a leaf's `let` names its type, and nothing else names it.
        let path: Option<Rival> = match site.sub_graph {
            true => by_path
                .get(paths[at].as_str())
                .and_then(|earlier: &Vec<usize>| earlier.iter().find(|other: &&usize| together(**other)))
                .map(|other: &usize| Rival::Path(sites[*other].position)),
            false => None,
        };
        if site.sub_graph {
            by_path.entry(paths[at].as_str()).or_default().push(at);
        }
        if site.named.is_none() {
            collisions.extend(path.map(|rival: Rival| Collision {
                name: paths[at].clone(),
                site: site.position,
                rival,
            }));
            continue;
        }
        // The first of its names an item or an import takes, else an earlier site.
        let taken: Option<(&String, Rival)> = names[at].iter().find_map(|name: &String| {
            let earlier: Option<Rival> = by_name
                .get(name.as_str())
                .and_then(|earlier: &Vec<usize>| earlier.iter().find(|other: &&usize| together(**other)))
                .map(|other: &usize| Rival::Site(sites[*other].position));
            let item: Option<Rival> = items
                .get(name.as_str())
                .and_then(|found: &Vec<&Declared>| {
                    found.iter().find(|item: &&&Declared| built_together(&item.cfgs, &site.cfgs))
                })
                .map(|item: &&Declared| match item.declaration {
                    Declaration::Import(_) => Rival::Import(item.position),
                    _ => Rival::Item(item.position),
                });
            item.or(earlier).map(|rival: Rival| (name, rival))
        });
        for name in &names[at] {
            by_name.entry(name.as_str()).or_default().push(at);
        }
        if let Some(rival) = path {
            collisions.push(Collision { name: paths[at].clone(), site: site.position, rival });
            continue;
        }
        if let Some((name, rival)) = taken {
            collisions.push(Collision { name: name.clone(), site: site.position, rival });
        }
    }
    collisions
}
