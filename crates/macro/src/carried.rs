// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The attributes the types lithia generates carry: those `types!(…)` is given, each on the views its label names,
//! then those lithia's ecosystem adds where the compiled crate depends on its crates (spec §4.3).

use lithia_ecosystem::ViewKind;
use lithia_parsing::names::VIEWS;
use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::{Attribute, Ident, Meta, Path, Token, Visibility};

/// Why `types!(…)` refuses input that is not attributes.
pub(crate) const NOT_ATTRIBUTES: &str = "lithia::types!() takes its types' visibility first, as `pub(crate)`, then \
                                         only attributes, which it puts on every type it defines, as \
                                         `#[doc(hidden)]`, or on one view's where a label names it, as \
                                         `Dto: #[derive(PartialEq)]`; it reads the module it stands in";

/// Why `types!(…)` refuses a visibility that no comma ends.
const VISIBILITY_COMMA: &str = "lithia::types!() takes a comma after its types' visibility, before their \
                                attributes, as `pub(crate), #[doc(hidden)]`";

/// Why `types!(…)` refuses a label after attributes that no comma ends.
const NO_COMMA: &str = "lithia::types!() takes a comma before a label, which starts a group of attributes of its \
                        own, as `#[doc(hidden)], Dto: #[derive(PartialEq)]`";

/// Why `types!(…)` refuses `#[cfg]`.
const CFG: &str = "lithia::types!() puts no `#[cfg]` on its types, whose impls it writes apart from them; put it on \
                   the call, `#[cfg(…)] lithia::types!(…);`";

/// Why `types!(…)` refuses to derive `Default` for a view of handles.
const DEFAULT: &str = "the views of handles lithia::types!() defines cannot derive `Default`, as no handle has a \
                       default; label it for the values' view, `Dto: #[derive(Default)]`";

/// What each view's structs carry: their visibility, `pub` unless `types!(…)` gives another, and their attributes,
/// in the order given (spec §4.3).
#[derive(Clone)]
pub(crate) struct CarriedAttributes {
    vis: Visibility,
    own: TokenStream,
    accessor: TokenStream,
    setter: TokenStream,
    dto: TokenStream,
}

/// `pub`, and no attribute.
impl Default for CarriedAttributes {
    fn default() -> CarriedAttributes {
        CarriedAttributes {
            vis: syn::parse_quote!(pub),
            own: TokenStream::new(),
            accessor: TokenStream::new(),
            setter: TokenStream::new(),
            dto: TokenStream::new(),
        }
    }
}

impl CarriedAttributes {
    /// The visibility of the types, their trait and module, and of their re-export, as written for the module
    /// `types!()` stands in.
    pub(crate) fn vis(&self) -> &Visibility {
        &self.vis
    }

    /// The attributes `view`'s structs carry.
    pub(crate) fn on(&self, view: ViewKind) -> &TokenStream {
        match view {
            ViewKind::Own => &self.own,
            ViewKind::Accessor => &self.accessor,
            ViewKind::Setter => &self.setter,
            ViewKind::Dto => &self.dto,
        }
    }

    /// Adds `attributes` to those of `view`, or of every view where it is `None`.
    fn add(&mut self, view: Option<ViewKind>, attributes: &TokenStream) {
        for each in VIEWS.into_iter().filter(|each: &ViewKind| view.is_none_or(|view: ViewKind| view == *each)) {
            let held: &mut TokenStream = match each {
                ViewKind::Own => &mut self.own,
                ViewKind::Accessor => &mut self.accessor,
                ViewKind::Setter => &mut self.setter,
                ViewKind::Dto => &mut self.dto,
            };
            held.extend(attributes.clone());
        }
    }

    /// Adds `other`'s attributes after this one's, view by view.
    pub(crate) fn extend(&mut self, other: &CarriedAttributes) {
        for view in VIEWS {
            self.add(Some(view), other.on(view));
        }
    }
}

/// The ecosystem's attributes as items carry them, `#[derive(::linbo::Schema)]`, of those `found`, by view.
pub(crate) fn ecosystem(found: &[lithia_ecosystem::Attribute]) -> CarriedAttributes {
    let mut carried: CarriedAttributes = CarriedAttributes::default();
    for attribute in found {
        if let Ok(meta) = attribute.as_str().parse::<TokenStream>() {
            carried.add(attribute.view(), &quote!(#[#meta]));
        }
    }
    carried
}

/// The ecosystem's attributes of those `found` that go on every view, which an unnamed sub-graph's struct carries:
/// it stands for its own views too.
pub(crate) fn every_view(found: &[lithia_ecosystem::Attribute]) -> TokenStream {
    found
        .iter()
        .filter(|attribute: &&lithia_ecosystem::Attribute| attribute.view().is_none())
        .filter_map(|attribute: &lithia_ecosystem::Attribute| attribute.as_str().parse::<TokenStream>().ok())
        .map(|meta: TokenStream| quote!(#[#meta]))
        .collect()
}

/// The ecosystem's attributes for the crate being compiled, which its `Cargo.toml` asks for, by view.
pub(crate) fn compiled() -> CarriedAttributes {
    ecosystem(&lithia_ecosystem::compiled())
}

/// The ecosystem's attributes for an unnamed sub-graph's struct in the crate being compiled.
pub(crate) fn compiled_local() -> TokenStream {
    every_view(&lithia_ecosystem::compiled())
}

/// One group of `types!(…)`'s input: the view its label names, or none for every view, and its attributes.
struct Group {
    view: Option<ViewKind>,
    attributes: Vec<Attribute>,
}

/// `types!(…)`'s input: a visibility, then a comma unless nothing follows, and the groups of attributes; `pub`
/// where none is given (spec §4.3).
fn visibility_and_groups(input: ParseStream<'_>) -> syn::Result<(Visibility, Vec<Group>)> {
    if !input.peek(Token![pub]) {
        return Ok((syn::parse_quote!(pub), groups(input)?));
    }
    let vis: Visibility = input.parse()?;
    if !input.is_empty() {
        if !input.peek(Token![,]) {
            return Err(input.error(VISIBILITY_COMMA));
        }
        let _: Token![,] = input.parse()?;
    }
    Ok((vis, groups(input)?))
}

/// Groups of outer attributes, each but the first after a comma, each labelled `Own:`, `Accessor:`, `Setter:` or
/// `Dto:` or not, a trailing comma allowed (spec §4.3).
fn groups(input: ParseStream<'_>) -> syn::Result<Vec<Group>> {
    let mut groups: Vec<Group> = Vec::new();
    while !input.is_empty() {
        let labelled: bool = input.peek(Ident) && input.peek2(Token![:]) && !input.peek2(Token![::]);
        let view: Option<(ViewKind, Ident)> = match labelled {
            true => {
                let ident: Ident = input.parse()?;
                let _: Token![:] = input.parse()?;
                let view: ViewKind =
                    VIEWS.into_iter().find(|view: &ViewKind| ident == view.label()).ok_or_else(|| {
                        let message: String = format!(
                            "`{ident}` names no view of the types lithia::types!() defines; label attributes `Own:`, \
                         `Accessor:`, `Setter:` or `Dto:`, or none for every view"
                        );
                        syn::Error::new(ident.span(), message)
                    })?;
                Some((view, ident))
            }
            false => None,
        };
        let inner: bool = input.peek(Token![#]) && input.peek2(Token![!]);
        let attributes: Vec<Attribute> = if inner { Vec::new() } else { Attribute::parse_outer(input)? };
        if attributes.is_empty() {
            return Err(match view {
                Some((_, ident)) => syn::Error::new(
                    ident.span(),
                    format!(
                        "`{ident}:` labels no attribute; write those of that view after it, as `{ident}: \
                         #[derive(PartialEq)]`"
                    ),
                ),
                None => input.error(NOT_ATTRIBUTES),
            });
        }
        groups.push(Group { view: view.map(|(view, _): (ViewKind, Ident)| view), attributes });
        if input.is_empty() {
            break;
        }
        if !input.peek(Token![,]) {
            let label: bool = input.peek(Ident) && input.peek2(Token![:]) && !input.peek2(Token![::]);
            return Err(input.error(if label { NO_COMMA } else { NOT_ATTRIBUTES }));
        }
        let _: Token![,] = input.parse()?;
    }
    Ok(groups)
}

/// The visibility and attributes `types!(…)` is given, by view, and an error for each `#[cfg]` and derive of `Default`
/// on a view of handles, which leaves out the `Clone` and `Debug` it has; the values' view keeps every derive (spec §4.3).
pub(crate) fn given(input: TokenStream) -> (CarriedAttributes, TokenStream) {
    let (vis, groups): (Visibility, Vec<Group>) = match visibility_and_groups.parse2(input) {
        Ok(given) => given,
        Err(error) => return (CarriedAttributes::default(), error.to_compile_error()),
    };
    let (mut kept, mut refused): (CarriedAttributes, Vec<syn::Error>) =
        (CarriedAttributes { vis, ..CarriedAttributes::default() }, Vec::new());
    for Group { view, attributes } in groups {
        for attribute in attributes {
            let meta: &Meta = &attribute.meta;
            let attribute = |meta: Option<TokenStream>| -> TokenStream {
                meta.map(|meta: TokenStream| quote!(#[#meta])).unwrap_or_default()
            };
            match view {
                // What the views of handles refuse is reported once, and the values' view refuses no more.
                None => {
                    let handles: TokenStream = attribute(carried(meta, Handles::Unlabelled, &mut refused));
                    for view in [ViewKind::Own, ViewKind::Accessor, ViewKind::Setter] {
                        kept.add(Some(view), &handles);
                    }
                    kept.add(Some(ViewKind::Dto), &attribute(carried(meta, Handles::None, &mut Vec::new())));
                }
                Some(ViewKind::Dto) => {
                    kept.add(Some(ViewKind::Dto), &attribute(carried(meta, Handles::None, &mut refused)))
                }
                Some(view) => kept.add(Some(view), &attribute(carried(meta, Handles::Labelled, &mut refused))),
            }
        }
    }
    (kept, refused.iter().map(syn::Error::to_compile_error).collect())
}

/// Which views an attribute goes on, which decides what of a derive they refuse.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Handles {
    /// The values' view alone, which takes every derive.
    None,
    /// A view of handles its label names, which refuses `Default`.
    Labelled,
    /// Every view, as no label names one: the views of handles refuse every derive no handle can have.
    Unlabelled,
}

/// Whether `path` names a trait no handle can have, which a derive for every view would ask of handles:
/// `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`, and serde's `Serialize` and `Deserialize` by any path.
fn never_handles(path: &Path) -> bool {
    let compared: bool = ["PartialEq", "Eq", "PartialOrd", "Ord"].iter().any(|name: &&str| standard(path, "cmp", name));
    let serde: bool = path
        .segments
        .last()
        .is_some_and(|last: &syn::PathSegment| last.ident == "Serialize" || last.ident == "Deserialize");
    compared || standard(path, "hash", "Hash") || standard(path, "default", "Default") || serde
}

/// What a struct carries of `meta`: it as written, on a view of handles a derive without `Clone` and `Debug`, or
/// nothing; an error in `refused` for each part it cannot carry, `cfg_attr`'s read alike.
fn carried(meta: &Meta, handles: Handles, refused: &mut Vec<syn::Error>) -> Option<TokenStream> {
    if meta.path().is_ident("cfg") {
        refused.push(syn::Error::new_spanned(meta.path(), CFG));
        return None;
    }
    let Meta::List(list) = meta else { return Some(meta.to_token_stream()) };
    // What does not parse is kept as written, for rustc to report.
    if handles != Handles::None
        && list.path.is_ident("derive")
        && let Ok(paths) = Punctuated::<Path, Token![,]>::parse_terminated.parse2(list.tokens.clone())
    {
        let mut derived: Vec<&Path> = Vec::new();
        for path in &paths {
            // An unlabelled derive goes on the values too, where it belongs: say so, rather than let rustc refuse
            // each handle (spec §4.3).
            if handles == Handles::Unlabelled && never_handles(path) {
                let shown: String = path.to_token_stream().to_string().replace(' ', "");
                let message: String =
                    format!("handles can't derive `{shown}`; put it on the values: `Dto: #[derive({shown})]`");
                refused.push(syn::Error::new_spanned(path, message));
            } else if standard(path, "default", "Default") {
                refused.push(syn::Error::new_spanned(path, DEFAULT));
            } else if !standard(path, "clone", "Clone") && !standard(path, "fmt", "Debug") {
                // `Clone` and `Debug` the views of handles implement already, and a derive of them would conflict.
                derived.push(path);
            }
        }
        let derive: &Path = &list.path;
        return (!derived.is_empty()).then(|| quote!(#derive(#(#derived),*)));
    }
    if list.path.is_ident("cfg_attr")
        && let Ok(parts) = Punctuated::<Meta, Token![,]>::parse_terminated.parse2(list.tokens.clone())
        && parts.len() > 1
    {
        let mut parts: syn::punctuated::IntoIter<Meta> = parts.into_iter();
        let predicate: Option<Meta> = parts.next();
        let inner: Vec<TokenStream> = parts.filter_map(|part: Meta| carried(&part, handles, refused)).collect();
        let cfg_attr: &Path = &list.path;
        return (!inner.is_empty()).then(|| quote!(#cfg_attr(#predicate, #(#inner),*)));
    }
    Some(meta.to_token_stream())
}

/// Whether `path` names the standard library's `name` in its module `module`: `Debug`, `fmt::Debug`,
/// `std::fmt::Debug` or `core::fmt::Debug`.
fn standard(path: &Path, module: &str, name: &str) -> bool {
    let segments: Vec<String> =
        path.segments.iter().map(|segment: &syn::PathSegment| segment.ident.to_string()).collect();
    match segments.as_slice() {
        [last] => path.leading_colon.is_none() && last == name,
        [parent, last] => path.leading_colon.is_none() && parent == module && last == name,
        [root, parent, last] => (root == "std" || root == "core") && parent == module && last == name,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `types!(…)` keeps of `input` for each view, in `VIEWS`' order, and the messages of what it refuses.
    fn read(input: TokenStream) -> ([String; 4], Vec<String>) {
        let (kept, refused): (CarriedAttributes, TokenStream) = given(input);
        let messages: Vec<String> = refused
            .into_iter()
            .filter_map(|tree: proc_macro2::TokenTree| match tree {
                proc_macro2::TokenTree::Group(group) => syn::parse2::<syn::LitStr>(group.stream()).ok(),
                _ => None,
            })
            .map(|message: syn::LitStr| message.value())
            .collect();
        (VIEWS.map(|view: ViewKind| kept.on(view).to_string().replace(' ', "")), messages)
    }

    /// What `types!(…)` keeps of unlabelled `input` on the views of handles, which keep alike, and on the values'.
    fn handles_and_values(input: TokenStream) -> (String, String) {
        let ([own, accessor, setter, dto], refused): ([String; 4], Vec<String>) = read(input);
        assert!(refused.is_empty() && own == accessor && own == setter, "{refused:?}");
        (own, dto)
    }

    #[test]
    fn unlabelled_attributes_go_on_every_view_and_the_handles_leave_out_the_derives_they_have() {
        let (handles, values): (String, String) = handles_and_values(
            quote!(#[derive(Shown, Debug)] #[derive(Clone)] #[doc = "Shared."] #[allow(missing_docs)]),
        );
        assert_eq!(handles, "#[derive(Shown)]#[doc=\"Shared.\"]#[allow(missing_docs)]");
        assert_eq!(values, "#[derive(Shown,Debug)]#[derive(Clone)]#[doc=\"Shared.\"]#[allow(missing_docs)]");
        let (handles, _): (String, String) = handles_and_values(
            quote!(#[derive(std::fmt::Debug, core::clone::Clone, fmt::Debug, my::Debug, ::std::fmt::Debug)]),
        );
        assert_eq!(handles, "#[derive(my::Debug)]");
        let (handles, values): (String, String) = handles_and_values(quote! {
            #[cfg_attr(feature = "x", derive(Debug), derive(Shown))]
            #[cfg_attr(test, derive(Clone))]
            #[cfg_attr(a, cfg_attr(b, derive(Shown, Debug)))]
        });
        assert_eq!(handles, "#[cfg_attr(feature=\"x\",derive(Shown))]#[cfg_attr(a,cfg_attr(b,derive(Shown)))]");
        assert!(values.contains("derive(Clone)") && values.contains("derive(Shown,Debug)"), "{values}");
    }

    #[test]
    fn a_label_puts_its_attributes_on_its_view_alone_in_the_order_given() {
        let (kept, refused): ([String; 4], Vec<String>) = read(quote! {
            #[doc(hidden)], Dto: #[derive(PartialEq, Default, Debug, Clone)] #[repr(C)], Accessor: #[derive(Debug, Eq)],
            Setter: #[allow(dead_code)], Own: #[must_use], Dto: #[non_exhaustive],
        });
        assert!(refused.is_empty(), "{refused:?}");
        assert_eq!(
            kept,
            [
                "#[doc(hidden)]#[must_use]",
                "#[doc(hidden)]#[derive(Eq)]",
                "#[doc(hidden)]#[allow(dead_code)]",
                "#[doc(hidden)]#[derive(PartialEq,Default,Debug,Clone)]#[repr(C)]#[non_exhaustive]",
            ]
            .map(str::to_owned)
        );
    }

    #[test]
    fn a_cfg_and_a_default_derive_on_a_view_of_handles_are_refused() {
        let (kept, refused): ([String; 4], Vec<String>) =
            read(quote!(#[cfg(test)] #[derive(Shown, Default)] #[cfg_attr(unix, cfg(test))] #[repr(C)]));
        assert_eq!(kept[0], "#[derive(Shown)]#[repr(C)]");
        assert_eq!(kept[3], "#[derive(Shown,Default)]#[repr(C)]");
        let unlabelled: &str = "handles can't derive `Default`; put it on the values: `Dto: #[derive(Default)]`";
        assert_eq!(refused, [CFG, unlabelled, CFG]);
        // The values' view takes `Default`, a view of handles labelled refuses it, and a `cfg` is refused anywhere.
        let (kept, refused): ([String; 4], Vec<String>) =
            read(quote!(Dto: #[derive(Default)] #[cfg(unix)], Setter: #[derive(Default, Hash)]));
        assert_eq!((kept[2].as_str(), kept[3].as_str()), ("#[derive(Hash)]", "#[derive(Default)]"));
        assert_eq!(refused, [CFG, DEFAULT]);
    }

    #[test]
    fn an_unlabelled_derive_no_handle_can_have_is_refused_and_put_on_the_values() {
        let (kept, refused): ([String; 4], Vec<String>) = read(quote! {
            #[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Default, Shown)],
            #[derive(serde::Serialize, Deserialize, std::cmp::PartialEq, my::Hash, Debug)]
        });
        assert_eq!(kept[0], "#[derive(Shown)]#[derive(my::Hash)]");
        assert_eq!(
            kept[3],
            "#[derive(PartialEq,Eq,PartialOrd,Ord,Hash,Default,Shown)]\
             #[derive(serde::Serialize,Deserialize,std::cmp::PartialEq,my::Hash,Debug)]"
        );
        let told = |name: &str| -> String {
            format!("handles can't derive `{name}`; put it on the values: `Dto: #[derive({name})]`")
        };
        let names: [&str; 9] = [
            "PartialEq",
            "Eq",
            "PartialOrd",
            "Ord",
            "Hash",
            "Default",
            "serde::Serialize",
            "Deserialize",
            "std::cmp::PartialEq",
        ];
        assert_eq!(refused, names.map(told));
        // Labelled for a view of handles, they are rustc's to refuse, but `Default`, which lithia refuses there too.
        let (kept, refused): ([String; 4], Vec<String>) = read(quote!(Own: #[derive(PartialEq, Hash)]));
        assert_eq!((kept[0].as_str(), refused.len()), ("#[derive(PartialEq,Hash)]", 0));
    }

    #[test]
    fn input_out_of_the_grammar_is_refused_with_what_to_write() {
        assert_eq!(read(quote!(Pos)).1, [NOT_ATTRIBUTES]);
        assert_eq!(read(quote!(#![allow(dead_code)])).1, [NOT_ATTRIBUTES]);
        assert_eq!(read(quote!(#[derive(PartialEq)] ;)).1, [NOT_ATTRIBUTES]);
        assert_eq!(read(quote!(Dto: #[doc(hidden)], ,)).1, [NOT_ATTRIBUTES]);
        assert_eq!(read(quote!(#[doc(hidden)] Dto: #[derive(Debug)])).1, [NO_COMMA]);
        assert_eq!(
            read(quote!(Values: #[derive(Debug)])).1,
            ["`Values` names no view of the types lithia::types!() defines; label attributes `Own:`, `Accessor:`, \
              `Setter:` or `Dto:`, or none for every view"]
        );
        assert_eq!(
            read(quote!(#[doc(hidden)], Dto:)).1,
            ["`Dto:` labels no attribute; write those of that view after it, as `Dto: #[derive(PartialEq)]`"]
        );
        // A path is no label, and a trailing comma is allowed.
        assert_eq!(read(quote!(lithia::Dto: #[doc(hidden)])).1, [NOT_ATTRIBUTES]);
        assert!(read(quote!(#[doc(hidden)],)).1.is_empty());
        assert!(read(TokenStream::new()).1.is_empty());
    }

    #[test]
    fn the_ecosystems_attributes_go_on_the_view_each_names() {
        let manifest: &str = "[dependencies]\nlinbo = { version = \"0.1\", optional = true }\n";
        let found: Vec<lithia_ecosystem::Attribute> = lithia_ecosystem::attributes(manifest, None).expect("TOML");
        let carried: CarriedAttributes = ecosystem(&found);
        assert_eq!(
            VIEWS.map(|view: ViewKind| carried.on(view).to_string().replace(' ', "")),
            ["", "", "", "#[cfg_attr(feature=\"linbo\",derive(::linbo::Schema))]"].map(str::to_owned)
        );
        // An unnamed sub-graph's struct stands for its views, so it takes only what goes on every view.
        assert!(every_view(&found).is_empty());
    }
}
