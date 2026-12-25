// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Why `types!()` cannot define a type: a name its items take twice, or one its site's items bring into scope
//! (spec §4.3, §4.6).

use syn::ext::IdentExt;
use syn::visit::{self, Visit};
use syn::{Ident, Visibility};

use lithia_ecosystem::ViewKind;
use lithia_parsing::diagnostics::{self, MessageSource};
use lithia_parsing::layout::{Layout, SubNodeSpec};
use lithia_parsing::names::{VIEWS, module_name, nested_name, trait_name, view_name};
use lithia_parsing::site::{
    CollidingSite, Collision, Declaration, FileSites, Local, LocalKind, NamedTypeInfo, Naming, Position, Site,
    built_together,
};

use super::Defined;
use super::define::{has_graphs, view_what};

/// Why `types!()` refuses a name or node path a named site of `owner`'s file takes that something took before it:
/// an earlier site, or an item or import of the module (spec §4.3, §4.6).
pub(super) fn collision_refusal(collision: &Collision, owner: &FileSites) -> String {
    let Collision { name, site, rival }: &Collision = collision;
    let at: String = owner.place(*site);
    let speaker: MessageSource<'_> = MessageSource::Types(&at);
    // What names the type at a site, `Pos` or the view or trait taken itself.
    let by = |position: Position| -> &str { owner.named_at(position).unwrap_or(name) };
    let alike = |position: Position| -> bool { owner.named_at(position) == Some(name.as_str()) };
    match rival {
        CollidingSite::Site(earlier) if alike(*earlier) && alike(*site) => {
            diagnostics::named_twice(speaker, name, &owner.place(*earlier))
        }
        CollidingSite::Site(earlier) => diagnostics::generated_twice(
            speaker,
            name,
            owner.namer_at(*site),
            by(*site),
            &owner.place(*earlier),
            owner.namer_at(*earlier),
            by(*earlier),
        ),
        CollidingSite::Item(item) | CollidingSite::Import(item) => {
            // The module's own alias or import of the site's name says what it is and how to mend it (spec §4.6).
            let named: Option<NamedTypeInfo> =
                owner.locate(site.line, site.column).ok().and_then(|found: Site| Naming::of(owner, &found).named);
            if let Some(message) =
                named.as_ref().and_then(|named: &NamedTypeInfo| diagnostics::declared_here(named, speaker))
            {
                return message;
            }
            let verb: &str = if matches!(rival, CollidingSite::Item(_)) { "declares" } else { "imports" };
            let declaration: Option<Declaration> = owner.declaration_at(*item);
            diagnostics::generated_beside(
                speaker,
                name,
                owner.namer_at(*site),
                by(*site),
                verb,
                declaration.as_ref(),
                &owner.place(*item),
            )
        }
        CollidingSite::Path(earlier) => diagnostics::path_twice(speaker, name, &owner.place(*earlier)),
    }
}

/// Each of `names`, which one site defines, that coincides with another of them or one `defined` before.
pub(super) fn coinciding(names: &[Defined], defined: &[Defined]) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    for (at, new) in names.iter().enumerate() {
        let earlier: Option<&Defined> = defined
            .iter()
            .chain(&names[..at])
            .find(|old: &&Defined| old.name == new.name && built_together(&old.cfgs, &new.cfgs));
        if let Some(old) = earlier {
            refusals.push(format!(
                "`{}` is defined twice in this module: as {} and as {}; name one apart",
                new.name, old.what, new.what
            ));
        }
    }
    refusals
}

/// The names in the types a site spells, `mentions`, that its enclosing items bring into scope, which its
/// type, defined at module level, cannot name.
pub(super) fn unnameable(site: &Site, mentions: &Mentions, name: &str, place: &str) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for Local { name: local, kind, owner } in &site.locals {
        if seen.contains(&local.as_str()) || !mentions.0.contains(local) {
            continue;
        }
        seen.push(local);
        let what: &str = match kind {
            LocalKind::Parameter => "a parameter of",
            LocalKind::SelfType => "the self type of",
            LocalKind::Item => "declared inside",
            LocalKind::Import => "imported inside",
        };
        refusals.push(format!(
            "`{local}` is {what} `{owner}`, which `{name}` at {place} cannot name: lithia::types!() defines it \
             among its module's items"
        ));
    }
    refusals
}

/// The first identifier of each path and each lifetime in the types visited, as a type's scope resolves them.
pub(super) struct Mentions(pub(super) Vec<String>);

impl Mentions {
    /// Visits the types a layout spells, its nested sub-graphs' included.
    pub(super) fn layout(&mut self, layout: &Layout) {
        self.visit_type(&layout.host_ty);
        for sub in &layout.subs {
            if let Some(ty) = &sub.ty {
                self.visit_type(ty);
            }
            if let Some(inner) = &sub.nested {
                self.layout(inner);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Mentions {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        if path.leading_colon.is_none()
            && let Some(first) = path.segments.first()
        {
            self.0.push(first.ident.unraw().to_string());
        }
        visit::visit_path(self, path);
    }

    fn visit_lifetime(&mut self, lifetime: &'ast syn::Lifetime) {
        self.0.push(format!("'{}", lifetime.ident));
    }
}

/// Why the types nested in `layout`, the named type `path` of the site named `name`, cannot be defined:
/// a field with no name in PascalCase, or two names alike in one module, its views' and trait's included.
pub(super) fn nested_refusals(layout: &Layout, path: &str, name: &str, place: &str) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    let module: String = module_name(path.rsplit("::").next().unwrap_or(path)).unraw().to_string();
    let prefix: String = match path.rsplit_once("::") {
        Some((outer, _)) => format!("{outer}::{module}"),
        None => module.clone(),
    };
    // Each name the module takes, what takes it, and the type it is of a view or the trait of, if it is.
    let mut names: Vec<(String, String, Option<String>)> = Vec::new();
    for sub in &layout.subs {
        let Some(inner) = &sub.nested else { continue };
        let field: Ident = sub.name.unraw();
        let nested: Ident = match nested_name(&sub.name) {
            Ok(nested) => nested,
            Err(why) => {
                refusals.push(format!(
                    "the sub-graph `{field}` of `{name}` at {place} has no type of its own: {why}; name the field apart"
                ));
                continue;
            }
        };
        let of: Option<String> = Some(nested.to_string());
        for view in VIEWS {
            let what: String = format!("{} the sub-graph `{field}`", view_what(view));
            let of: Option<String> = of.clone().filter(|_: &String| view != ViewKind::Own);
            names.push((view_name(&nested.to_string(), view), what, of));
        }
        names.push((trait_name(&nested.to_string()), format!("the trait of the sub-graph `{field}`"), of));
        if has_graphs(inner) {
            let nested_module: String = module_name(&nested.to_string()).unraw().to_string();
            names.push((nested_module, format!("the module of the types nested in the sub-graph `{field}`"), None));
        }
        refusals.extend(nested_refusals(inner, &format!("{prefix}::{nested}"), name, place));
    }
    for (at, (nested, what, of)) in names.iter().enumerate() {
        // Two fields whose types coincide have views and traits that do too, which go without saying.
        let earlier = |(earlier, _, other): &&(String, String, Option<String>)| -> bool {
            earlier == nested && !(of.is_some() && of == other)
        };
        if let Some((_, first, _)) = names[..at].iter().find(earlier) {
            refusals.push(format!(
                "`{prefix}::{nested}` is defined twice in `{name}` at {place}: as {first} and as {what}; name one of \
                 the fields apart"
            ));
        }
    }
    refusals
}

/// Why the traits of `layout`, the type `path` of the site `name`, and of its nested types cannot name their `pub`
/// sub-nodes: one empty or `Self` in PascalCase, or two alike, but those `nested_refusals` reports (spec §4.3).
pub(super) fn view_refusals(layout: &Layout, path: &str, name: &str, place: &str) -> Vec<String> {
    let mut refusals: Vec<String> = Vec::new();
    let shown: String = trait_name(path);
    // Each `pub` sub-node's associated type, and whether it is a nested sub-graph's, whose type is that name too.
    let mut taken: Vec<(String, Ident, bool)> = Vec::new();
    for sub in layout.subs.iter().filter(|sub: &&SubNodeSpec| matches!(sub.vis, Visibility::Public(_))) {
        let field: Ident = sub.name.unraw();
        match nested_name(&sub.name) {
            Ok(assoc) => taken.push((assoc.to_string(), field, sub.nested.is_some())),
            Err(_) if sub.nested.is_some() => {}
            Err(why) => refusals.push(format!(
                "the `pub` sub-node `{field}` of `{name}` at {place} has no associated type in `{shown}`: {why}; name \
                 the field apart"
            )),
        }
    }
    for (at, (assoc, field, nested)) in taken.iter().enumerate() {
        let earlier = |(other, _, other_nested): &&(String, Ident, bool)| -> bool {
            other == assoc && !(*nested && *other_nested)
        };
        if let Some((_, first, _)) = taken[..at].iter().find(earlier) {
            refusals.push(format!(
                "`{shown}` takes the associated type `{assoc}` twice in `{name}` at {place}: for the `pub` sub-nodes \
                 `{first}` and `{field}`; name one of the fields apart"
            ));
        }
    }
    let module: String = module_name(path.rsplit("::").next().unwrap_or(path)).unraw().to_string();
    let prefix: String = match path.rsplit_once("::") {
        Some((outer, _)) => format!("{outer}::{module}"),
        None => module,
    };
    for sub in &layout.subs {
        if let (Some(inner), Ok(nested)) = (&sub.nested, nested_name(&sub.name)) {
            refusals.extend(view_refusals(inner, &format!("{prefix}::{nested}"), name, place));
        }
    }
    refusals
}
