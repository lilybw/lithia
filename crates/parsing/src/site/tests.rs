// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Each rule that names a site, on fixture files: items, bindings, annotations, modules, `cfg`s and the cache.

use std::fs::{self, File};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use syn::parse::Parser;

use super::naming::pascal;
use crate::{
    Binding, Collision, FileSites, Form, Named, Naming, NodeInput, NotFound, Position, Rival, Site, collisions,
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

static POOL_SIZE: LazyLock<SourceNode<u32>> = LazyLock::new(|| node!(8));

fn r#type() {
    let r#loop = node!(1);
}
"#;
    assert_eq!(names(source), ["MakeStoreTodos", "LimitNode1", "PoolSizeNode1", "TypeLoop"]);
    let todos: Site = sites(source).remove(0);
    assert_eq!(todos.item, ["make_store"]);
    assert_eq!(todos.binding, Binding::Let { name: "todos".to_owned(), ordinal: 1 });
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
    assert_eq!(found[4].url(), "RefShop/FromU32/from/count");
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
    assert_eq!(found[2].binding, Binding::Let { name: "a".to_owned(), ordinal: 2 });
    assert_eq!(found[3].binding, Binding::Unbound(2));
    let urls: Vec<String> = found[..4].iter().map(Site::url).collect();
    assert_eq!(urls, ["make/a", "make/node-1", "make/a-2", "make/node-2"]);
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
    assert_eq!(found[0].url(), "make/pos");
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
    // The route leaves the modules to `module_path!()`, which the expansion puts before it.
    assert_eq!(found[2].url(), "deep/leaf");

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
    assert_eq!(locate("fn broken( {", 1, 1), Err(NotFound::Unparsed));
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
        sites.iter().map(|site: &Site| (site.url(), site.name())).collect()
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
}

mod inner {
    types!();

    fn b() {
        let s: Speed = node!(a: 10);
    }
}
"#;
    let calls: Vec<Position> = positions(source, "node!");
    let item = |needle: &str| -> Rival { Rival::Item(first(source, needle)) };
    let collision = |name: &str, site: usize, rival: Rival| -> Collision {
        Collision { name: name.to_owned(), site: calls[site], rival }
    };
    let expected: [Collision; 5] = [
        collision("Pos", 0, item("Pos;")),
        collision("Velocity", 1, item("Velocity,")),
        collision("Torque", 3, item("Torque}")),
        collision("Speed", 4, Rival::Site(calls[2])),
        collision("Pos", 7, Rival::Site(calls[0])),
    ];
    // A leaf takes no name, and its annotation names a type declared elsewhere: none of `leaves` collides.
    let root: Position = first(source, "types!");
    assert_eq!(collisions(source, root.line, root.column), Ok(expected.to_vec()));
    let inner: Position = positions(source, "types!")[1];
    assert_eq!(collisions(source, inner.line, inner.column), Ok(Vec::new()));

    // `types!()` defines a type for each named sub-graph whose name nothing before it takes.
    let sites: FileSites = FileSites::parse(source).expect("parses");
    let named: Vec<Position> =
        sites.named_sites(root.line, root.column).expect("found").iter().map(|site: &Site| site.position).collect();
    assert_eq!(named, [calls[2]]);
    let taken =
        |at: usize| -> Option<Rival> { sites.taken(&sites.locate(calls[at].line, calls[at].column).expect("a site")) };
    assert_eq!(taken(0), Some(item("Pos;")));
    assert_eq!(taken(4), Some(Rival::Site(calls[2])));
    assert_eq!(taken(2), None);
    assert_eq!(taken(5), None);
    assert!(sites.declares_types(&[]) && sites.declares_types(&["inner".to_owned()]));
    assert!(!sites.declares_types(&["other".to_owned()]));
    assert_eq!(sites.declared(root.line, root.column, "EX", &[]), Ok(Some(first(source, "EX;"))));
    assert_eq!(sites.declared(root.line, root.column, "pos", &[]), Ok(None));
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
    let file: File = File::options().write(true).open(path).expect("opened");
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)).expect("modified");
}

#[test]
fn the_cache_reads_a_file_once_per_change() {
    let scratch: Scratch = Scratch(std::env::temp_dir().join(format!("lithia-parsing-sites-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).expect("a scratch directory");
    let path: PathBuf = scratch.0.join("cached.rs");
    let name = |sites: &FileSites| -> String { sites.locate(2, 13).expect("the site").name() };

    fs::write(&path, "fn make() {\n    let a = node!(1);\n}\n").expect("written");
    let first: Arc<FileSites> = file_sites(&path).expect("read");
    let second: Arc<FileSites> = file_sites(&path).expect("read");
    assert!(Arc::ptr_eq(&first, &second), "read twice");
    assert_eq!(name(&first), "MakeA");

    fs::write(&path, "fn make() {\n    let b = node!(1);\n}\n").expect("written");
    touch(&path, 1_000_000);
    let changed: Arc<FileSites> = file_sites(&path).expect("read");
    assert!(!Arc::ptr_eq(&first, &changed), "a new modification time is a change");
    assert_eq!(name(&changed), "MakeB");
    assert!(Arc::ptr_eq(&changed, &file_sites(&path).expect("read")));

    fs::write(&path, "fn makes() {\n    let b = node!(1);\n}\n").expect("written");
    touch(&path, 1_000_000);
    assert_eq!(name(&file_sites(&path).expect("read")), "MakesB", "a new length is a change");

    fs::write(&path, "fn broken( {\n").expect("written");
    assert_eq!(file_sites(&path).map(|_: Arc<FileSites>| ()), Err(NotFound::Unparsed));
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
    assert_eq!(found[0].url(), "Shop/FromU32/from/stock");
    assert_eq!(found[2].url(), "ShopU32/new/stock");
    // All-capital spellings are made PascalCase once, so the URL shows what the name does.
    assert_eq!(found[8].url(), "Uv/Tr/f/x");
    let root: Position = first(source, "types!");
    assert_eq!(collisions(source, root.line, root.column), Ok(Vec::new()), "impls that coexist name apart");

    // Impls that would conflict still collide: the check is the backstop.
    let twice: String = format!(
        "{source}\nimpl From<u32> for Shop {{ fn from(n: u32) -> Shop {{ let stock = node!(a: n); todo!() }} }}\n"
    );
    let calls: Vec<Position> = positions(&twice, "node!");
    let found: Vec<Collision> = collisions(&twice, root.line, root.column).expect("a types!() call");
    let expected: Collision =
        Collision { name: "ShopFromU32FromStock".to_owned(), site: calls[9], rival: Rival::Site(calls[0]) };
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
    let named: Naming = Naming::of_call(Some(&path), at.line, at.column, "x : 0 , y : 1");
    assert_eq!(named, Naming { name: "MakePos".to_owned(), route: "make/pos".to_owned(), named: None });

    // Lines inserted above move the call, not its name or route.
    let moved: String = format!("// one\n// two\n\nfn before() {{}}\n{source}");
    fs::write(&path, &moved).expect("written");
    touch(&path, 2_000_000);
    let moved_at: Position = first(&moved, "node!");
    assert_ne!(moved_at, at);
    assert_eq!(Naming::of_call(Some(&path), moved_at.line, moved_at.column, "x: 0, y: 1"), named);

    // Tokens that differ, a position without a call, an unread file and no file at all fall back.
    let fallback: Naming = Naming::fallback(moved_at.line, moved_at.column);
    assert_eq!(fallback, Naming { name: "NodeL7C19".to_owned(), route: "_/NodeL7C19".to_owned(), named: None });
    assert_eq!(Naming::of_call(Some(&path), moved_at.line, moved_at.column, "x: 0, y: 2"), fallback);
    assert_eq!(Naming::of_call(Some(&path), 1, 1, "x: 0, y: 1"), Naming::fallback(1, 1));
    assert_eq!(Naming::of_call(Some(&scratch.0.join("absent.rs")), 3, 9, "1"), Naming::fallback(3, 9));
    assert_eq!(Naming::of_call(None, moved_at.line, moved_at.column, "x: 0, y: 1"), fallback);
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
    let named = |at: usize, tokens: &str| -> Option<Named> {
        Naming::of_call(Some(&path), calls[at].line, calls[at].column, tokens).named
    };
    let expect = |name: &str, declared: bool, taken: Option<Rival>| -> Option<Named> {
        Some(Named { name: name.to_owned(), declared, taken })
    };
    assert_eq!(named(0, "x: u32 = 0"), expect("Pos", true, None));
    assert_eq!(named(1, "y: u32 = 1"), expect("Pos", true, Some(Rival::Site(calls[0]))));
    assert_eq!(named(2, "z: u32 = 2"), expect("Taken", true, Some(Rival::Item(first(source, "Taken;")))));
    assert_eq!(named(3, "x: u32 = 0"), expect("Pos", false, None));
    // A fallback names nothing.
    assert_eq!(named(0, "x: u32 = 9"), None);
    let found: Vec<Site> = sites("fn f() { let a = node!(1); let b = node!(x: 1); let c = node!(|a| (o) { }); }");
    let graphs: Vec<bool> = found.iter().map(|site: &Site| site.sub_graph).collect();
    assert_eq!(graphs, [false, true, true]);
}
