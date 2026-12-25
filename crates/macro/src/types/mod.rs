// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::types!()`: the types of a module's named sub-graphs and leaves, read from its file (spec §3.7, §4.3).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::Ident;
use syn::ext::IdentExt;

use lithia_ecosystem::ViewKind;
use lithia_parsing::diagnostics;
use lithia_parsing::input::NodeInput;
use lithia_parsing::layout::Layout;
use lithia_parsing::names::{TYPES_MODULE, VIEWS, module_name, trait_name, type_ident, view_name};
use lithia_parsing::site::{Collision, FileSites, NotFound, Placement, Position, Site, SoughtCall, included, sites_of};

use crate::carried::{self, CarriedAttributes};

mod define;
mod impls;
mod refusals;
#[cfg(test)]
mod tests;

use define::{NamedTypePosition, define, has_graphs, leaf, view_what};
use refusals::{Mentions, coinciding, collision_refusal, nested_refusals, unnameable, view_refusals};

/// Expands `types!(…)` at `line` and `column` of `file`: its input is the attributes for the views they name, put
/// before `ecosystem`'s, which the crate's dependencies ask for (spec §4.3).
pub(crate) fn expand(
    input: TokenStream,
    file: Option<&Path>,
    line: usize,
    column: usize,
    ecosystem: &CarriedAttributes,
) -> TokenStream {
    let (mut attributes, mut out): (CarriedAttributes, TokenStream) = carried::given(input);
    attributes.extend(ecosystem);
    let Some(file): Option<&Path> = file else {
        out.extend(error(Span::call_site(), diagnostics::NO_FILE));
        return out;
    };
    // A standalone doctest's call is found in the doc comment its code comes from (spec §4.3).
    let (sites, at): (Arc<FileSites>, Position) = match sites_of(file, line, column, SoughtCall::Types) {
        Ok(found) => found,
        Err(why) => {
            out.extend(not_found(why, &diagnostics::shown_file(file)));
            return out;
        }
    };
    // The files the module `include!`s are among its items, and so are their named sites (spec §4.3).
    let inner: Vec<Arc<FileSites>> = match sites.call_module(at.line, at.column) {
        Ok(module) => {
            included(file, &sites, &module).into_iter().map(|(_, sites): (PathBuf, Arc<FileSites>)| sites).collect()
        }
        Err(_) => Vec::new(),
    };
    out.extend(of_sites(&sites, &inner, at.line, at.column, &attributes));
    out
}

/// A name `types!()` defines among its module's items, for a site built under `cfgs`.
struct Defined {
    name: String,
    cfgs: Vec<String>,
    /// What it is, for a message: "the type of the sub-graph at …".
    what: String,
}

/// The types of the module of the `types!()` call at `line` and `column` of `sites` and of its included files, `inner`,
/// each view's carrying its `attributes`; an error for each name taken twice and type not defined.
pub(crate) fn of_sites(
    sites: &FileSites,
    inner: &[Arc<FileSites>],
    line: usize,
    column: usize,
    attributes: &CarriedAttributes,
) -> TokenStream {
    let shown: &str = sites.file();
    match sites.placement(line, column) {
        Ok(Placement::First) => {}
        Ok(Placement::InItem) => return error(Span::call_site(), diagnostics::IN_ITEM),
        Ok(Placement::Again(first)) => {
            return error(Span::call_site(), &diagnostics::types_again(&sites.place(first)));
        }
        Err(why) => return not_found(why, shown),
    }
    let (named, collisions): (Vec<Site>, Vec<Collision>) =
        match (sites.named_sites(line, column), sites.collisions(line, column)) {
            (Ok(named), Ok(collisions)) => (named, collisions),
            (Err(why), _) | (_, Err(why)) => return not_found(why, shown),
        };
    let mut out: TokenStream = TokenStream::new();
    // Each named site with the sites of its file: this one's, or an included one's.
    let mut named: Vec<(Site, &FileSites)> = named.into_iter().map(|site: Site| (site, sites)).collect();
    let mut collisions: Vec<(Collision, &FileSites)> =
        collisions.into_iter().map(|collision: Collision| (collision, sites)).collect();
    for included in inner {
        named.extend(included.module_named(&[]).into_iter().map(|site: Site| (site, &**included)));
        collisions.extend(included.module_collisions(&[]).iter().map(|c: &Collision| (c.clone(), &**included)));
    }
    for (collision, owner) in &collisions {
        out.extend(error(Span::call_site(), &collision_refusal(collision, owner)));
    }
    // The types are defined in a module of their own, whose name the module may not take (spec §4.3).
    if let Ok(Some(item)) = sites.declared(line, column, TYPES_MODULE, &[]) {
        return error(Span::call_site(), &diagnostics::types_module_taken(&sites.place(item)));
    }
    let mut items: TokenStream = TokenStream::new();
    let mut impls: TokenStream = TokenStream::new();
    let mut defined: Vec<Defined> = Vec::new();
    for (site, owner) in &named {
        if !site.sub_graph {
            let place: String = owner.place(site.position);
            let leaf: Option<TokenStream> = leaf(site, &place, attributes.vis(), &mut defined, &mut out);
            items.extend(leaf);
            continue;
        }
        let Some(mut layout): Option<Layout> = site.input().as_ref().and_then(NodeInput::layout) else { continue };
        // A field's handle and type, where not written, are what its file says where its value is bound.
        layout.infer(&site.inferred);
        let name: String = site.name();
        let place: String = owner.place(site.position);
        let mut mentions: Mentions = Mentions(Vec::new());
        mentions.layout(&layout);
        let mut refusals: Vec<String> = unnameable(site, &mentions, &name, &place);
        refusals.extend(nested_refusals(&layout, &name, &name, &place));
        refusals.extend(view_refusals(&layout, &name, &name, &place));
        let mut names: Vec<Defined> = VIEWS
            .into_iter()
            .map(|view: ViewKind| Defined {
                name: view_name(&name, view),
                cfgs: site.cfgs.clone(),
                what: format!("{} the sub-graph at {place}", view_what(view)),
            })
            .collect();
        let what: String = format!("the trait of the sub-graph at {place}");
        names.push(Defined { name: trait_name(&name), cfgs: site.cfgs.clone(), what });
        if has_graphs(&layout) {
            let module: String = module_name(&name).unraw().to_string();
            let declared: Option<Position> = sites.declared(line, column, &module, &site.cfgs).ok().flatten();
            if let Some(item) = declared {
                refusals.push(diagnostics::nested_module_taken(&name, &place, &module, &sites.place(item)));
            }
            let what: String = format!("the module of the types nested in `{name}` at {place}");
            names.push(Defined { name: module, cfgs: site.cfgs.clone(), what });
        }
        refusals.extend(coinciding(&names, &defined));
        if !refusals.is_empty() {
            refusals.iter().for_each(|message: &String| out.extend(error(Span::call_site(), message)));
            continue;
        }
        defined.extend(names);
        let context: Context<'_> = Context { cfgs: &cfgs_of(site), attributes };
        let ident: Ident = type_ident(&name, Span::call_site());
        let tree: NamedTypePosition<'_> =
            NamedTypePosition { ident: &ident, chain: vec![name.clone()], shown: name.clone(), depth: 0 };
        let module: TokenStream = define(&layout, &tree, &site.path(), &context, &mut items, &mut impls);
        items.extend(module);
    }
    // Each type is defined in a module of its own and brought in by a glob, so a user's glob import of
    // another type of its name makes the name ambiguous where it is used, rather than hide that type
    // (spec §4.3); `use super::*` lets the types they spell resolve as the module's do.
    let module: Ident = Ident::new(TYPES_MODULE, Span::call_site());
    let vis: &syn::Visibility = attributes.vis();
    out.extend(quote! {
        #[doc = "The types lithia::types!() defines for this module, which it brings in by a glob."]
        mod #module {
            #[allow(unused_imports)]
            use super::*;
            #items
        }
        #[allow(unused_imports)]
        #vis use self::#module::*;
        #impls
    });
    out
}

/// The `cfg`s of a site as attributes, which every item of its types carries.
fn cfgs_of(site: &Site) -> TokenStream {
    site.cfgs.iter().filter_map(|cfg: &String| cfg.parse::<TokenStream>().ok()).collect()
}

/// What every item of one named site's types carries: its `cfg`s and the attributes on each view's structs.
struct Context<'a> {
    cfgs: &'a TokenStream,
    attributes: &'a CarriedAttributes,
}

/// A compile_error! at `span`.
fn error(span: Span, message: &str) -> TokenStream {
    syn::Error::new(span, message).to_compile_error()
}

/// The error for a file whose sites cannot be read, shown as `shown`.
fn not_found(why: NotFound, shown: &str) -> TokenStream {
    error(Span::call_site(), &diagnostics::types_not_found(&why, shown))
}
