// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Each rule that names a site, on fixture files: items, bindings, annotations, modules, `cfg`s and the cache.

use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use syn::parse::Parser;

use crate::input::{Form, NodeInput};
use crate::names::pascal;
use crate::site::{
    CollidingSite, Collision, Declaration, FileSites, Inferred, Local, LocalKind, Mismatch, MissingTypesCause,
    NamedTypeInfo, Naming, NotFound, Placement, Position, Site, SiteBinding, TakenName, bytes_read, collisions,
    file_sites, locate, module_sites,
};

/// Where each `needle` in `source` starts, as a macro's span would give it.
fn positions(source: &str, needle: &str) -> Vec<Position> {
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

/// Where the first `needle` in `source` starts.
fn first(source: &str, needle: &str) -> Position {
    positions(source, needle)[0]
}

/// The site at each `node!` in `source`, in the order they are written.
fn sites(source: &str) -> Vec<Site> {
    let site_at = |at: Position| -> Site {
        locate(source, at.line, at.column).unwrap_or_else(|error: NotFound| panic!("no site at {at:?}: {error}"))
    };
    positions(source, "node!").into_iter().map(site_at).collect()
}

/// The name of each site in `source`.
fn names(source: &str) -> Vec<String> {
    sites(source).iter().map(Site::name).collect()
}

/// The names of the sites in the module of the `types!()` call at `at`.
fn module_names(source: &str, at: Position) -> Vec<String> {
    let sites: Vec<Site> = module_sites(source, at.line, at.column).expect("a types!() call");
    sites.iter().map(Site::name).collect()
}

/// Why nothing was found at `at`.
fn not_found(source: &str, at: Position) -> NotFound {
    match locate(source, at.line, at.column) {
        Ok(site) => panic!("a site at {at:?}: {}", site.name()),
        Err(error) => error,
    }
}

#[test]
fn free_fns_consts_and_statics_name_their_sites() {
    let source: &str = r#"
fn make_store() {
    let todos = node!(Vec::<u32>::new());
}

const LIMIT: Limit = Limit(node!(3));

static POOL_SIZE: LazyLock<SourceHandle<u32>> = LazyLock::new(|| node!(8));

fn r#type() {
    let r#loop = node!(1);
}
"#;
    assert_eq!(names(source), ["MakeStoreTodos", "LimitNode1", "PoolSizeNode1", "TypeLoop"]);
    let todos: Site = sites(source).remove(0);
    assert_eq!(todos.item, ["make_store"]);
    assert_eq!(todos.binding, SiteBinding::Let { name: "todos".to_owned(), ordinal: 1 });
    assert_eq!((todos.module.len(), todos.named, todos.cfgs.len()), (0, None, 0));
}

#[test]
fn methods_take_their_impls_self_type_then_trait() {
    let source: &str = r#"
impl Shop {
    fn new() -> Shop {
        let stock = node!(0);
        Shop
    }
    const SHELF: Shelf = Shelf(node!(1));
}

impl Default for Shop {
    fn default() -> Shop {
        let stock = node!(0);
        Shop
    }
}

impl<T: Clone> fmt::Display for Wrapper<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = node!(1);
        Ok(())
    }
}

impl<'a> From<u32> for &'a Shop {
    fn from(n: u32) -> Self {
        let count = node!(n);
        todo!()
    }
}

trait Store {
    fn make() {
        let items = node!(2);
    }
}
"#;
    let expected: [&str; 6] = [
        "ShopNewStock",
        "ShopShelfNode1",
        "ShopDefaultDefaultStock",
        "WrapperTDisplayFmtShown",
        "RefShopFromU32FromCount",
        "StoreMakeItems",
    ];
    assert_eq!(names(source), expected);
    let found: Vec<Site> = sites(source);
    assert_eq!(found[2].item, ["Shop", "Default", "default"]);
    // The node path writes the impl in Rust's syntax, as written.
    assert_eq!(found[4].path(), "<&'a Shop as From<u32>>::from@count");
    assert_eq!(found[1].path(), "Shop::SHELF@1");
}

#[test]
fn nested_fns_join_their_names_and_closures_are_transparent() {
    let source: &str = r#"
fn outer() {
    let a = node!(1);
    fn inner() {
        let b = node!(2);
        fn innermost() {
            let c = node!(3);
        }
    }
    let run = || {
        let d = node!(4);
        let spawned = async move {
            let e = node!(5);
        };
    };
}
"#;
    assert_eq!(names(source), ["OuterA", "OuterInnerB", "OuterInnerInnermostC", "OuterD", "OuterE"]);
}

/// Sites unbound in many ways, a binding repeated, and a second item that counts from 1 again.
const ORDINALS: &str = r#"
fn make() {
    let a = node!(1);
    takes(node!(2));
    let a = node!(3);
    let (x, y) = node!((1, 2));
    let b = node!(4).clone();
    let mut a = node!(5);
    node!(6);
    let ref c = node!(7);
    let _ = node!(8);
}

fn other() {
    node!(9);
    let a = node!(10);
}
"#;

#[test]
fn unbound_sites_and_repeated_bindings_take_ordinals() {
    let expected: [&str; 11] = [
        "MakeA",
        "MakeNode1",
        "MakeA2",
        "MakeNode2",
        "MakeNode3",
        "MakeA3",
        "MakeNode4",
        "MakeNode5",
        "MakeNode6",
        "OtherNode1",
        "OtherA",
    ];
    assert_eq!(names(ORDINALS), expected);
    let found: Vec<Site> = sites(ORDINALS);
    assert_eq!(found[2].binding, SiteBinding::Let { name: "a".to_owned(), ordinal: 2 });
    assert_eq!(found[3].binding, SiteBinding::Unbound(2));
    let paths: Vec<String> = found[..4].iter().map(Site::path).collect();
    assert_eq!(paths, ["make@a", "make@1", "make@a-2", "make@2"]);
}

#[test]
fn only_a_bare_identifier_annotation_names_a_site() {
    let source: &str = r#"
fn make() {
    let pos: Pos = node!(x: 0, y: 1);
    let generic: Pos<u32> = node!(1);
    let pathed: crate::Pos = node!(1);
    let own: Self = node!(1);
    let reference: &Pos = node!(1);
    let inferred: _ = node!(1);
    let (tuple, other): (Pos, Pos) = node!((1, 2));
}
"#;
    let expected: [&str; 7] =
        ["Pos", "MakeGeneric", "MakePathed", "MakeOwn", "MakeReference", "MakeInferred", "MakeNode1"];
    assert_eq!(names(source), expected);
    let found: Vec<Site> = sites(source);
    assert_eq!(found[0].named.as_deref(), Some("Pos"));
    assert!(found[1..].iter().all(|site: &Site| site.named.is_none()));
    assert_eq!(found[0].path(), "make@pos");
}

/// Sites in the file's root, in an inline module, and in one inside that, each module with its `types!()`.
const MODULES: &str = r#"
types!();

fn root() {
    let top = node!(1);
}

mod store {
    lithia::types!();

    fn make() {
        let todos = node!(1);
    }

    mod r#inner {
        types! {}

        fn deep() {
            let leaf = node!(2);
        }
    }
}

fn after() {
    let tail = node!(3);
}
"#;

#[test]
fn inline_modules_make_the_path_and_each_module_has_its_own_sites() {
    let found: Vec<Site> = sites(MODULES);
    let modules: Vec<Vec<String>> = found.iter().map(|site: &Site| site.module.clone()).collect();
    let expected: [Vec<&str>; 4] = [vec![], vec!["store"], vec!["store", "inner"], vec![]];
    assert_eq!(modules, expected);
    // The node path leaves the modules to `module_path!()`, which the expansion puts before it.
    assert_eq!(found[2].path(), "deep@leaf");

    let calls: Vec<Position> = positions(MODULES, "types!");
    assert_eq!(module_names(MODULES, calls[0]), ["RootTop", "AfterTail"]);
    assert_eq!(module_names(MODULES, first(MODULES, "lithia::types!")), ["MakeTodos"]);
    assert_eq!(module_names(MODULES, calls[2]), ["DeepLeaf"]);
    let inside_path: Position = calls[1];
    assert_eq!(module_sites(MODULES, inside_path.line, inside_path.column), Err(NotFound::NoCall));
    let site: Position = first(MODULES, "node!");
    assert_eq!(module_sites(MODULES, site.line, site.column), Err(NotFound::NoCall));
}

/// The `cfg`s of a site, without whitespace.
fn tight_cfgs(site: &Site) -> Vec<String> {
    site.cfgs.iter().map(|cfg: &String| cfg.split_whitespace().collect()).collect()
}

#[test]
fn cfgs_come_from_every_enclosing_module_item_and_let() {
    let source: &str = r#"
#![cfg(feature = "app")]

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    impl Shop {
        #[cfg(debug_assertions)]
        #[inline]
        fn make() {
            #[cfg(feature = "extra")]
            let a = node!(1);
            let b = node!(2);
        }
    }

    mod inner {
        #![cfg(feature = "inner")]
        fn f() {
            let c = node!(3);
        }
    }
}

fn plain() {
    let d = node!(4);
}
"#;
    let found: Vec<Site> = sites(source);
    let cfgs: Vec<Vec<String>> = found.iter().map(tight_cfgs).collect();
    let app: &str = r#"#[cfg(feature="app")]"#;
    let shop: [&str; 4] = [app, "#[cfg(test)]", "#[cfg(unix)]", "#[cfg(debug_assertions)]"];
    assert_eq!(cfgs[0], [&shop[..], &[r#"#[cfg(feature="extra")]"#]].concat());
    assert_eq!(cfgs[1], shop);
    assert_eq!(cfgs[2], [app, "#[cfg(test)]", r#"#[cfg(feature="inner")]"#]);
    assert_eq!(cfgs[3], [app]);
    for cfg in found.iter().flat_map(|site: &Site| &site.cfgs) {
        let attrs: Vec<syn::Attribute> = syn::Attribute::parse_outer.parse_str(cfg).expect("an outer attribute");
        assert!(attrs.len() == 1 && attrs[0].path().is_ident("cfg"), "{cfg}");
    }
}

#[test]
fn a_sites_tokens_parse_again_as_node_input() {
    let source: &str = r#"
fn make() {
    let derived = node!(|n| (pub low: u32, high) { emit { low: 1 } }, { disposed: MASK });
    let fields = node!(pub w: 2, h: u32 = 3);
}
"#;
    let found: Vec<Site> = sites(source);
    let forms: Vec<&str> = found
        .iter()
        .map(|site: &Site| {
            let input: NodeInput = syn::parse_str(&site.tokens).expect("tokens that parse");
            match input.form() {
                Ok(Form::Derived(_)) => "derived",
                Ok(Form::Fields(_)) => "fields",
                _ => "other",
            }
        })
        .collect();
    assert_eq!(forms, ["derived", "fields"]);
}

#[test]
fn a_position_without_a_node_call_is_not_found() {
    let source: &str = r#"
macro_rules! make {
    () => { node!(1) };
}

/// Makes one, `node!(2)`.
fn make() {
    other!(1);
    // node!(3)
    let text = "node!(4)";
    let qualified = lithia::node!(5);
    let rooted = ::lithia::node!(6);
}
"#;
    let calls: Vec<Position> = positions(source, "node!");
    for at in &calls[..4] {
        assert_eq!(not_found(source, *at), NotFound::NoCall, "{at:?}");
    }
    assert_eq!(not_found(source, calls[4]), NotFound::NoCall, "inside a qualified path");
    let qualified: Position = first(source, "lithia::node!");
    assert_eq!(
        locate(source, qualified.line, qualified.column).map(|site: Site| site.name()),
        Ok("MakeQualified".to_owned())
    );
    let rooted: Position = first(source, "::lithia::node!(6)");
    assert_eq!(locate(source, rooted.line, rooted.column).map(|site: Site| site.name()), Ok("MakeRooted".to_owned()));

    let other: Position = first(source, "other!");
    let shifted: [Position; 4] = [
        other,
        Position { line: qualified.line, column: qualified.column + 1 },
        Position { line: qualified.line + 1, column: qualified.column },
        Position { line: 0, column: 0 },
    ];
    for at in shifted {
        assert_eq!(not_found(source, at), NotFound::NoCall, "{at:?}");
    }
    assert!(matches!(locate("fn broken( {", 1, 1), Err(NotFound::Unparsed { .. })));
}

#[test]
fn a_file_syn_cannot_read_says_what_and_where() {
    // A guard pattern, which rustc may read where syn does not: every call of the file falls back (spec §4.3).
    let source: &str = "fn make() {\n    let a = node!(1u32);\n    match a { (b if b > 0) | 0 => {} }\n}\n";
    let found: Result<Site, NotFound> = locate(source, 2, 13);
    let at: Position = Position { line: 3, column: 18 };
    assert_eq!(found, Err(NotFound::Unparsed { message: "expected `,`".to_owned(), at }));
    let shown: String = found.map(|site: Site| site.name()).unwrap_err().to_string();
    assert_eq!(shown, "the file does not parse at 3:18: expected `,`");
}

#[test]
fn names_do_not_change_when_lines_are_inserted_above_or_code_moves() {
    let moved: String = format!(
        "use std::fmt;\n\n// Lines above move every site down.\nfn first() {{}}\n{}",
        ORDINALS.replace("    takes(node!(2));", "    let unrelated = 5;\n\n        takes(node!(2));")
    );
    let before: Vec<Site> = sites(ORDINALS);
    let after: Vec<Site> = sites(&moved);
    assert!(before.iter().zip(&after).all(|(a, b): (&Site, &Site)| a.position != b.position));
    let named = |sites: &[Site]| -> Vec<(String, String)> {
        sites.iter().map(|site: &Site| (site.path(), site.name())).collect()
    };
    assert_eq!(named(&before), named(&after));

    let (make, other): (&str, &str) = ORDINALS.split_at(ORDINALS.find("fn other").expect("fn other"));
    let swapped: String = format!("{other}\n{make}");
    let mut swapped_names: Vec<(String, String)> = named(&sites(&swapped));
    let mut before_names: Vec<(String, String)> = named(&before);
    swapped_names.sort();
    before_names.sort();
    assert_eq!(swapped_names, before_names);
}

#[test]
fn collisions_name_both_places() {
    let source: &str = r#"
types!();

struct Pos;
struct EX;
use other::{Velocity, Gear as Torque};

fn a() {
    let p: Pos = node!(a: 1);
    let v: Velocity = node!(a: 2);
    let s: Speed = node!(a: 3);
    let t: Torque = node!(a: 4);
}

fn b() {
    let s: Speed = node!(a: 5);
}

#[cfg(feature = "x")]
fn c() {
    let x = node!(a: 6);
}

#[cfg(not(feature = "x"))]
fn c() {
    let x = node!(a: 7);
}

#[cfg(test)]
fn d() {
    let q: Pos = node!(a: 8);
}

fn e() {
    let x = node!(|q| (b) { emit { b: 9 } });
}

fn leaves() {
    let n: Pos = node!(1);
    let s: Speed = node!(2);
    let e = node!(3);
    let l: Leaf = node!(4u8);
}

mod inner {
    types!();

    fn b() {
        let s: Speed = node!(a: 10);
    }
}
"#;
    let calls: Vec<Position> = positions(source, "node!");
    let item = |needle: &str| -> CollidingSite { CollidingSite::Item(first(source, needle)) };
    let import = |needle: &str| -> CollidingSite { CollidingSite::Import(first(source, needle)) };
    let collision = |name: &str, site: usize, rival: CollidingSite| -> Collision {
        Collision { name: name.to_owned(), site: calls[site], rival }
    };
    let expected: [Collision; 7] = [
        collision("Pos", 0, item("Pos;")),
        collision("Velocity", 1, import("Velocity,")),
        collision("Torque", 3, import("Torque}")),
        collision("Speed", 4, CollidingSite::Site(calls[2])),
        collision("Pos", 7, item("Pos;")),
        // A leaf its `let` names takes the name as a sub-graph does, but no node path: `e` collides with nothing.
        collision("Pos", 9, item("Pos;")),
        collision("Speed", 10, CollidingSite::Site(calls[2])),
    ];
    let root: Position = first(source, "types!");
    assert_eq!(collisions(source, root.line, root.column), Ok(expected.to_vec()));
    let inner: Position = positions(source, "types!")[1];
    assert_eq!(collisions(source, inner.line, inner.column), Ok(Vec::new()));

    // `types!()` defines a type for each named sub-graph or leaf whose name nothing before it takes.
    let sites: FileSites = FileSites::parse(source).expect("parses");
    let named: Vec<Position> =
        sites.named_sites(root.line, root.column).expect("found").iter().map(|site: &Site| site.position).collect();
    assert_eq!(named, [calls[2], calls[12]]);
    let taken = |at: usize| -> Option<CollidingSite> {
        let site: Site = sites.locate(calls[at].line, calls[at].column).expect("a site");
        sites.taken(&site).map(|taken: TakenName| taken.rival)
    };
    assert_eq!(taken(0), Some(item("Pos;")));
    assert_eq!(taken(4), Some(CollidingSite::Site(calls[2])));
    assert_eq!(taken(2), None);
    assert_eq!(taken(5), None);
    // A `node!` reports what `types!()` does: `taken` agrees with `collisions` at every site.
    for (at, call) in calls.iter().enumerate().take(13) {
        let reported: Option<CollidingSite> =
            expected.iter().find(|collision: &&Collision| collision.site == *call).map(|c: &Collision| c.rival);
        assert_eq!(taken(at), reported, "site {at}");
    }
    assert!(sites.declares_types(&[]) && sites.declares_types(&["inner".to_owned()]));
    assert!(!sites.declares_types(&["other".to_owned()]));
    assert_eq!(sites.declared(root.line, root.column, "EX", &[]), Ok(Some(first(source, "EX;"))));
    assert_eq!(sites.declared(root.line, root.column, "pos", &[]), Ok(None));
}

#[test]
fn a_named_sites_views_and_trait_take_their_names_too() {
    let source: &str = r#"
types!();

struct RectFields;
use other::LeafDto;

fn a() {
    let r: Rect = node!(a: 1);
    let p: Pos = node!(a: 2);
    let d: PosDto = node!(a: 3);
    let l: Leaf = node!(4u8);
    let v: LeafFields = node!(5u8);
    let s: PosSetter = node!(6u8);
}
"#;
    let calls: Vec<Position> = positions(source, "node!");
    let root: Position = first(source, "types!");
    let collision = |name: &str, site: usize, rival: CollidingSite| -> Collision {
        Collision { name: name.to_owned(), site: calls[site], rival }
    };
    // A leaf has no trait, so `LeafFields` is free; a leaf's views take their names as a sub-graph's do.
    let expected: [Collision; 4] = [
        collision("RectFields", 0, CollidingSite::Item(first(source, "RectFields;"))),
        collision("PosDto", 2, CollidingSite::Site(calls[1])),
        collision("LeafDto", 3, CollidingSite::Import(first(source, "LeafDto;"))),
        collision("PosSetter", 5, CollidingSite::Site(calls[1])),
    ];
    assert_eq!(collisions(source, root.line, root.column), Ok(expected.to_vec()));
    let sites: FileSites = FileSites::parse(source).expect("parses");
    let site: Site = sites.locate(calls[2].line, calls[2].column).expect("a site");
    let expected: TakenName = TakenName {
        name: "PosDto".to_owned(),
        rival: CollidingSite::Site(calls[1]),
        by: Some("Pos".to_owned()),
        namer: "`let`",
        declaration: None,
    };
    assert_eq!(sites.taken(&site), Some(expected));
    let names: Vec<String> = site.type_names();
    assert_eq!(names, ["PosDto", "PosDtoAccessor", "PosDtoSetter", "PosDtoDto", "PosDtoFields"]);
    let leaf: Site = sites.locate(calls[3].line, calls[3].column).expect("a site");
    assert_eq!(leaf.type_names(), ["Leaf", "LeafAccessor", "LeafSetter", "LeafDto"]);
}

#[test]
fn sites_inside_other_macros_are_found() {
    let source: &str = r#"
fn make() {
    let list = vec![node!(1), node!(2)];
    println!("{}", node!(3).get());
    tokio::select! {
        value = rx => {
            let picked = node!(4);
        }
    }
    let outer = node!(|a| {
        let inner = node!(|a| a.get());
        inner.get()
    });
    thread_local! {
        static CELL: Cell = Cell::new(node!(5));
    }
}
"#;
    let expected: [&str; 7] =
        ["MakeNode1", "MakeNode2", "MakeNode3", "MakePicked", "MakeOuter", "MakeInner", "MakeCellNode1"];
    assert_eq!(names(source), expected);
}

#[test]
fn file_sites_lists_every_site_in_order() {
    let parsed: FileSites = FileSites::parse(MODULES).expect("a file that parses");
    let found: Vec<Position> = parsed.sites().iter().map(|site: &Site| site.position).collect();
    assert_eq!(found, positions(MODULES, "node!"));
}

#[test]
fn identifiers_become_pascal_case() {
    let cases: [(&str, &str); 8] = [
        ("make_store", "MakeStore"),
        ("POOL_SIZE", "PoolSize"),
        ("Shop", "Shop"),
        ("HTTPServer", "HTTPServer"),
        ("_private", "Private"),
        ("x2", "X2"),
        ("r#type", "Type"),
        ("MAX_2", "Max2"),
    ];
    for (word, expected) in cases {
        assert_eq!(pascal(word), expected, "{word}");
    }
}

/// A scratch directory of this process, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _: std::io::Result<()> = fs::remove_dir_all(&self.0);
    }
}

/// Sets the modification time of the file at `path` to `seconds` after the epoch.
fn touch(path: &PathBuf, seconds: u64) {
    touch_at(path, SystemTime::UNIX_EPOCH + Duration::from_secs(seconds));
}

/// Sets the modification time of the file at `path` to `time`.
fn touch_at(path: &PathBuf, time: SystemTime) {
    let file: File = File::options().write(true).open(path).expect("opened");
    file.set_modified(time).expect("modified");
}

#[test]
fn the_cache_reads_a_file_again_only_where_its_length_or_time_changes_or_its_time_is_recent() {
    let scratch: Scratch = Scratch(std::env::temp_dir().join(format!("lithia-parsing-sites-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).expect("a scratch directory");
    let path: PathBuf = scratch.0.join("cached.rs");
    let name = |sites: &FileSites| -> String { sites.sites()[0].name() };
    // The bytes each call reads, and the sites it finds.
    let read = |path: &PathBuf| -> (usize, Arc<FileSites>) {
        let before: usize = bytes_read();
        let sites: Arc<FileSites> = file_sites(path).expect("read");
        (bytes_read() - before, sites)
    };
    let source = |binding: &str| -> String { format!("fn make() {{\n    let {binding} = node!(1);\n}}\n") };

    // Written long before it is read, the file is read once while its length and time stay.
    fs::write(&path, source("a")).expect("written");
    touch(&path, 1_000_000);
    let (bytes, first): (usize, Arc<FileSites>) = read(&path);
    assert_eq!((bytes, name(&first)), (source("a").len(), "MakeA".to_owned()));
    let (bytes, second): (usize, Arc<FileSites>) = read(&path);
    assert!(Arc::ptr_eq(&first, &second) && bytes == 0, "read twice");

    fs::write(&path, source("b")).expect("written");
    touch(&path, 1_000_001);
    let (_, changed): (usize, Arc<FileSites>) = read(&path);
    assert_eq!(name(&changed), "MakeB", "a new modification time is a change");
    assert!(Arc::ptr_eq(&changed, &read(&path).1));

    fs::write(&path, source("bb")).expect("written");
    touch(&path, 1_000_001);
    assert_eq!(name(&read(&path).1), "MakeBb", "a new length is a change");

    // The same length at the same time long past: no write within the clock's resolution of the read can give it.
    fs::write(&path, source("cc")).expect("written");
    touch(&path, 1_000_001);
    assert_eq!(read(&path).0, 0, "an old time and the same length are taken for no change");

    // A time too close to the read to tell a later write of the same length apart: the file is read and hashed on
    // every call while it is, and parsed again only when its content changes.
    let now: SystemTime = SystemTime::now();
    fs::write(&path, source("d")).expect("written");
    touch_at(&path, now);
    let (_, recent): (usize, Arc<FileSites>) = read(&path);
    assert_eq!(name(&recent), "MakeD");
    let (bytes, again): (usize, Arc<FileSites>) = read(&path);
    assert!(Arc::ptr_eq(&recent, &again) && bytes == source("d").len(), "a recent file is read and hashed again");
    fs::write(&path, source("e")).expect("written");
    touch_at(&path, now);
    assert_eq!(name(&read(&path).1), "MakeE", "new content within the clock's resolution is a change");

    fs::write(&path, "fn broken( {\n").expect("written");
    assert!(matches!(file_sites(&path), Err(NotFound::Unparsed { .. })));
    fs::remove_file(&path).expect("removed");
    assert_eq!(file_sites(&path).map(|_: Arc<FileSites>| ()), Err(NotFound::Unread));
}

#[test]
fn impls_spell_their_generic_arguments() {
    let source: &str = r#"
types!();

impl From<u32> for Shop {
    fn from(n: u32) -> Shop { let stock = node!(a: n); todo!() }
}

impl From<String> for Shop {
    fn from(s: String) -> Shop { let stock = node!(s); todo!() }
}

impl Shop<u32> {
    fn new() { let stock = node!(1); }
}

impl From<Vec<u32>> for Shop {
    fn from(v: Vec<u32>) -> Shop { let stock = node!(v); todo!() }
}

impl<'a, T> Tr for (&'a mut [T], [u8; 4], (), *const T) {
    fn f() { let x = node!(1); }
}

impl Tr for dyn Fn(u32) -> bool + Send + 'static {
    fn f() { let x = node!(1); }
}

impl<I: Iterator<Item = u32>> Tr for Wrap<I, 3, { N }> {
    fn f() { let x = node!(1); }
}

impl Tr for <T as Assoc>::Out {
    fn f() { let x = node!(1); }
}

impl Tr for U<V> {
    fn f() { let x = node!(1); }
}
"#;
    let expected: [&str; 9] = [
        "ShopFromU32FromStock",
        "ShopFromStringFromStock",
        "ShopU32NewStock",
        "ShopFromVecU32FromStock",
        "TupleRefMutSliceTArray4U8UnitConstPtrTTrFX",
        "DynFnU32BoolSendTrFX",
        "WrapI3NTrFX",
        "TAssocOutTrFX",
        "UvTrFX",
    ];
    assert_eq!(names(source), expected);
    let found: Vec<Site> = sites(source);
    // The node path writes the impls in Rust's syntax, as written, which keeps them apart as Rust does.
    assert_eq!(found[0].path(), "<Shop as From<u32>>::from@stock");
    assert_eq!(found[2].path(), "<Shop<u32>>::new@stock");
    assert_eq!(found[8].path(), "<U<V> as Tr>::f@x");
    let root: Position = first(source, "types!");
    assert_eq!(collisions(source, root.line, root.column), Ok(Vec::new()), "impls that coexist name apart");

    // Impls that would conflict still collide: the check is the backstop.
    let twice: String = format!(
        "{source}\nimpl From<u32> for Shop {{ fn from(n: u32) -> Shop {{ let stock = node!(a: n); todo!() }} }}\n"
    );
    let calls: Vec<Position> = positions(&twice, "node!");
    let found: Vec<Collision> = collisions(&twice, root.line, root.column).expect("a types!() call");
    let expected: Collision = Collision {
        name: "<Shop as From<u32>>::from@stock".to_owned(),
        site: calls[9],
        rival: CollidingSite::Path(calls[0]),
    };
    assert_eq!(found, [expected]);
}

#[test]
fn reading_a_file_releases_the_lexers_spans() {
    let at = |text: &str| -> String {
        let tokens: proc_macro2::TokenStream = text.parse().expect("tokens");
        format!("{:?}", tokens.into_iter().next().expect("a token").span())
    };
    let first: FileSites = FileSites::parse(MODULES).expect("a file that parses");
    // Lexed after the file, `x` starts where the first text lexed on this thread would.
    let after_first: String = at("x");
    let second: FileSites = FileSites::parse(MODULES).expect("a file that parses");
    assert_eq!(at("x"), after_first);
    assert_eq!(after_first, "bytes(1..2)");
    let positions = |sites: &FileSites| -> Vec<(Position, String)> {
        sites.sites().iter().map(|site: &Site| (site.position, site.name())).collect()
    };
    assert_eq!(positions(&first), positions(&second));
    assert_eq!(first.sites().len(), 4);
}

#[test]
fn a_call_is_named_by_its_site_or_falls_back() {
    let scratch: Scratch = Scratch(std::env::temp_dir().join(format!("lithia-parsing-naming-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).expect("a scratch directory");
    let path: PathBuf = scratch.0.join("named.rs");
    let source: &str = "mod store {\n    fn make() {\n        let pos = node!(x: 0, y: 1);\n    }\n}\n";
    fs::write(&path, source).expect("written");
    let at: Position = first(source, "node!");
    let named: Naming = Naming::of_call(Some(&path), at.line, at.column, "x : 0 , y : 1").expect("unnamed");
    assert_eq!(named, Naming { name: "MakePos".to_owned(), path: "make@pos".to_owned(), named: None });

    // Lines inserted above move the call, not its name or node path.
    let moved: String = format!("// one\n// two\n\nfn before() {{}}\n{source}");
    fs::write(&path, &moved).expect("written");
    touch(&path, 2_000_000);
    let moved_at: Position = first(&moved, "node!");
    assert_ne!(moved_at, at);
    assert_eq!(Naming::of_call(Some(&path), moved_at.line, moved_at.column, "x: 0, y: 1"), Ok(named));

    // Tokens that differ, a position without a call, an unread file and no file at all fall back.
    let fallback: Naming = Naming::fallback(moved_at.line, moved_at.column);
    assert_eq!(fallback, Naming { name: "NodeL7C19".to_owned(), path: "@L7C19".to_owned(), named: None });
    assert_eq!(Naming::of_call(Some(&path), moved_at.line, moved_at.column, "x: 0, y: 2"), Ok(fallback.clone()));
    assert_eq!(Naming::of_call(Some(&path), 1, 1, "x: 0, y: 1"), Ok(Naming::fallback(1, 1)));
    assert_eq!(Naming::of_call(Some(&scratch.0.join("absent.rs")), 3, 9, "1"), Ok(Naming::fallback(3, 9)));
    assert_eq!(Naming::of_call(None, moved_at.line, moved_at.column, "x: 0, y: 1"), Ok(fallback));
}

#[test]
fn a_named_site_knows_whether_its_module_defines_its_type() {
    let scratch: Scratch = Scratch(std::env::temp_dir().join(format!("lithia-parsing-named-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).expect("a scratch directory");
    let path: PathBuf = scratch.0.join("named.rs");
    let source: &str = r#"
lithia::types!();

struct Taken;

fn make() {
    let pos: Pos = node!(x: u32 = 0);
    let again: Pos = node!(y: u32 = 1);
    let item: Taken = node!(z: u32 = 2);
}

mod bare {
    fn make() {
        let pos: Pos = node!(x: u32 = 0);
    }
}
"#;
    fs::write(&path, source).expect("written");
    let calls: Vec<Position> = positions(source, "node!");
    // What the fields hold is tested apart.
    let named = |at: usize, tokens: &str| -> Option<NamedTypeInfo> {
        let naming: Naming =
            Naming::of_call(Some(&path), calls[at].line, calls[at].column, tokens).expect("tokens alike");
        naming.named.map(|named: NamedTypeInfo| NamedTypeInfo { fields: Vec::new(), ..named })
    };
    let expect = |name: &str,
                  bound: &str,
                  declared: bool,
                  taken: Option<(CollidingSite, Option<&str>)>|
     -> Option<NamedTypeInfo> {
        let taken: Option<TakenName> = taken.map(|(rival, by): (CollidingSite, Option<&str>)| TakenName {
            name: name.to_owned(),
            rival,
            by: by.map(str::to_owned),
            namer: "`let`",
            declaration: matches!(rival, CollidingSite::Item(_)).then_some(Declaration::Item("struct")),
        });
        Some(NamedTypeInfo {
            name: name.to_owned(),
            file: crate::diagnostics::shown_file(&path),
            declared,
            missing: MissingTypesCause::Module,
            taken,
            fields: Vec::new(),
            differs: None,
            namer: "`let`",
            bound: Some(bound.to_owned()),
            handle: None,
        })
    };
    assert_eq!(named(0, "x: u32 = 0"), expect("Pos", "pos", true, None));
    assert_eq!(
        named(1, "y: u32 = 1"),
        expect("Pos", "again", true, Some((CollidingSite::Site(calls[0]), Some("Pos"))))
    );
    let item: Option<(CollidingSite, Option<&str>)> = Some((CollidingSite::Item(first(source, "Taken;")), None));
    assert_eq!(named(2, "z: u32 = 2"), expect("Taken", "item", true, item));
    assert_eq!(named(3, "x: u32 = 0"), expect("Pos", "pos", false, None));
    // A named site whose tokens differ is refused rather than built unnamed, which its `let` would refuse.
    let differ: Result<Naming, Mismatch> = Naming::of_call(Some(&path), calls[0].line, calls[0].column, "x: u32 = 9");
    assert_eq!(differ, Err(Mismatch { name: "Pos".to_owned(), in_macro: None, returned: false }));
    let found: Vec<Site> = sites("fn f() { let a = node!(1); let b = node!(x: 1); let c = node!(|a| (o) { }); }");
    let graphs: Vec<bool> = found.iter().map(|site: &Site| site.sub_graph).collect();
    assert_eq!(graphs, [false, true, true]);
}

#[test]
fn a_leaf_is_named_by_its_site_and_typed_only_where_its_let_names_it() {
    let scratch: Scratch = Scratch(std::env::temp_dir().join(format!("lithia-parsing-leaf-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).expect("a scratch directory");
    let path: PathBuf = scratch.0.join("leaf.rs");
    let source: &str = "lithia::types!();\n\nfn make() {\n    let a: Bar = node!(5u32);\n    let b = node!(6u32);\n    node!(7u8);\n}\n";
    fs::write(&path, source).expect("written");
    let calls: Vec<Position> = positions(source, "node!");
    let leaf = |at: usize, tokens: &str| -> Naming {
        Naming::of_leaf(Some(&path), calls[at].line, calls[at].column, tokens).expect("no macro writes it")
    };
    let bar: Naming = leaf(0, "5u32");
    assert_eq!((bar.name.as_str(), bar.path.as_str()), ("Bar", "make@a"));
    let named: NamedTypeInfo = bar.named.expect("named");
    assert_eq!((named.name.as_str(), named.declared, named.taken), ("Bar", true, None));
    let fields: Vec<(usize, Option<String>)> =
        named.fields.iter().map(|leaf: &Inferred| (leaf.path.len(), leaf.ty.clone())).collect();
    assert_eq!(fields, [(0, Some("u32".to_owned()))]);
    // An unnamed leaf is named as a sub-graph would be, by its binding or its ordinal, and has no type.
    let name = |naming: Naming| -> (String, String, bool) { (naming.name, naming.path, naming.named.is_some()) };
    assert_eq!(name(leaf(1, "6u32")), ("MakeB".to_owned(), "make@b".to_owned(), false));
    assert_eq!(name(leaf(2, "7u8")), ("MakeNode1".to_owned(), "make@1".to_owned(), false));
    // Tokens that differ and no file fall back as any call does.
    assert_eq!(leaf(0, "7u32"), Naming::fallback(calls[0].line, calls[0].column));
    assert_eq!(
        Naming::of_leaf(None, calls[0].line, calls[0].column, "5u32"),
        Ok(Naming::fallback(calls[0].line, calls[0].column))
    );
}

#[test]
fn only_a_predicate_and_its_negation_keep_two_places_apart() {
    let source: &str = r#"
types!();

fn make() {
    #[cfg(unix)]
    let a = node!(x: 1);
    #[cfg(not( unix ))]
    let a = node!(x: 2);
    let a = node!(x: 3);
    #[cfg(unix)]
    let b = node!(x: 4);
    #[cfg(test)]
    let b = node!(x: 5);
    #[cfg(not(unix))]
    takes(node!(x: 6));
    #[cfg(unix)]
    takes(node!(x: 7));
}

#[cfg(unix)]
fn c() {
    let p: Pos = node!(x: 8);
}

#[cfg(test)]
fn d() {
    let q: Pos = node!(x: 9);
}
"#;
    // Alternatives under `cfg(unix)` and `cfg(not(unix))` take one ordinal, so a name is the same on
    // every platform; a site built with both takes the next.
    let paths: Vec<String> = sites(source).iter().map(Site::path).collect();
    let expected: [&str; 9] = ["make@a", "make@a", "make@a-2", "make@b", "make@b-2", "make@1", "make@1", "c@p", "d@q"];
    assert_eq!(paths, expected);
    // `cfg(unix)` and `cfg(test)` are no alternatives: both may be built, and then `Pos` names two sub-graphs.
    let calls: Vec<Position> = positions(source, "node!");
    let root: Position = first(source, "types!");
    let expected: Collision =
        Collision { name: "Pos".to_owned(), site: calls[8], rival: CollidingSite::Site(calls[7]) };
    assert_eq!(collisions(source, root.line, root.column), Ok(vec![expected]));
}

#[test]
fn unnamed_sites_collide_by_node_path_and_named_ones_by_name() {
    let source: &str = r#"
types!();

fn make_store() { let todos = node!(a: 1); }
fn make() { let store_todos = node!(a: 2); }
fn f() { let todos = node!(a: 3); let todos = node!(a: 4); let todos2 = node!(a: 5); }
fn g() { takes(node!(a: 6)); let node1 = node!(a: 7); }
trait T { fn f() { let x = node!(a: 8); } }
fn t_f() { let x = node!(a: 9); }
"#;
    // Each pair joins to one PascalCase name, where Rust would keep their items apart; their node paths differ.
    let found: Vec<Site> = sites(source);
    let names: Vec<String> = found.iter().map(Site::name).collect();
    let pairs: [(usize, usize); 4] = [(0, 1), (3, 4), (5, 6), (7, 8)];
    for (a, b) in pairs {
        assert_eq!(names[a], names[b]);
        assert_ne!(found[a].path(), found[b].path());
    }
    let root: Position = first(source, "types!");
    assert_eq!(collisions(source, root.line, root.column), Ok(Vec::new()));
}

#[test]
fn a_types_call_stands_once_among_its_modules_items() {
    let source: &str = r#"
lithia::types!();

mod a {
    types!();
    fn f() {}
    types!();
}

mod b {
    fn g() {
        types!();
    }
    impl X {
        types!();
    }
}
"#;
    let calls: Vec<Position> = positions(source, "types!");
    let sites: FileSites = FileSites::parse(source).expect("parses");
    let placement = |at: usize| -> Placement { sites.placement(calls[at].line, calls[at].column).expect("a call") };
    let root: Position = first(source, "lithia::types!");
    assert_eq!(sites.placement(root.line, root.column), Ok(Placement::First));
    assert_eq!((placement(1), placement(2)), (Placement::First, Placement::Again(calls[1])));
    assert_eq!((placement(3), placement(4)), (Placement::InItem, Placement::InItem));
    // A call inside an item defines nothing, so its module has no types of its own.
    assert!(sites.declares_types(&["a".to_owned()]));
    assert!(!sites.declares_types(&["b".to_owned()]));
}

#[test]
fn only_lithias_paths_call_its_macros() {
    let source: &str = r#"
types!();

fn make() {
    let other: Pos = my::node!(a: 1);
    let rooted: Pos = ::node!(a: 2);
    let deep: Pos = lithia::inner::node!(a: 3);
    let plain: Pos = node!(a: 4);
}

mod m {
    my::types!();
}
"#;
    let found: Vec<Site> = FileSites::parse(source).expect("parses").sites().to_vec();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].named.as_deref(), Some("Pos"));
    let calls: Vec<Position> = positions(source, "types!");
    assert_eq!(module_sites(source, calls[1].line, calls[1].column), Err(NotFound::NoCall));
}

#[test]
fn a_site_knows_the_names_its_items_bring_into_scope() {
    let source: &str = r#"
fn make<T: Clone, 'a, const N: usize>() {
    struct Local;
    let p: P = node!(x: u32 = 1);
}

impl<U> Wrap<U> {
    fn new<V>() { let q: Q = node!(x: u32 = 1); }
}

impl From<u32> for Shop {
    fn from(n: u32) -> Self { let r: R = node!(x: u32 = n); todo!() }
}

trait Tr<W> {
    fn f() { let s: S = node!(x: u32 = 1); }
}

fn plain() {
    let t: T = node!(x: u32 = 1);
    { struct Later; }
    mod inner {
        fn g() { let u: U = node!(x: u32 = 1); }
    }
}
"#;
    let found: Vec<Site> = sites(source);
    let locals = |at: usize| -> Vec<(String, LocalKind, String)> {
        found[at].locals.iter().map(|local: &Local| (local.name.clone(), local.kind, local.owner.clone())).collect()
    };
    let local = |name: &str, kind: LocalKind, owner: &str| -> (String, LocalKind, String) {
        (name.to_owned(), kind, owner.to_owned())
    };
    use LocalKind::{Item, Parameter, SelfType};
    assert_eq!(
        locals(0),
        [
            local("T", Parameter, "fn make"),
            local("'a", Parameter, "fn make"),
            local("N", Parameter, "fn make"),
            local("Local", Item, "fn make")
        ]
    );
    assert_eq!(
        locals(1),
        [
            local("U", Parameter, "impl Wrap<U>"),
            local("Self", SelfType, "impl Wrap<U>"),
            local("V", Parameter, "fn new")
        ]
    );
    assert_eq!(locals(2), [local("Self", SelfType, "impl From<u32> for Shop")]);
    assert_eq!(locals(3), [local("W", Parameter, "trait Tr"), local("Self", SelfType, "trait Tr")]);
    // A type declared after the site is in scope too; an inline module's items see none of it.
    assert_eq!(locals(4), [local("Later", Item, "fn plain")]);
    assert_eq!(locals(5), []);
}

#[test]
fn a_call_is_taken_as_written_however_its_tokens_print() {
    let site: Site = sites(
        "fn f() {\n    let p = node!(|n| {\n        /// it's here\n        fn g() {}\n        self.z\n    });\n}\n",
    )
    .remove(0);
    // rustc prints a doc comment as written, which the file's reading holds as `#[doc = "…"]`, maybe
    // with `'` escaped; a body around the call renames `self` to `__self`.
    assert!(site.written_as("| n | {\n    /// it's here\n    fn g() {} __self.z\n}"), "{}", site.tokens);
    assert!(site.written_as(r#"|n| { #[doc = " it\'s here"] fn g() {} self.z }"#));
    assert!(site.written_as(r#"|n| { #[doc = " it's here"] fn g() {} self.z }"#));
    assert!(!site.written_as("|n| {\n    /// it's there\n    fn g() {} self.z\n}"));
    assert!(!site.written_as("|n| {\n    /// it's here\n    fn g() {} my__self.z\n}"));
}
