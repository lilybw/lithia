// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! `lithia::types!()`: the types of a module's named sub-graphs and leaves, read from its file (spec §3.7, §4.3).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::Ident;
use syn::ext::IdentExt;

use lithia_ecosystem::View;
use lithia_parsing::{
    Collision, Declaration, FileSites, Layout, Looked, Named, Naming, NodeInput, NotFound, Placement, Position, Rival,
    Site, TRAIT_SUFFIX, included, module_name, sites_of, type_ident,
};

use crate::carried::{self, Carried, VIEWS};
use crate::node::TYPES_MODULE;

mod define;
mod impls;
mod refusals;
#[cfg(test)]
mod tests;

use define::{Tree, define, has_graphs, leaf, suffix, view_what};
use refusals::{Mentions, coinciding, nested_refusals, unnameable, view_refusals};

/// Why `types!()` defines nothing where it is given no file, and how rust-analyzer gives it one.
pub(crate) const NO_FILE: &str = "lithia::types!() reads its module's file for the sub-graphs it names, and was \
     given no file: rust-analyzer gives a macro its file only under its postcard protocol, with \
     `RUST_ANALYZER_USE_POSTCARD=1` in its environment (in VS Code, `\"rust-analyzer.server.extraEnv\": \
     { \"RUST_ANALYZER_USE_POSTCARD\": \"1\" }`); rustc always gives it, so builds are unaffected";

/// Why a `types!()` inside an item defines nothing.
const IN_ITEM: &str = "lithia::types!() stands among its module's items, not inside a function, impl, trait or \
                       `const`: the types it defines are its module's";

/// Expands `types!(…)` at `line` and `column` of `file`, shown as `shown`: its input is the attributes for the views
/// they name, put before `ecosystem`'s, which the crate's dependencies ask for (spec §4.3).
pub(crate) fn expand(
    input: TokenStream,
    file: Option<&Path>,
    shown: &str,
    line: usize,
    column: usize,
    ecosystem: &Carried,
) -> TokenStream {
    let (mut attributes, mut out): (Carried, TokenStream) = carried::given(input);
    attributes.extend(ecosystem);
    let Some(file): Option<&Path> = file else {
        out.extend(error(Span::call_site(), NO_FILE));
        return out;
    };
    // A standalone doctest's call is found in the doc comment its code comes from (spec §4.3).
    let (sites, at): (Arc<FileSites>, Position) = match sites_of(file, line, column, Looked::Types) {
        Ok(found) => found,
        Err(why) => {
            out.extend(not_found(why, shown));
            return out;
        }
    };
    // The files the module `include!`s are among its items, and so are their named sites (spec §4.3).
    let inner: Vec<(String, Arc<FileSites>)> = match sites.call_module(at.line, at.column) {
        Ok(module) => included(file, &sites, &module)
            .into_iter()
            .map(|(path, sites): (PathBuf, Arc<FileSites>)| (path.display().to_string(), sites))
            .collect(),
        Err(_) => Vec::new(),
    };
    out.extend(of_sites(&sites, &inner, shown, at.line, at.column, &attributes));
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
    inner: &[(String, Arc<FileSites>)],
    shown: &str,
    line: usize,
    column: usize,
    attributes: &Carried,
) -> TokenStream {
    let at = |position: Position| -> String { format!("{shown}:{}:{}", position.line, position.column) };
    match sites.placement(line, column) {
        Ok(Placement::First) => {}
        Ok(Placement::InItem) => return error(Span::call_site(), IN_ITEM),
        Ok(Placement::Again(first)) => {
            let message: String = format!(
                "lithia::types!() stands once in a module, and this module calls it at {} already, which defines \
                 the types of all its named sub-graphs",
                at(first)
            );
            return error(Span::call_site(), &message);
        }
        Err(why) => return not_found(why, shown),
    }
    let (named, collisions): (Vec<Site>, Vec<Collision>) =
        match (sites.named_sites(line, column), sites.collisions(line, column)) {
            (Ok(named), Ok(collisions)) => (named, collisions),
            (Err(why), _) | (_, Err(why)) => return not_found(why, shown),
        };
    let mut out: TokenStream = TokenStream::new();
    // Each named site with how messages show its file: this one's, or an included one's.
    let mut named: Vec<(Site, &str)> = named.into_iter().map(|site: Site| (site, shown)).collect();
    let mut collisions: Vec<(Collision, &str, &FileSites)> =
        collisions.into_iter().map(|collision: Collision| (collision, shown, sites)).collect();
    for (file, included) in inner {
        named.extend(included.module_named(&[]).into_iter().map(|site: Site| (site, file.as_str())));
        let found = |c: &Collision| -> (Collision, &str, &FileSites) { (c.clone(), file.as_str(), included) };
        collisions.extend(included.module_collisions(&[]).iter().map(found));
    }
    for (Collision { name, site, rival }, file, owner) in &collisions {
        let at = |position: Position| -> String { format!("{file}:{}:{}", position.line, position.column) };
        // How the `let` or return type of the site at a position names the type taken, `Pos` or one of its views'.
        let names = |position: Position| -> String {
            match owner.named_at(position) {
                Some(own) if own != name => format!("`{own}`"),
                _ => "it".to_owned(),
            }
        };
        let clash = |site: Position, verb: &str, item: Position| -> String {
            // The module's own alias or import of the site's name says what it is and how to mend it (spec §4.6).
            let named: Option<Named> =
                owner.locate(site.line, site.column).ok().and_then(|found: Site| Naming::of(owner, &found).named);
            let subject: String = format!("the `node!` at {}", at(site));
            if let Some(message) = named.as_ref().and_then(|named: &Named| named.declared_here(&subject, &at)) {
                return message;
            }
            // An item is said with what it is, "the struct `Pos`"; an import as its name.
            let kind: String = match owner.declaration_at(item) {
                Some(declaration @ (Declaration::Alias(_) | Declaration::Item(_))) => {
                    format!("{} ", declaration.what())
                }
                _ => String::new(),
            };
            format!(
                "lithia::types!() generates the type `{name}` for the `node!` at {}, whose {} names {}, and this \
                 module {verb} {kind}`{name}` at {}; rename one of the two",
                at(site),
                owner.namer_at(site),
                names(site),
                at(item)
            )
        };
        let alike = |position: Position| -> bool { owner.named_at(position) == Some(name.as_str()) };
        let message: String = match rival {
            Rival::Site(earlier) if alike(*earlier) && alike(*site) => {
                format!("`{name}` names two `node!`s of this module, at {} and at {}", at(*earlier), at(*site))
            }
            Rival::Site(earlier) => format!(
                "lithia::types!() generates the type `{name}` for two `node!`s of this module: at {}, whose {} names \
                 {}, and at {}, whose {} names {}; name one of the two apart",
                at(*earlier),
                owner.namer_at(*earlier),
                names(*earlier),
                at(*site),
                owner.namer_at(*site),
                names(*site)
            ),
            Rival::Item(item) => clash(*site, "declares", *item),
            Rival::Import(item) => clash(*site, "imports", *item),
            Rival::Path(earlier) => format!(
                "two sub-graphs of this module take the node path `{name}`, at {} and at {}; bind one by another name",
                at(*earlier),
                at(*site)
            ),
        };
        out.extend(error(Span::call_site(), &message));
    }
    // The types are defined in a module of their own, whose name the module may not take (spec §4.3).
    if let Ok(Some(item)) = sites.declared(line, column, TYPES_MODULE, &[]) {
        let message: String = format!(
            "this module declares `{TYPES_MODULE}` at {}, the module in which lithia::types!() defines its types; \
             rename it",
            at(item)
        );
        return error(Span::call_site(), &message);
    }
    let mut items: TokenStream = TokenStream::new();
    let mut impls: TokenStream = TokenStream::new();
    let mut defined: Vec<Defined> = Vec::new();
    for (site, file) in &named {
        let at = |position: Position| -> String { format!("{file}:{}:{}", position.line, position.column) };
        if !site.sub_graph {
            let leaf: Option<TokenStream> = leaf(site, &at(site.position), &mut defined, &mut out);
            items.extend(leaf);
            continue;
        }
        let Some(mut layout): Option<Layout> = site.input().as_ref().and_then(NodeInput::layout) else { continue };
        // A field's handle and type, where not written, are what its file says where its value is bound.
        layout.infer(&site.inferred);
        let name: String = site.name();
        let place: String = at(site.position);
        let mut mentions: Mentions = Mentions(Vec::new());
        mentions.layout(&layout);
        let mut refusals: Vec<String> = unnameable(site, &mentions, &name, &place);
        refusals.extend(nested_refusals(&layout, &name, &name, &place));
        refusals.extend(view_refusals(&layout, &name, &name, &place));
        let mut names: Vec<Defined> = VIEWS
            .into_iter()
            .map(|view: View| Defined {
                name: format!("{name}{}", suffix(view)),
                cfgs: site.cfgs.clone(),
                what: format!("{} the sub-graph at {place}", view_what(view)),
            })
            .collect();
        let what: String = format!("the trait of the sub-graph at {place}");
        names.push(Defined { name: format!("{name}{TRAIT_SUFFIX}"), cfgs: site.cfgs.clone(), what });
        if has_graphs(&layout) {
            let module: String = module_name(&name).unraw().to_string();
            let declared: Option<Position> = sites.declared(line, column, &module, &site.cfgs).ok().flatten();
            if let Some(item) = declared {
                refusals.push(format!(
                    "`{name}` at {place} holds sub-graphs, whose types go in the module `{module}`, and this module \
                     declares `{module}` at {shown}:{}:{}",
                    item.line, item.column
                ));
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
        let tree: Tree<'_> = Tree { ident: &ident, chain: vec![name.clone()], shown: name.clone(), depth: 0 };
        let module: TokenStream = define(&layout, &tree, &site.path(), &context, &mut items, &mut impls);
        items.extend(module);
    }
    // Each type is defined in a module of its own and brought in by a glob, so a user's glob import of
    // another type of its name makes the name ambiguous where it is used, rather than hide that type
    // (spec §4.3); `use super::*` lets the types they spell resolve as the module's do.
    let module: Ident = Ident::new(TYPES_MODULE, Span::call_site());
    out.extend(quote! {
        #[doc = "The types lithia::types!() defines for this module, which it brings in by a glob."]
        mod #module {
            #[allow(unused_imports)]
            use super::*;
            #items
        }
        #[allow(unused_imports)]
        pub use self::#module::*;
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
    attributes: &'a Carried,
}

/// A compile_error! at `span`.
fn error(span: Span, message: &str) -> TokenStream {
    syn::Error::new(span, message).to_compile_error()
}

/// The error for a file whose sites cannot be read.
fn not_found(why: NotFound, shown: &str) -> TokenStream {
    let message: String = match why {
        NotFound::Unread => format!("lithia::types!() could not read its file, {shown}"),
        // syn's reason names what it cannot read, which rustc may accept (spec §4.3).
        NotFound::Unparsed { message, at } => format!(
            "lithia::types!() could not parse its file, {shown}, to find the sub-graphs it names: at {shown}:{}:{}, \
             {message}",
            at.line, at.column
        ),
        NotFound::NoCall => "lithia::types!() is not where its file has it: it stands in a module's own source, at \
                             item position, not in what another macro writes"
            .to_owned(),
    };
    error(Span::call_site(), &message)
}
