// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Sites the naming rule reaches in ways of its own: one named `let` over several calls, a `macro_rules!` body, an
//! `include!`d file, a standalone doctest, CRLF, a byte-order mark, tabs, unicode, and long or keyword names.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use crate::diagnostics::{self, MessageSource};
use crate::site::doctest::{SoughtCall, in_doctest};
use crate::site::include::includer_in;
use crate::site::{FileSites, LocalKind, Mismatch, Naming, NotFound, Position, Site, SiteBinding, included, locate};

/// Where each `needle` in `source` starts, as a macro's span would give it: in characters, past a byte-order mark.
fn positions(source: &str, needle: &str) -> Vec<Position> {
    let source: &str = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut found: Vec<Position> = Vec::new();
    for (index, line) in source.lines().enumerate() {
        let mut from: usize = 0;
        while let Some(offset) = line[from..].find(needle) {
            let byte: usize = from + offset;
            found.push(Position { line: index + 1, column: line[..byte].chars().count() + 1 });
            from = byte + needle.len();
        }
    }
    found
}

/// The site at each `node!` in `source`, in the order they are written.
fn sites(source: &str) -> Vec<Site> {
    let file: FileSites = FileSites::parse(source).expect("parses");
    positions(source, "node!")
        .into_iter()
        .map(|at: Position| file.locate(at.line, at.column).unwrap_or_else(|_: NotFound| panic!("no site at {at:?}")))
        .collect()
}

/// A scratch directory of this process, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let path: PathBuf = std::env::temp_dir().join(format!("lithia-places-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).expect("a scratch directory");
        Scratch(path)
    }

    /// Writes `text` to `name` in the directory and returns its path.
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path: PathBuf = self.0.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("its directory");
        fs::write(&path, text).expect("written");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const BRANCHES: &str = r#"
lithia::types!();

fn pick(c: bool, k: u8) -> Pos {
    let pos: Pos = if c { node!(w: u32 = 1) } else if k > 1 { node!(w: u32 = 2) } else { { node!(w: u32 = 3) } };
    let level: Level = match k { 0 => node!(1u8), _ => { let x: u8 = 2; node!(x as u8) } };
    let other = if c { node!(a: 1u32) } else { node!(a: 2u32) };
    let pos: Pos = node!(w: u32 = 4);
    pos
}
"#;

#[test]
fn one_named_let_over_several_calls_names_them_alike() {
    let found: Vec<Site> = sites(BRANCHES);
    let named: Vec<(String, String, Option<Position>)> =
        found.iter().map(|site: &Site| (site.name(), site.path(), site.shared)).collect();
    let at: Vec<Position> = positions(BRANCHES, "node!");
    let shared = |name: &str, path: &str, head: Option<usize>| -> (String, String, Option<Position>) {
        (name.to_owned(), path.to_owned(), head.map(|head: usize| at[head]))
    };
    assert_eq!(
        named,
        [
            shared("Pos", "pick@pos", None),
            shared("Pos", "pick@pos", Some(0)),
            shared("Pos", "pick@pos", Some(0)),
            shared("Level", "pick@level", None),
            shared("Level", "pick@level", Some(3)),
            // An unannotated `let` names none of its branches, which are named by their ordinals.
            shared("PickNode1", "pick@1", None),
            shared("PickNode2", "pick@2", None),
            // A later `let` of the name is another site, whose name collides.
            shared("Pos", "pick@pos-2", None),
        ]
    );
    let file: FileSites = FileSites::parse(BRANCHES).expect("parses");
    // The branches take one type and nothing of their own; only the later `let` collides, with the first.
    let types: Vec<Position> = file.module_named(&[]).iter().map(|site: &Site| site.position).collect();
    assert_eq!(types, [at[0], at[3]]);
    let rivals: Vec<(Position, crate::site::CollidingSite)> = file
        .module_collisions(&[])
        .iter()
        .map(|collision: &crate::site::Collision| (collision.site, collision.rival))
        .collect();
    assert_eq!(rivals, [(at[7], crate::site::CollidingSite::Site(at[0]))]);
    // A branch's collision is its `let`'s first call's, and so is its type.
    assert_eq!(file.taken(&found[1]), None);
    assert_eq!(file.differs(&found[1]), None);
    assert_eq!(file.differs(&found[4]), None);
}

#[test]
fn the_calls_of_one_named_let_that_differ_name_both_and_the_first_difference() {
    let differs = |left: &str, right: &str| -> String {
        let source: String = format!(
            "lithia::types!();\nfn f(c: bool) {{\n    let p: P = if c {{ node!({left}) }} else {{ node!({right}) }};\n}}\n"
        );
        let file: FileSites = FileSites::parse(&source).expect("parses");
        // A nested `node!` is a call of the file too, so the later branch is the one that shares its `let`.
        let later: &Site = file.sites().iter().find(|site: &&Site| site.shared.is_some()).expect("the later call");
        let message: String = file.differs(later).expect("they differ");
        let head: Position = later.shared.expect("shared");
        let both: String = format!(
            "`P` names the `node!`s at 3:{} and at 3:{}, the values one `let` may take, \
             which make one type, but they differ: ",
            head.column, later.position.column
        );
        let rest: &str = message.strip_prefix(&both).unwrap_or_else(|| panic!("names both: {message}"));
        rest.strip_suffix("; make them alike, or bind them by `let`s that name two types").expect("the fix").to_owned()
    };
    assert_eq!(differs("w: u32 = 1", "w: u64 = 1"), "the field `w` holds `u32` in one and `u64` in the other");
    assert_eq!(differs("w: u32 = 1, h: u32 = 1", "w: u32 = 1"), "only one has the field `h`");
    assert_eq!(differs("w: u32 = 1", "v: u32 = 1"), "one's field `w` stands where the other has `v`");
    assert_eq!(differs("pub w: u32 = 1", "w: u32 = 1"), "the field `w` is `pub` in one and private in the other");
    assert_eq!(
        differs("w: u32 = 1", "w: u32 = |c| 1"),
        "the field `w` holds a source node in one and a derived node in the other"
    );
    assert_eq!(
        differs("s: node!(a: u8 = 1)", "s: node!(a: u16 = 1)"),
        "the field `s.a` holds `u8` in one and `u16` in the other"
    );
    assert_eq!(
        differs("s: node!(a: u8 = 1)", "s: u8 = 1"),
        "the field `s` holds a sub-graph in one and a node in the other"
    );
    assert_eq!(
        differs("|c|: u8 (lo: u8) { 1 }", "|c| (lo: u8) { 1 }"),
        "one's host-node holds `u8` and the other's `()`"
    );
    assert_eq!(differs("|c| (lo: u8) { }", "lo: u8 = 1"), "one has outputs and the other fields");
    assert_eq!(differs("1u8", "w: u8 = 1"), "one makes a node and the other a sub-graph");
    assert_eq!(differs("1u8", "2u16"), "one holds `u8` and the other `u16`");
    assert_eq!(differs("1u8", "|c|: u8 { 1 }"), "one is a source node and the other a derived node");
}

const RETURNED: &str = r#"
lithia::types!();

fn make(c: bool, k: u8) -> Pos {
    let helper = node!(1u32);
    node!(|helper| ());
    if c {
        return node!(w: u32 = 1);
    }
    match k { 0 => node!(w: u32 = 2), _ => { node!(w: u32 = 3) } }
}

fn count() -> Count { node!(0u32) }

fn wrapped() -> Option<Pos> { Some(node!(w: u32 = 4)) }

fn generic() -> SourceHandle<u32> { node!(5u32) }

fn path() -> other::Pos { node!(w: u32 = 6) }

fn own() -> Own {
    let inner = || -> u8 { return node!(7u8); };
    let later = async { return node!(8u8); };
    fn nested() -> Inner { node!(9u8) }
    node!(w: u32 = 10)
}

struct Shop;

impl Shop {
    fn stock(&self) -> Stock { node!(s: u32 = 11) }
    fn level() -> Level { return node!(1u8); }
}

trait Make {
    fn made() -> Made { node!(m: u32 = 12) }
}
"#;

#[test]
fn a_functions_value_is_named_by_its_return_type() {
    let found: Vec<Site> = sites(RETURNED);
    let at: Vec<Position> = positions(RETURNED, "node!");
    let named: Vec<(String, String, Option<Position>)> =
        found.iter().map(|site: &Site| (site.name(), site.path(), site.shared)).collect();
    let site = |name: &str, path: &str, head: Option<usize>| -> (String, String, Option<Position>) {
        (name.to_owned(), path.to_owned(), head.map(|head: usize| at[head]))
    };
    assert_eq!(
        named,
        [
            site("MakeHelper", "make@helper", None),
            site("MakeNode1", "make@1", None),
            // Its `return`s and its tail are one site, `@return`, which takes no ordinal.
            site("Pos", "make@return", None),
            site("Pos", "make@return", Some(2)),
            site("Pos", "make@return", Some(2)),
            site("Count", "count@return", None),
            // A path, a generic and a value wrapped in a call name nothing, as for a `let`.
            site("WrappedNode1", "wrapped@1", None),
            site("GenericNode1", "generic@1", None),
            site("PathNode1", "path@1", None),
            // A closure's and an async block's `return`s are their own, and a nested function names its own value.
            site("OwnNode1", "own@1", None),
            site("OwnNode2", "own@2", None),
            site("Inner", "own::nested@return", None),
            site("Own", "own@return", None),
            site("Stock", "Shop::stock@return", None),
            site("Level", "Shop::level@return", None),
            site("Made", "Make::made@return", None),
        ]
    );
    let returned: Vec<bool> = found.iter().map(|site: &Site| matches!(site.binding, SiteBinding::Returned)).collect();
    assert_eq!(returned.iter().filter(|returned: &&bool| **returned).count(), 9);
    assert_eq!(found[2].namer(), "function's return type");
    assert_eq!(found[0].namer(), "`let`");
    let file: FileSites = FileSites::parse(RETURNED).expect("parses");
    // A named leaf its function returns is typed as a `let`'s, and the shared calls take one type.
    assert_eq!(found[5].inferred.first().and_then(|leaf: &crate::site::Inferred| leaf.ty.as_deref()), Some("u32"));
    let types: Vec<String> = file.module_named(&[]).iter().map(Site::name).collect();
    assert_eq!(types, ["Pos", "Count", "Inner", "Own", "Stock", "Level", "Made"]);
    assert_eq!(file.module_collisions(&[]), []);
    assert_eq!(file.differs(&found[3]), None);
}

#[test]
fn a_functions_values_that_differ_or_share_a_name_with_a_let_are_refused() {
    let source: &str = "lithia::types!();\nfn f(c: bool) -> P {\n    if c { return node!(w: u32 = 1); }\n    \
                        node!(w: u64 = 1)\n}\nfn g(c: bool) -> Q {\n    let q: Q = node!(1u8);\n    \
                        if c { return q; }\n    node!(2u8)\n}\nfn h() -> R { node!(5) }\n";
    let file: FileSites = FileSites::parse(source).expect("parses");
    let at: Vec<Position> = positions(source, "node!");
    let later: Site = file.locate(at[1].line, at[1].column).expect("a site");
    let message: Option<String> = file.differs(&later);
    let expected: String = format!(
        "`P` names the `node!`s at 3:{} and at 4:5, the values one function may return, \
         which make one type, but they differ: the field `w` holds `u32` in one and `u64` in the other; make them \
         alike",
        at[0].column
    );
    assert_eq!(message, Some(expected));
    // A `let` and the function's value that name one type are two sites, the later one's name taken.
    let rivals: Vec<(Position, crate::site::CollidingSite)> = file
        .module_collisions(&[])
        .iter()
        .map(|collision: &crate::site::Collision| (collision.site, collision.rival))
        .collect();
    assert_eq!(rivals, [(at[3], crate::site::CollidingSite::Site(at[2]))]);
    let value: Site = file.locate(at[3].line, at[3].column).expect("a site");
    let taken: Option<crate::site::TakenName> = file.taken(&value);
    assert_eq!(
        taken.map(|taken: crate::site::TakenName| (taken.by, taken.namer)),
        Some((Some("Q".to_owned()), "`let`"))
    );
    assert_eq!(file.namer_at(at[3]), "function's return type");
    // A leaf whose value says no type is told to write its handle as the function's return type.
    let leaf: Site = file.locate(at[4].line, at[4].column).expect("a site");
    let error: Option<String> = leaf.inferred.first().and_then(|leaf: &crate::site::Inferred| leaf.error.clone());
    assert!(error.as_deref().is_some_and(|error: &str| error.starts_with("`5` does not say the type of `R`'s value")));
    let called: FileSites = FileSites::parse("lithia::types!();\nfn h() -> R { node!(make()) }\n").expect("parses");
    let error: Option<String> =
        called.sites()[0].inferred.first().and_then(|leaf: &crate::site::Inferred| leaf.error.clone());
    assert!(error.is_some_and(|error: String| error.ends_with("in place of `R`, as `-> SourceHandle<T>`")));
}

#[test]
fn a_name_its_module_declares_or_imports_says_what_it_is_and_how_to_mend_it() {
    let body: &str = "use other::{Bar, Point as Spot};\ntype Counter = DerivedHandle<u64>;\n\
                      fn make(n: &N) -> Counter { node!(|n| -> u64 { 1 }) }\nfn bar() { let bar: Bar = node!(5u32); }\n\
                      fn spot() -> Spot { node!(a: 1u8) }\n";
    let told = |source: &str| -> Vec<Option<String>> {
        let file: FileSites = FileSites::parse_file(source, "src/a.rs").expect("parses");
        file.sites()
            .iter()
            .filter(|site: &&Site| site.named.is_some())
            .map(|site: &Site| {
                Naming::of(&file, site).named.and_then(|named: crate::site::NamedTypeInfo| {
                    diagnostics::declared_here(&named, MessageSource::Node)
                })
            })
            .collect()
    };
    let alias: &str = "`Counter` is this module's own type alias of `DerivedHandle<u64>`, at src/a.rs:2:6, and the \
                       return type of the function whose value is this `node!` names it: lithia defines the types of \
                       nodes itself, so write the handle in place of `Counter`, as `-> DerivedHandle<u64>`, or remove \
                       the alias";
    let found: Vec<Option<String>> = told(body);
    assert_eq!(
        found[0].as_deref(),
        Some(&*format!("{alias} and add `lithia::types!();` among this module's items, which defines `Counter`"))
    );
    let bar: &str = "`Bar` is a name this module imports, `other::Bar`, at src/a.rs:1:13, and the `let` of this \
                     `node!` names it: lithia defines the types of nodes itself, so write the handle in place of `Bar`, \
                     as `let bar: SourceHandle<u32> = …`, or give the `node!` a name of its own";
    assert_eq!(
        found[1].as_deref().and_then(|told: &str| told.strip_prefix(bar)),
        Some(" and add `lithia::types!();` among this module's items, which defines its type")
    );
    let spot: &str = "`Spot` is a name this module imports, `other::Point as Spot`, at src/a.rs:1:27, and the return \
                      type of the function whose value is this `node!` names it: lithia defines a sub-graph's type only \
                      where its `node!` names it, so make `Spot` by the `node!` that names it and call that";
    assert!(found[2].as_deref().is_some_and(|told: &str| told.starts_with(spot)), "{found:?}");
    // With `types!()` in the module, removing the alias is enough.
    let found: Vec<Option<String>> = told(&format!("lithia::types!();\n{body}"));
    let alias: String = alias.replace("src/a.rs:2:6", "src/a.rs:3:6");
    assert_eq!(found[0].as_deref(), Some(&*format!("{alias}, and `lithia::types!()` defines `Counter`")));
    // A name no item or import of the module takes says nothing here.
    assert_eq!(told("fn f() -> Free { node!(1u8) }\n"), [None]);
}

const FIELDS: &str = r#"
lithia::types!();

fn make(c: bool) {
    let rect = node!(x: node!(5u32), size: node!(w: node!(3u8), h: 4u8), y: node!(|x| *x.get()), z: node!(1u8) + 1);
    node!(|rect| ());
    let p: P = if c { node!(s: node!(w: 1u32)) } else { node!(s: node!(w: 2u32)) };
}

fn named() -> Pos {
    let pos: Pos = node!(pub x: u32 = node!(5u32), pub size: node!(pub w: node!(3u8)));
    pos
}

fn returned() -> Ret { node!(a: node!(1u8)) }
"#;

#[test]
fn a_fields_node_call_is_named_by_its_outer_and_its_field() {
    let found: Vec<Site> = sites(FIELDS);
    let named: Vec<(String, String)> = found.iter().map(|site: &Site| (site.name(), site.path())).collect();
    let expected: Vec<(String, String)> = [
        ("MakeRect", "make@rect"),
        ("MakeRectX", "make@rect.x"),
        ("MakeRectSize", "make@rect.size"),
        ("MakeRectSizeW", "make@rect.size.w"),
        ("MakeRectY", "make@rect.y"),
        // A field's form that is more than its `node!` leaves the call unbound.
        ("MakeNode1", "make@1"),
        // Fields' calls take no ordinal of their item.
        ("MakeNode2", "make@2"),
        ("P", "make@p"),
        ("p::S", "make@p.s"),
        ("P", "make@p"),
        ("p::S", "make@p.s"),
        ("Pos", "named@pos"),
        ("PosX", "named@pos.x"),
        // A sub-graph in a named one is the type nested in it, and its fields' nodes are named by that type.
        ("pos::Size", "named@pos.size"),
        ("pos::SizeW", "named@pos.size.w"),
        ("Ret", "returned@return"),
        ("RetA", "returned@return.a"),
    ]
    .map(|(name, path): (&str, &str)| (name.to_owned(), path.to_owned()))
    .to_vec();
    assert_eq!(named, expected);
    let fields: Vec<bool> = found.iter().map(|site: &Site| matches!(site.binding, SiteBinding::Field { .. })).collect();
    assert_eq!(fields.iter().filter(|field: &&bool| **field).count(), 10);
    // A field's sub-graph is its outer's part and takes no node path of its own, so the branches' do not collide.
    let file: FileSites = FileSites::parse(FIELDS).expect("parses");
    assert_eq!(file.module_collisions(&[]), []);
    let types: Vec<String> = file.module_named(&[]).iter().map(Site::name).collect();
    assert_eq!(types, ["P", "Pos", "Ret"]);
    // A field's call written by lithia's path is one too.
    let written: &str =
        "fn f() { let r = node!(x: lithia::node!(1u8), y: ::lithia::node!(2u8), z: other::node!(3u8)); }";
    let names: Vec<String> = FileSites::parse(written).expect("parses").sites().iter().map(Site::name).collect();
    assert_eq!(names, ["FR", "FRX", "FRY"]);
}

#[test]
fn a_use_in_a_functions_body_is_a_name_its_site_cannot_name() {
    let found: Vec<Site> = sites(
        "fn make() {\n    use time::Seconds;\n    use std::{fmt, collections::HashMap as Map, io::{self}};\n    \
         let t: T = node!(after: Seconds = Seconds(3));\n}\n",
    );
    let locals: Vec<(String, LocalKind, String)> = found[0]
        .locals
        .iter()
        .map(|local: &crate::site::Local| (local.name.clone(), local.kind, local.owner.clone()))
        .collect();
    let import =
        |name: &str| -> (String, LocalKind, String) { (name.to_owned(), LocalKind::Import, "fn make".to_owned()) };
    assert_eq!(locals, [import("Seconds"), import("fmt"), import("Map"), import("io")]);
}

const MACROS: &str = r#"
lithia::types!();

macro_rules! make_pos {
    ($v:expr) => {{
        let pos: Written = node!(pub x: u32 = $v);
        let plain = node!(a: 1u32);
        pos
    }};
    ($t:ident, $v:expr) => {{ let mut p: $t = node!(pub x: u32 = $v); p }};
}

fn f() {
    macro_rules! inner { () => { let c: Counted = node!(1u8); } }
}
"#;

#[test]
fn a_named_let_in_a_macro_rules_body_names_no_site_and_says_where_it_stands() {
    let file: FileSites = FileSites::parse(MACROS).expect("parses");
    assert!(file.sites().is_empty(), "a macro's body holds no site");
    let at: Vec<Position> = positions(MACROS, "node!");
    let named: Vec<Option<(String, String)>> =
        at.iter().map(|at: &Position| file.in_macro(at.line, at.column)).collect();
    let pair = |name: &str, rules: &str| -> Option<(String, String)> { Some((name.to_owned(), rules.to_owned())) };
    assert_eq!(named, [pair("Written", "make_pos"), None, pair("$t", "make_pos"), pair("Counted", "inner")]);
    // Its `node!` is refused with the macro's name, not built unnamed as a call no file has.
    let scratch: Scratch = Scratch::new("macro");
    let path: PathBuf = scratch.write("m.rs", MACROS);
    let refused: Result<Naming, Mismatch> = Naming::of_call(Some(&path), at[0].line, at[0].column, "pub x: u32 = 1");
    assert_eq!(
        refused,
        Err(Mismatch { name: "Written".to_owned(), in_macro: Some("make_pos".to_owned()), returned: false })
    );
    let leaf: Result<Naming, Mismatch> = Naming::of_leaf(Some(&path), at[3].line, at[3].column, "1u8");
    assert_eq!(leaf, Err(Mismatch { name: "Counted".to_owned(), in_macro: Some("inner".to_owned()), returned: false }));
    let unnamed: Result<Naming, Mismatch> = Naming::of_call(Some(&path), at[1].line, at[1].column, "a: 1u32");
    assert_eq!(unnamed, Ok(Naming::fallback(at[1].line, at[1].column)));
}

#[test]
fn a_modules_included_files_are_followed_and_name_their_includer() {
    let scratch: Scratch = Scratch::new("include");
    let main: PathBuf = scratch.write(
        "src/main.rs",
        "mod a {\n    lithia::types!();\n    include!(\"parts/one.rs\");\n    std::include!(\"two.rs\");\n}\n\
         mod b {\n    include!(\"three.rs\");\n}\nfn f() { include!(\"no.rs\"); }\n",
    );
    scratch
        .write("src/parts/one.rs", "fn one() { let o: One = lithia::node!(x: u8 = 1); }\ninclude!(\"deeper.rs\");\n");
    scratch.write("src/parts/deeper.rs", "fn deeper() { let d: Deeper = lithia::node!(x: u8 = 1); }\n");
    scratch.write("src/two.rs", "lithia::types!();\nfn two() { let t: Two = lithia::node!(x: u8 = 1); }\n");
    let three: PathBuf = scratch.write("src/three.rs", "fn three() { let t: Three = lithia::node!(x: u8 = 1); }\n");
    let sites: Arc<FileSites> = crate::site::file_sites(&main).expect("parses");
    // A file with its own `types!()` defines its own types, so only `one.rs` and the file it includes are followed.
    let followed: Vec<String> = included(&main, &sites, &["a".to_owned()])
        .iter()
        .map(|(path, inner): &(PathBuf, Arc<FileSites>)| {
            let named: Vec<String> = inner.module_named(&[]).iter().map(Site::name).collect();
            format!("{} {named:?}", path.file_name().expect("a name").to_string_lossy())
        })
        .collect();
    assert_eq!(followed, ["deeper.rs [\"Deeper\"]", "one.rs [\"One\"]"]);
    assert!(included(&main, &sites, &["b".to_owned()]).iter().all(|(_, inner): &(PathBuf, Arc<FileSites>)| {
        inner.module_named(&[]).iter().all(|site: &Site| site.name() == "Three")
    }));
    // A site of an included file finds the module that includes it, and whether that module calls `types!()`.
    let one: crate::site::Includer = includer_in(&scratch.0, &scratch.0.join("src/parts/one.rs")).expect("included");
    assert_eq!(
        (one.file.file_name().map(|name: &std::ffi::OsStr| name.to_owned()), one.types),
        (Some("main.rs".into()), true)
    );
    assert_eq!(one.position, Position { line: 3, column: 5 });
    let found: crate::site::Includer = includer_in(&scratch.0, &three).expect("included");
    assert!(!found.types);
    assert_eq!(includer_in(&scratch.0, &scratch.0.join("src/no.rs")), None);
}

#[test]
fn an_included_files_includer_is_its_packages_own_module_and_one_without_types_is_named() {
    let scratch: Scratch = Scratch::new("includers");
    let generated: &str = "fn made() { let g: Made = lithia::node!(x: u8 = 1); }\n";
    let included: PathBuf = scratch.write("src/gen.rs", generated);
    scratch.write("src/lib.rs", "mod made {\n    include!(\"gen.rs\");\n}\n");
    // What other crates of the package, another package below it and a target folder include is no module of it.
    let with_types: &str = "lithia::types!();\ninclude!(\"../src/gen.rs\");\n";
    for other in ["tests/x.rs", "examples/x.rs", "benches/x.rs", "member/src/x.rs", "build/out/x.rs"] {
        scratch.write(other, with_types);
    }
    scratch.write("member/Cargo.toml", "[package]\nname = \"member\"\n");
    scratch.write("build/CACHEDIR.TAG", "Signature: 8a477f597d28d172789f06886806bc55\n");
    let found: crate::site::Includer = includer_in(&scratch.0, &included).expect("included");
    assert_eq!(
        (found.place(), found.types, found.beside),
        (format!("{}:2:5", scratch.0.join("src").join("lib.rs").display()), false, None)
    );

    // Of two modules that include one file, the one without `types!()` is named, beside the one with it, so its
    // site's message says which lacks the type; agreeing modules give the first by path.
    let scratch: Scratch = Scratch::new("includers-disagree");
    let included: PathBuf = scratch.write("src/gen.rs", generated);
    scratch.write("src/a.rs", "lithia::types!();\ninclude!(\"gen.rs\");\n");
    scratch.write("src/b.rs", "include!(\"gen.rs\");\n");
    scratch.write("src/c.rs", "include!(\"gen.rs\");\n");
    let found: crate::site::Includer = includer_in(&scratch.0, &included).expect("included");
    let place = |file: &str, line: usize| -> String {
        let path: PathBuf = file.split('/').fold(scratch.0.clone(), |path: PathBuf, part: &str| path.join(part));
        format!("{}:{line}:1", path.display())
    };
    assert_eq!((found.place(), found.types, found.beside), (place("src/b.rs", 1), false, Some(place("src/a.rs", 2))));
}

const DOCUMENTED: &str = r#"//! A crate.

/// Text first.
///
/// ```standalone_crate
/// use lithia::node;
///
/// lithia::types!();
///
/// fn main() {
///     let point: Point = node!(pub x: u32 = 1);
/// }
/// ```
pub fn named() {}

/// Wrapped in `fn main` by rustdoc.
///
/// ```
/// # use lithia::node;
///     let made = node!(a: 1u32);
/// ```
pub fn wrapped() {}
"#;

#[test]
fn a_standalone_doctests_calls_are_found_in_the_doc_comment_its_code_comes_from() {
    let scratch: Scratch = Scratch::new("doctest");
    let path: PathBuf = scratch.write("lib.rs", DOCUMENTED);
    let fence = |nth: usize| -> usize { positions(DOCUMENTED, "```")[nth].line };
    // rustdoc compiles the code after a line of its own, and counts its lines from the fence's line less one.
    let (offset, types, call): (isize, (usize, usize), (usize, usize)) = (fence(0) as isize - 1, (4, 1), (7, 24));
    let (sites, at): (Arc<FileSites>, Position) =
        in_doctest(&path, offset, types.0, types.1, SoughtCall::Types).expect("the types!() call");
    assert_eq!(sites.placement(at.line, at.column), Ok(crate::site::Placement::First));
    let (sites, at): (Arc<FileSites>, Position) =
        in_doctest(&path, offset, call.0, call.1, SoughtCall::Node("pub x: u32 = 1")).expect("the node! call");
    let site: Site = sites.locate(at.line, at.column).expect("a site");
    assert_eq!(
        (site.name(), site.path(), sites.declares_types(&site.module)),
        ("Point".to_owned(), "main@point".to_owned(), true)
    );
    // Wrapped in `fn main`, one line on, and its first line trimmed by rustdoc: found by its line and tokens.
    let offset: isize = fence(2) as isize - 1;
    let (sites, at): (Arc<FileSites>, Position) =
        in_doctest(&path, offset, 3, 12, SoughtCall::Node("a: 1u32")).expect("the wrapped call");
    assert_eq!(sites.locate(at.line, at.column).expect("a site").path(), "main@made");
    assert_eq!(
        in_doctest(&path, offset, 3, 12, SoughtCall::Node("b: 2u32")).map(|_: (Arc<FileSites>, Position)| ()),
        Err(NotFound::NoCall)
    );
    assert_eq!(
        in_doctest(&path, 1, 1, 1, SoughtCall::Types).map(|_: (Arc<FileSites>, Position)| ()),
        Err(NotFound::NoCall)
    );
}

const WRAPPED: &str = r#"//! A crate.

/// A helper named like `main`, which leaves the code wrapped in `fn main`.
///
/// ```
/// fn main_helper() {}
/// let helped = node!(a: 1u32);
/// ```
pub fn helper() {}

/// Call this from fn main, the comment says, and the code is wrapped still:
///
/// ```
/// // call this from fn main
/// let commented = node!(b: 2u32);
/// ```
pub fn commented() {}

/// A block of four backticks holds one of three as its text.
///
/// ````
/// /// ```
/// /// let nothing = 1;
/// /// ```
/// let fenced = node!(c: 3u32);
/// ````
pub fn fenced() {}
"#;

#[test]
fn a_doctest_is_wrapped_unless_it_parses_with_a_main_and_its_block_ends_at_a_fence_as_long() {
    let scratch: Scratch = Scratch::new("wrapped");
    let path: PathBuf = scratch.write("lib.rs", WRAPPED);
    // Each doctest by its opening fence, the line of its call in rustdoc's text, the call's input and its node path.
    let cases: [(usize, usize, &str, &str); 3] =
        [(0, 3, "a: 1u32", "main@helped"), (2, 3, "b: 2u32", "main@commented"), (4, 5, "c: 3u32", "main@fenced")];
    let fences: Vec<Position> = positions(WRAPPED, "```");
    for (fence, line, tokens, path_of) in cases {
        let offset: isize = fences[fence].line as isize - 1;
        let (sites, at): (Arc<FileSites>, Position) =
            in_doctest(&path, offset, line, 1, SoughtCall::Node(tokens)).expect("the wrapped call");
        assert_eq!(sites.locate(at.line, at.column).expect("a site").path(), path_of, "{tokens}");
    }
}

#[test]
fn line_ends_byte_order_marks_tabs_and_unicode_name_alike() {
    let body: &str = "use lithia::node;\n\nlithia::types!();\n\nfn größe_machen() {\n\tlet ñandú = node!(a: 1u32);\n\
                      \tlet größe: Größe = node!(pub höhe: u32 = 1, pub innen: node!(pub ü: u8 = 2));\n}\n\nfn \
                      r#match() { let r#type = node!(a: 1u32); }\n";
    // The nested `node!` is a call of the file too, its field's: the type nested in `Größe`.
    let expected: Vec<(String, String)> = [
        ("GrößeMachenÑandú", "größe_machen@ñandú"),
        ("Größe", "größe_machen@größe"),
        ("größe::Innen", "größe_machen@größe.innen"),
        ("MatchType", "match@type"),
    ]
    .map(|(name, path): (&str, &str)| (name.to_owned(), path.to_owned()))
    .to_vec();
    for (what, source) in [
        ("plain", body.to_owned()),
        ("crlf", body.replace('\n', "\r\n")),
        ("bom", format!("\u{feff}{body}")),
        ("all", format!("\u{feff}{}", body.replace('\n', "\r\n").replace('\t', "\t\t"))),
    ] {
        let found: Vec<(String, String)> =
            sites(&source).iter().map(|site: &Site| (site.name(), site.path())).collect();
        assert_eq!(found, expected, "{what}");
        assert!(FileSites::parse(&source).expect("parses").named_sites(3, 1).is_ok(), "{what}: types!() at 3:1");
    }
    // A call on the first line, after a byte-order mark, is where rustc's span puts it, which leaves the mark out.
    let first: &str = "\u{feff}pub fn first() { let g = lithia::node!(a: 1u32); }\r\n";
    let at: Position = positions(first, "lithia::node!")[0];
    assert_eq!(at.column, 26);
    assert_eq!(locate(first, at.line, at.column).map(|site: Site| site.name()), Ok("FirstG".to_owned()));
}

#[test]
fn long_and_keyword_names_are_spelled_whole() {
    let long: &str = "a_rather_long_binding_name_for_a_sub_graph_in_a_long_impl";
    let source: String = format!(
        "impl Convert<HashMap<String, Vec<(u64, [u8; 32])>>, Box<dyn Fn(&str) -> Option<String> + Send>> for \
         VeryLong<BTreeMap<u128, Vec<Vec<u8>>>> {{\n    fn convert(&self) {{ let {long} = node!(a: 1u32); }}\n}}\n\
         fn keywords() {{ let t: Type = node!(x: node!(y: u8 = 1)); let c: Crate = node!(x: node!(y: u8 = 1)); }}\n"
    );
    let found: Vec<Site> = sites(&source);
    assert_eq!(
        found[0].name(),
        "VeryLongBTreeMapU128VecVecU8ConvertHashMapStringVecTupleU64Array32U8BoxDynFnRefStrOptionStringSendConvert\
         ARatherLongBindingNameForASubGraphInALongImpl"
    );
    assert_eq!(
        found[0].path(),
        format!(
            "<VeryLong<BTreeMap<u128, Vec<Vec<u8>>>> as Convert<HashMap<String, Vec<(u64, [u8; 32])>>, Box<dyn Fn(&str) \
             -> Option<String> + Send>>>::convert@{long}"
        )
    );
    let named: Vec<String> = found.iter().filter_map(|site: &Site| site.named.clone()).collect();
    assert_eq!(named, ["Type", "Crate"]);
    // Their nested types go in modules whose names would be keywords: `r#type` and `crate_`.
    assert_eq!(
        (crate::names::module_name("Type").to_string(), crate::names::module_name("Crate").to_string()),
        ("r#type".to_owned(), "crate_".to_owned())
    );
}
