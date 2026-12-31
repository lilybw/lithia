// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What `types!()` defines and refuses, on fixture files (spec §4.3, §4.6).

use proc_macro2::{TokenStream, TokenTree};
use quote::{ToTokens, quote};
use syn::visit::Visit;
use syn::{Ident, Type, Visibility};

use lithia_parsing::site::FileSites;

use super::define::{rebased, rebased_vis};
use lithia_parsing::diagnostics::{IN_ITEM, NO_FILE};

use super::{expand, of_sites};
use crate::carried::{self, CarriedAttributes};

/// The messages of the `compile_error!`s in `tokens`, in order.
fn errors(tokens: TokenStream) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    for (at, tree) in trees.iter().enumerate() {
        if let TokenTree::Ident(ident) = tree
            && ident == "compile_error"
            && let Some(TokenTree::Group(group)) = trees.get(at + 2)
        {
            let message: syn::LitStr = syn::parse2(group.stream()).expect("a message");
            found.push(message.value());
        }
    }
    found
}

/// The `types!()` of `source` at its first `lithia::types!`, its errors only.
fn errors_of(source: &str) -> Vec<String> {
    errors(expanded_at(source, 0))
}

/// What the `nth` `lithia::types!` call of `source` defines, as if its file were `src/a.rs`.
fn expanded_at(source: &str, nth: usize) -> TokenStream {
    let sites: FileSites = FileSites::parse_file(source, "src/a.rs").expect("the file parses");
    let (line, column): (usize, usize) = source
        .lines()
        .enumerate()
        .flat_map(|(at, text): (usize, &str)| {
            text.match_indices("lithia::types!").map(move |(byte, _): (usize, &str)| (at + 1, byte + 1))
        })
        .nth(nth)
        .expect("a call");
    of_sites(&sites, &[], line, column, &CarriedAttributes::default())
}

#[test]
fn without_a_file_types_defines_nothing_and_says_how_rust_analyzer_gives_one() {
    let expanded: TokenStream = expand(TokenStream::new(), None, 1, 1, &CarriedAttributes::default());
    assert_eq!(errors(expanded.clone()), [NO_FILE]);
    assert!(!expanded.to_string().contains("struct"));
    assert!(NO_FILE.contains("RUST_ANALYZER_USE_POSTCARD=1") && !NO_FILE.contains("toolchain"));
}

#[test]
fn a_file_not_read_or_a_call_not_found_is_an_error_and_input_is_refused() {
    let absent: std::path::PathBuf =
        std::env::temp_dir().join(format!("lithia-types-absent-{}.rs", std::process::id()));
    let unread: String = format!("lithia::types!() could not read its file, {}", absent.display());
    assert_eq!(
        errors(expand(TokenStream::new(), Some(&absent), 1, 1, &CarriedAttributes::default())),
        [unread.as_str()]
    );
    let sites: FileSites = FileSites::parse_file("fn main() {}\n", "src/x.rs").expect("the file parses");
    let none: CarriedAttributes = CarriedAttributes::default();
    assert!(errors(of_sites(&sites, &[], 1, 1, &none))[0].contains("is not where its file has it"));
    // Input that is no attributes is refused, and the file is still read.
    let input: TokenStream = quote!(Pos);
    assert_eq!(errors(expand(input, Some(&absent), 1, 1, &none)), [carried::NOT_ATTRIBUTES, unread.as_str()]);
}

#[test]
fn a_file_syn_cannot_read_is_reported_with_syns_reason_and_its_place() {
    // A guard pattern, which syn does not read; rustc's own message, if any, is beside this one (spec §4.3).
    let unread: std::path::PathBuf =
        std::env::temp_dir().join(format!("lithia-types-unread-{}.rs", std::process::id()));
    std::fs::write(&unread, "lithia::types!();\n\nfn f(x: u8) {\n    match x { (y if y > 0) | 0 => {} }\n}\n")
        .expect("written");
    let reported: Vec<String> = errors(expand(TokenStream::new(), Some(&unread), 1, 1, &CarriedAttributes::default()));
    let _: std::io::Result<()> = std::fs::remove_file(&unread);
    let shown: String = unread.display().to_string();
    assert_eq!(
        reported,
        [format!(
            "lithia::types!() could not parse its file, {shown}, to find the sub-graphs it names: at {shown}:4:18, \
             expected `,`"
        )]
    );
}

#[test]
fn collisions_name_both_places() {
    let source: &str = "lithia::types!();\n\nstruct Taken;\nmod pos {}\nuse other::{Used, Point as Renamed};\n\nfn a() {\n    \
                        let p: Pos = node!(x: u32 = 1);\n    let q: Pos = node!(y: u32 = 2);\n    \
                        let t: Taken = node!(z: u32 = 3);\n    let n: Pos = node!(1u8);\n    \
                        let r: Rect = node!(inner: node!(w: u32 = 1));\n    let u: Used = node!(2u8);\n    \
                        let v: Renamed = node!(w: 3u8);\n}\n\nfn b() {\n    let s: Spot = node!(size: node!(h: u8 = 2));\n}\n\n\
                        mod rect {}\n";
    let clash = |name: &str, site: &str, verb: &str, item: &str| -> String {
        format!(
            "lithia::types!() generates the type `{name}` for the `node!` at src/a.rs:{site}, whose `let` names \
             it, and this module {verb} `{name}` at src/a.rs:{item}; rename one of the two"
        )
    };
    let imported = |name: &str, path: &str, item: &str, site: &str, fix: &str| -> String {
        format!(
            "`{name}` is a name this module imports, `{path}`, at src/a.rs:{item}, and the `let` of the `node!` at \
             src/a.rs:{site} names it: {fix}, or give the `node!` a name of its own, and `lithia::types!()` \
             defines its type"
        )
    };
    assert_eq!(
        errors_of(source),
        [
            "`Pos` names two `node!`s of this module, at src/a.rs:8:18 and at src/a.rs:9:18".to_owned(),
            clash("Taken", "10:20", "declares the struct", "3:8"),
            // A leaf its `let` names takes the name as a sub-graph does.
            "`Pos` names two `node!`s of this module, at src/a.rs:8:18 and at src/a.rs:11:18".to_owned(),
            // An import of the site's own name says which, and how to mend it, a leaf by its handle.
            imported(
                "Used",
                "other::Used",
                "5:13",
                "13:19",
                "lithia defines the types of nodes itself, so write the handle in place of `Used`, as \
                 `let u: SourceHandle<u8> = …`",
            ),
            imported(
                "Renamed",
                "other::Point as Renamed",
                "5:28",
                "14:22",
                "lithia defines a sub-graph's type only where its `node!` names it, so make `Renamed` by the \
                 `node!` that names it and call that",
            ),
            "`Rect` at src/a.rs:12:19 holds sub-graphs, whose types go in the module `rect`, and this module \
             declares `rect` at src/a.rs:21:5"
                .to_owned(),
        ]
    );
    // The types' module takes its name in the module too.
    let module: &str = "lithia::types!();\n\nmod lithia_types {}\n";
    assert_eq!(
        errors_of(module),
        ["this module declares `lithia_types` at src/a.rs:3:5, the module in which lithia::types!() defines its \
          types; rename it"]
    );
}

#[test]
fn a_functions_value_named_by_its_return_type_collides_as_a_lets_does() {
    let source: &str = "lithia::types!();\n\nstruct Taken;\n\nfn a() -> Taken { node!(1u8) }\n\nfn b() -> Pos { \
                        node!(x: u32 = 1) }\n\nfn c() -> PosDto { node!(y: u32 = 2) }\n";
    assert_eq!(
        errors_of(source),
        [
            "lithia::types!() generates the type `Taken` for the `node!` at src/a.rs:5:19, whose function's \
             return type names it, and this module declares the struct `Taken` at src/a.rs:3:8; rename one of \
             the two",
            "lithia::types!() generates the type `PosDto` for two `node!`s of this module: at src/a.rs:7:17, whose \
             function's return type names `Pos`, and at src/a.rs:9:20, whose function's return type names it; \
             name one of the two apart",
        ]
    );
}

#[test]
fn a_node_path_two_sub_graphs_take_is_reported_at_both() {
    let source: &str = "lithia::types!();\n\nimpl From<u32> for Shop {\n    fn from(n: u32) -> Shop { let stock = node!(a: n); \
                        todo!() }\n}\n\nimpl From<u32> for Shop {\n    fn from(n: u32) -> Shop { let stock = node!(a: n); \
                        todo!() }\n}\n";
    assert_eq!(
        errors_of(source),
        ["two sub-graphs of this module take the node path `<Shop as From<u32>>::from@stock`, at src/a.rs:4:43 \
          and at src/a.rs:8:43; bind one by another name"]
    );
}

#[test]
fn a_types_call_stands_once_among_its_modules_items() {
    let source: &str = "lithia::types!();\n\nfn f() {\n    lithia::types!();\n}\n\nlithia::types!();\n";
    assert_eq!(errors(expanded_at(source, 0)), Vec::<String>::new());
    assert_eq!(errors(expanded_at(source, 1)), [IN_ITEM]);
    assert_eq!(
        errors(expanded_at(source, 2)),
        ["lithia::types!() stands once in a module, and this module calls it at src/a.rs:1:1 already, which \
          defines the types of all its named sub-graphs"]
    );
}

#[test]
fn names_two_types_define_in_one_module_are_refused() {
    let source: &str = "lithia::types!();\n\nfn a() {\n    let s: HttpServer = node!(x: node!(y: u8 = 1));\n    \
                        let t: HTTPServer = node!(x: node!(y: u8 = 1));\n    let p: Pos = node!(x: node!(y: u8 = 1));\n    \
                        let q: pos = node!(z: u8 = 1);\n    let o: own = node!(x: node!(y: u8 = 1));\n}\n";
    assert_eq!(
        errors_of(source),
        [
            "`http_server` is defined twice in this module: as the module of the types nested in `HttpServer` at \
             src/a.rs:4:25 and as the module of the types nested in `HTTPServer` at src/a.rs:5:25; name one apart",
            "`pos` is defined twice in this module: as the module of the types nested in `Pos` at src/a.rs:6:18 \
             and as the type of the sub-graph at src/a.rs:7:18; name one apart",
            "`own` is defined twice in this module: as the type of the sub-graph at src/a.rs:8:18 and as the \
             module of the types nested in `own` at src/a.rs:8:18; name one apart",
        ]
    );
    let defined: String = expanded_at(source, 0).to_string();
    assert!(defined.contains("struct HttpServer") && defined.contains("struct Pos"), "{defined}");
    assert!(!defined.contains("struct HTTPServer") && !defined.contains("struct pos"), "{defined}");
}

#[test]
fn nested_types_without_a_name_of_their_own_are_refused() {
    let source: &str = "lithia::types!();\n\nfn a() {\n    let p: Pos = node!(a_b: node!(x: u8 = 1), a__b: \
                        node!(x: u8 = 1), _x: node!(y: u8 = 1), x: node!(y: u8 = 1), self_: node!(z: u8 = 1));\n}\n";
    assert_eq!(
        errors_of(source),
        [
            "the sub-graph `self_` of `Pos` at src/a.rs:4:18 has no type of its own: `self_` is `Self` in \
             PascalCase, which Rust reserves; name the field apart",
            "`pos::AB` is defined twice in `Pos` at src/a.rs:4:18: as the type of the sub-graph `a_b` and as the \
             type of the sub-graph `a__b`; name one of the fields apart",
            "`pos::X` is defined twice in `Pos` at src/a.rs:4:18: as the type of the sub-graph `_x` and as the \
             type of the sub-graph `x`; name one of the fields apart",
        ]
    );
    assert!(!expanded_at(source, 0).to_string().contains("struct"));
}

#[test]
fn a_types_items_bring_into_scope_are_refused_with_their_items() {
    let source: &str = "lithia::types!();\n\nfn make<T: Clone>(t: T) {\n    struct Local;\n    let p: Pos = \
                        node!(x: Vec<T> = vec![t], y: Local = Local, z: u32 = 1);\n}\n\nimpl<U> Wrap<U> {\n    fn new() \
                        { let q: Q = node!(|n| -> Self (a: u8) { emit { a: 1 }; todo!() }); }\n}\n";
    let tail: &str = "cannot name: lithia::types!() defines it among its module's items";
    assert_eq!(
        errors_of(source),
        [
            format!("`T` is a parameter of `fn make`, which `Pos` at src/a.rs:5:18 {tail}"),
            format!("`Local` is declared inside `fn make`, which `Pos` at src/a.rs:5:18 {tail}"),
            format!("`Self` is the self type of `impl Wrap<U>`, which `Q` at src/a.rs:9:27 {tail}"),
        ]
    );
    assert!(!expanded_at(source, 0).to_string().contains("struct"));
}

#[test]
fn types_and_visibilities_are_spelled_for_the_types_module_inside_the_site_module() {
    let ty = |src: &str| -> String {
        rebased(syn::parse_str::<Type>(src).expect("a type")).to_token_stream().to_string().replace(' ', "")
    };
    assert_eq!(ty("self::Own"), "super::Own");
    assert_eq!(ty("Vec<super::Label>"), "Vec<super::super::Label>");
    assert_eq!(ty("[u8; self::N]"), "[u8;super::N]");
    assert_eq!(ty("<T as self::Tr>::Item"), "<Tassuper::Tr>::Item");
    assert_eq!(
        (ty("crate::a::B"), ty("::std::string::String"), ty("Label")),
        ("crate::a::B".to_owned(), "::std::string::String".to_owned(), "Label".to_owned())
    );
    let vis = |src: &str| -> String {
        rebased_vis(&syn::parse_str::<Visibility>(src).expect("a visibility")).to_string().replace(' ', "")
    };
    let spelled: Vec<String> =
        ["", "pub", "pub(crate)", "pub(self)", "pub(super)", "pub(in crate::a)", "pub(in super::a)"].map(vis).to_vec();
    let expected: [&str; 7] = [
        "pub(super)",
        "pub",
        "pub(crate)",
        "pub(insuper)",
        "pub(insuper::super)",
        "pub(incrate::a)",
        "pub(insuper::super::a)",
    ];
    assert_eq!(spelled, expected);
}

#[test]
fn a_named_leaf_is_an_alias_of_its_handle_and_of_each_views() {
    let source: &str = "lithia::types!();\n\nfn a(n: SourceHandle<u32>, p: Pos) {\n    \
                        let b: Bar = node!(5u32);\n    let d: Doubled = node!(|n| -> Vec<K> { Vec::new() });\n    \
                        let s: Seen = node!(n.accessor());\n    let u: Unknown = node!(5);\n    \
                        let l: Leafy = node!(p);\n}\n\nfn b() {\n    let p: Pos = node!(x: u8 = 1);\n}\n";
    let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
    let aliases = |name: &str, views: [&str; 4]| -> bool {
        ["", "Accessor", "Setter", "Dto"]
            .iter()
            .zip(views)
            .all(|(suffix, ty): (&&str, &str)| defined.contains(&format!("pubtype{name}{suffix}={ty};")))
    };
    let source_views: [&str; 4] =
        ["::lithia::SourceHandle<u32>", "::lithia::Accessor<u32>", "::lithia::Setter<u32>", "u32"];
    assert!(aliases("Bar", source_views), "{defined}");
    let derived: [&str; 4] =
        ["::lithia::DerivedHandle<Vec<K>>", "::lithia::Accessor<Vec<K>>", "::lithia::Unsettable<Vec<K>>", "Vec<K>"];
    assert!(aliases("Doubled", derived), "{defined}");
    let seen: [&str; 4] = ["::lithia::Accessor<u32>", "::lithia::Accessor<u32>", "::lithia::Unsettable<u32>", "u32"];
    assert!(aliases("Seen", seen), "{defined}");
    // A leaf of a named sub-graph given by name is that type's views.
    assert!(aliases("Leafy", ["Pos", "PosAccessor", "PosSetter", "PosDto"]), "{defined}");
    // A leaf whose value says no type is defined with the stand-in, which its `node!` reports.
    assert!(defined.contains("pubtypeUnknown=::lithia::SourceHandle<::lithia::__private::Untyped>;"), "{defined}");
    assert!(defined.contains("modlithia_types{#[allow(unused_imports)]usesuper::*;"), "{defined}");
    assert!(defined.contains("pubuseself::lithia_types::*;"), "{defined}");
}

#[test]
fn only_a_view_whose_host_node_reads_a_value_of_another_type_than_unit_is_display() {
    let source: &str = "lithia::types!();\n\nfn a(n: SourceHandle<u32>) {\n    let r: Rect = node!(w: u32 = 1);\n    \
                        let t: Till = node!(|n| -> u32 (c: u32) { emit { c: 1 }; 1 });\n    \
                        let u: Unit = node!(|n| -> () (c: u32) { emit { c: 1 }; });\n}\n";
    let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
    // A `Display` that never applies would still conflict with a user's own (spec §4.3).
    let display =
        |name: &str| -> bool { defined.contains(&format!("named_view!{{displayself::lithia_types::{name},")) };
    assert_eq!((display("Rect"), display("Till"), display("Unit")), (false, true, false));
    // It holds where the host-node's handle is `Display`, which a set-only view's never is, nor the values'.
    let views: [bool; 3] = [display("TillAccessor"), display("TillSetter"), display("TillDto")];
    assert_eq!(views, [true, false, false]);
    assert!(defined.contains("{displayself::lithia_types::Till,::lithia::DerivedHandle<u32>}"));
}

#[test]
fn a_field_of_another_modules_named_type_is_held_by_its_path_in_each_view() {
    let source: &str = "lithia::types!();\n\nmod other {\n    lithia::types!();\n    fn e() {\n        \
                        let e: Elsewhere = node!(a: u8 = 1);\n        let l: Level = node!(2u16);\n    }\n}\n\n\
                        fn h(m: other::Elsewhere) {\n    \
                        let h: Holds = node!(pub m: m, s: super::x::Y = y(), l: other::Level = l());\n}\n";
    let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
    // In the types' module a path is written one module up; `other` reaches it through the module's glob.
    for view in ["", "Accessor", "Setter", "Dto"] {
        assert!(defined.contains(&format!("pubm:other::Elsewhere{view},")), "{view} in {defined}");
    }
    assert!(defined.contains("pub(super)l:::lithia::SourceHandle<u16>,"), "{defined}");
    assert!(defined.contains("pub(super)s:::lithia::Accessor<super::super::x::Y>,"), "{defined}");
    // The trait's associated type is bound by the other type's trait.
    assert!(defined.contains("typeM:other::ElsewhereFields;"), "{defined}");
    assert!(defined.contains("typeM=other::ElsewhereSetter;"), "{defined}");
}

/// Each field of the struct `name` among the items of `tokens`, its modules' included, as `vis name: type`.
fn fields_of(tokens: &TokenStream, name: &str) -> Vec<String> {
    /// The fields of the struct of its name, as they are found.
    struct Fields<'a>(&'a str, Vec<String>);

    impl<'ast> Visit<'ast> for Fields<'_> {
        fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
            if item.ident == self.0 {
                for field in &item.fields {
                    let (vis, ident, ty): (&Visibility, &Option<Ident>, &Type) = (&field.vis, &field.ident, &field.ty);
                    self.1.push(quote!(#vis #ident: #ty).to_string().replace(' ', ""));
                }
            }
        }
    }

    let file: syn::File = syn::parse2(tokens.clone()).expect("the types parse");
    let mut fields: Fields<'_> = Fields(name, Vec::new());
    fields.visit_file(&file);
    fields.1
}

#[test]
fn every_view_holds_each_sub_node_as_its_role_takes_it_there() {
    let source: &str = "lithia::types!();\n\nfn a(c: SourceHandle<u8>) {\n    let size: Size = node!(w: 1u8);\n    \
                        let p: Pos = node!(pub x: u32 = 1, pub d: u8 = |x| 2, pub a: c.accessor(), \
                        pub n: node!(w: u16 = 3), pub s: size);\n}\n";
    let expanded: TokenStream = expanded_at(source, 0);
    let table: [(&str, [&str; 4]); 6] = [
        ("pubnode", ["::lithia::NodeOf<Pos>", "::lithia::NodeOf<PosAccessor>", "::lithia::NodeOf<PosSetter>", ""]),
        ("pubx", ["::lithia::SourceHandle<u32>", "::lithia::Accessor<u32>", "::lithia::Setter<u32>", "u32"]),
        ("pubd", ["::lithia::DerivedHandle<u8>", "::lithia::Accessor<u8>", "::lithia::Unsettable<u8>", "u8"]),
        ("puba", ["::lithia::Accessor<u8>", "::lithia::Accessor<u8>", "::lithia::Unsettable<u8>", "u8"]),
        ("pubn", ["__lithia_Pos__N", "__lithia_Pos__NAccessor", "__lithia_Pos__NSetter", "__lithia_Pos__NDto"]),
        ("pubs", ["Size", "SizeAccessor", "SizeSetter", "SizeDto"]),
    ];
    for (at, view) in ["", "Accessor", "Setter", "Dto"].into_iter().enumerate() {
        let held: Vec<String> = table
            .iter()
            .filter(|(_, types): &&(&str, [&str; 4])| !types[at].is_empty())
            .map(|(field, types): &(&str, [&str; 4])| format!("{field}:{}", types[at]))
            .collect();
        // A view of handles holds its nodes in the struct it derefs to.
        let holder: String = if view == "Dto" { "PosDto".to_owned() } else { format!("Pos{view}__lithia_Nodes") };
        assert_eq!(fields_of(&expanded, &holder), held, "{holder}");
        if view != "Dto" {
            assert_eq!(fields_of(&expanded, &format!("Pos{view}")), [format!("pub(super)__lithia_nodes:{holder}")]);
        }
    }
    // A nested type, its views and trait are re-exported.
    let defined: String = expanded.to_string().replace(' ', "");
    for name in ["N", "NAccessor", "NSetter", "NDto", "NFields"] {
        assert!(defined.contains(&format!("pubusesuper::__lithia_Pos__{name}as{name};")), "{name} in {defined}");
    }
}

#[test]
fn the_values_view_holds_only_pub_sub_nodes_and_no_host_nodes_value() {
    let source: &str = "lithia::types!();\n\nfn a(n: SourceHandle<u32>) {\n    \
                        let t: Till = node!(|n| -> u64 (pub c: u32, d: u32) { emit { c: 1, d: 2 }; 1 });\n    \
                        let p: Pos = node!(pub x: u8 = 1, y: u8 = 2, pub(crate) z: u8 = 3, pub(super) v: u8 = 4, \
                        pub(in crate::a) w: u8 = 5, pub(self) u: u8 = 6, pub s: node!(pub h: u8 = 7, i: u8 = 8), \
                        m: node!(pub k: u8 = 9));\n}\n";
    let expanded: TokenStream = expanded_at(source, 0);
    // A host-node's value has no visibility of its own, so only its views of handles hold it, by its handle.
    let till: [&str; 3] = [
        "pubnode:::lithia::NodeOf<Till>",
        "pubc:::lithia::DerivedHandle<u32>",
        "pub(super)d:::lithia::DerivedHandle<u32>",
    ];
    assert_eq!(
        (fields_of(&expanded, "Till__lithia_Nodes"), fields_of(&expanded, "TillDto")),
        (till.map(String::from).to_vec(), vec!["pubc:u32".to_owned()])
    );
    // Whatever is not `pub` is left out, a nested sub-graph with all it holds, whose own values hold its `pub` ones.
    let values: [(&str, Vec<&str>); 3] = [
        ("PosDto", vec!["pubx:u8", "pubs:__lithia_Pos__SDto"]),
        ("__lithia_Pos__SDto", vec!["pubh:u8"]),
        ("__lithia_Pos__MDto", vec!["pubk:u8"]),
    ];
    for (name, held) in values {
        assert_eq!(fields_of(&expanded, name), held, "{name}");
    }
    assert_eq!(fields_of(&expanded, "Pos__lithia_Nodes").len(), 9);
}

#[test]
fn each_view_links_to_the_others_and_has_the_types_trait_of_its_pub_sub_nodes() {
    let source: &str = "lithia::types!();\n\nfn a() {\n    \
                        let p: Pos = node!(pub x: u32 = 1, y: u8 = 2, pub(crate) z: u8 = 3, \
                        pub n: node!(pub w: u16 = 3));\n}\n";
    let defined: String = expanded_at(source, 0).to_string().replace(' ', "");
    let types: &str = "self::lithia_types::";
    for view in ["Pos", "PosAccessor", "PosSetter", "PosDto"] {
        let links: String = format!("{types}Pos,{types}PosAccessor,{types}PosSetter,{types}PosDto}}");
        assert!(defined.contains(&format!("named_view!{{shared{types}{view},\"Pos\"")), "{view}");
        assert!(defined.matches(&links).count() == 4, "{view}");
        assert!(defined.contains(&format!("impl{types}PosFieldsfor{types}{view}{{")), "{view}");
    }
    assert!(defined.contains("pubtraitPosFields:::lithia::Views+::lithia::SubGraphType{"), "{defined}");
    // A getter for each `pub` sub-node only, a nested one's type bound by its own trait.
    assert!(defined.contains("typeX;") && defined.contains("typeN:__lithia_Pos__NFields;"), "{defined}");
    assert!(defined.contains("fnx(&self)->&<SelfasPosFields>::X;"), "{defined}");
    assert!(!defined.contains("typeY") && !defined.contains("typeZ"), "{defined}");
    assert!(defined.contains("typeX=::lithia::Setter<u32>;fnx(&self)->&::lithia::Setter<u32>{&self.x}"), "{defined}");
    assert!(defined.contains("typeN=self::lithia_types::__lithia_Pos__NDto;"), "{defined}");
    assert!(defined.contains("pubtrait__lithia_Pos__NFields:::lithia::Views+::lithia::SubGraphType{"), "{defined}");
}

#[test]
fn pub_sub_nodes_whose_names_make_no_associated_type_or_one_alike_are_refused() {
    let source: &str = "lithia::types!();\n\nfn a() {\n    let p: Pos = node!(pub a_b: u8 = 1, pub a__b: u8 = 2, \
                        pub self_: u8 = 3, _x: u8 = 4, pub x: u8 = 5, \
                        pub n: node!(pub c_d: u8 = 1, pub c__d: u8 = 2));\n}\n";
    assert_eq!(
        errors_of(source),
        [
            "the `pub` sub-node `self_` of `Pos` at src/a.rs:4:18 has no associated type in `PosFields`: `self_` is \
             `Self` in PascalCase, which Rust reserves; name the field apart",
            "`PosFields` takes the associated type `AB` twice in `Pos` at src/a.rs:4:18: for the `pub` sub-nodes \
             `a_b` and `a__b`; name one of the fields apart",
            "`pos::NFields` takes the associated type `CD` twice in `Pos` at src/a.rs:4:18: for the `pub` sub-nodes \
             `c_d` and `c__d`; name one of the fields apart",
        ]
    );
    assert!(!expanded_at(source, 0).to_string().contains("struct"));
}

#[test]
fn a_nested_types_views_and_trait_take_their_names_in_its_module() {
    let source: &str = "lithia::types!();\n\nfn a() {\n    let p: Pos = node!(size: node!(x: u8 = 1), \
                        size_dto: node!(y: u8 = 1), size_fields: node!(z: u8 = 1));\n}\n";
    assert_eq!(
        errors_of(source),
        [
            "`pos::SizeDto` is defined twice in `Pos` at src/a.rs:4:18: as the values of the sub-graph `size` and \
             as the type of the sub-graph `size_dto`; name one of the fields apart",
            "`pos::SizeFields` is defined twice in `Pos` at src/a.rs:4:18: as the trait of the sub-graph `size` and \
             as the type of the sub-graph `size_fields`; name one of the fields apart",
        ]
    );
}

#[test]
fn a_type_nested_under_a_keyword_named_module_is_spelled_with_it_raw() {
    // `Type`'s module is `r#type`, and so is that of the sub-graph `r#type` of `Pos` (spec §4.3).
    let source: &str = "lithia::types!();\n\nfn a() {\n    \
                        let p: Type = node!(size: node!(pub _x: u8 = 1, pub x: u8 = 1), size_dto: node!(y: u8 = 1));\n    \
                        let q: Pos = node!(r#type: node!(a: node!(w: u8 = 1), a_dto: node!(h: u8 = 1)), \
                        type_: node!(b: node!(d: u8 = 1)));\n}\n";
    assert_eq!(
        errors_of(source),
        [
            "`r#type::SizeDto` is defined twice in `Type` at src/a.rs:4:19: as the values of the sub-graph `size` \
             and as the type of the sub-graph `size_dto`; name one of the fields apart",
            "`r#type::SizeFields` takes the associated type `X` twice in `Type` at src/a.rs:4:19: for the `pub` \
             sub-nodes `_x` and `x`; name one of the fields apart",
            "`pos::r#type::ADto` is defined twice in `Pos` at src/a.rs:5:18: as the values of the sub-graph `a` and \
             as the type of the sub-graph `a_dto`; name one of the fields apart",
            "`pos::Type` is defined twice in `Pos` at src/a.rs:5:18: as the type of the sub-graph `type` and as the type \
             of the sub-graph `type_`; name one of the fields apart",
            "`pos::r#type` is defined twice in `Pos` at src/a.rs:5:18: as the module of the types nested in the \
             sub-graph `type` and as the module of the types nested in the sub-graph `type_`; name one of the fields \
             apart",
        ]
    );
}

#[test]
fn attributes_go_on_the_views_they_name_and_the_ecosystems_on_its_view_and_no_alias() {
    let source: &str = "lithia::types!(#[derive(Debug)] #[non_exhaustive], Dto: #[derive(PartialEq, Default)], \
                        Setter: #[doc(hidden)]);\n\nfn a() {\n    \
                        let p: Pos = node!(x: u32 = 1, n: node!(w: u16 = 3, i: node!(v: u8 = 4)));\n    \
                        let b: Bar = node!(5u32);\n}\n";
    let file: std::path::PathBuf =
        std::env::temp_dir().join(format!("lithia-types-attributes-{}.rs", std::process::id()));
    std::fs::write(&file, source).expect("written");
    let found: Vec<lithia_ecosystem::Attribute> = crate::tests::schema_attributes();
    let given: TokenStream = quote! {
        #[derive(Debug)] #[non_exhaustive], Dto: #[derive(PartialEq, Default)], Setter: #[doc(hidden)]
    };
    let expanded: TokenStream = expand(given, Some(&file), 1, 1, &carried::ecosystem(&found));
    let _ = std::fs::remove_file(&file);
    let defined: String = expanded.to_string().replace(' ', "");
    // Each view's structs, nested ones too, carry its attributes after their own, in the order given.
    let (handles, setter, dto): (&str, &str, &str) = (
        "#[allow(dead_code)]#[non_exhaustive]pubstruct",
        "#[allow(dead_code)]#[non_exhaustive]#[doc(hidden)]pubstruct",
        "#[allow(dead_code)]#[derive(Debug)]#[non_exhaustive]#[derive(PartialEq,Default)]\
         #[cfg_attr(feature=\"schema\",derive(::schema::Schema))]pubstruct",
    );
    for name in ["Pos", "__lithia_Pos__N", "__lithia_Pos__N_I"] {
        for (carried, view) in [(handles, ""), (handles, "Accessor"), (setter, "Setter"), (dto, "Dto")] {
            assert!(defined.contains(&format!("{carried}{name}{view}{{")), "{name}{view} in {defined}");
        }
    }
    assert_eq!(defined.matches("derive(PartialEq,Default)").count(), 3, "{defined}");
    assert_eq!(defined.matches("::schema::Schema").count(), 3, "{defined}");
    assert!(defined.contains("pubtypeBar=::lithia::SourceHandle<u32>;"), "{defined}");
    // An alias carries its doc and no attribute given or the ecosystem's.
    assert!(defined.contains("\"]#[allow(dead_code)]pubtypeBarDto=u32;"), "{defined}");
}

#[test]
fn a_visibility_given_goes_on_every_type_trait_module_and_re_export_as_spelled_where_each_stands() {
    let source: &str = "lithia::types!();\nfn a() {\n    let p: Pos = node!(pub x: u32 = 1, pub n: node!(pub w: u16 = 3, \
                        pub i: node!(pub z: u8 = 1)));\n    let c: Count = node!(1u8);\n}\n";
    let sites: FileSites = FileSites::parse_file(source, "src/a.rs").expect("the file parses");
    let given = |input: TokenStream| -> String {
        let (carried, errors): (CarriedAttributes, TokenStream) = carried::given(input);
        assert!(errors.is_empty(), "{errors}");
        of_sites(&sites, &[], 1, 1, &carried).to_string().replace(' ', "")
    };
    let restricted: String = given(quote!(pub(super), #[doc(hidden)]));
    for item in ["structPos{", "structPosDto{", "trait__lithia_Pos__NFields", "typeCount=", "typeCountDto="] {
        assert!(restricted.contains(&format!("pub(insuper::super){item}")), "{item}");
    }
    // A nested type's module stands in the types' module, and its re-exports, and the module nested in it, below.
    assert!(restricted.contains("pub(insuper::super)modpos{"));
    assert!(restricted.contains("pub(insuper::super::super)usesuper::__lithia_Pos__NasN;"));
    assert!(restricted.contains("pub(insuper::super::super)modn{"));
    assert!(restricted.contains("pub(insuper::super::super::super)usesuper::super::__lithia_Pos__N_IasI;"));
    assert!(restricted.contains("pub(super)useself::lithia_types::*;"));
    assert!(!restricted.contains("pubstruct") && !restricted.contains("pubtrait"));
    let crate_wide: String = given(quote!(pub(crate)));
    assert!(crate_wide.contains("pub(crate)structPosAccessor{") && crate_wide.contains("pub(crate)modpos{"));
    assert!(crate_wide.contains("pub(crate)useself::lithia_types::*;"));
    // None given is `pub`, and a field keeps its own visibility.
    let public: String = given(TokenStream::new());
    assert!(public.contains("pubstructPos{") && public.contains("pubuseself::lithia_types::*;"));
}

#[test]
fn a_visibility_takes_a_comma_before_the_attributes_after_it() {
    let refused = |input: TokenStream| -> String { carried::given(input).1.to_string() };
    assert!(refused(quote!(pub(crate) #[doc(hidden)])).contains("takes a comma after its types' visibility"));
    assert!(refused(quote!(pub(crate),)).is_empty() && refused(quote!(pub)).is_empty());
    assert!(refused(quote!(#[doc(hidden)], pub(crate))).contains("takes its types' visibility first"));
}
