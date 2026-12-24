// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The resolver on fixture files: scopes, shadowing, parameters, patterns, other macros and chains of
//! bindings; and what a named site's fields hold, followed to where their values are bound.

use crate::site::{
    BindingInit, BindingRoute, BindingStep, Bound, BoundBy, BoundNodeForm, FileSites, Inferred, MAX_FOLLOW_DEPTH,
    Position, Resolution, Site,
};

/// The position just after the comment `/*marker*/` in `source`, where the name it marks starts.
fn marked(source: &str, marker: &str) -> Position {
    let needle: String = format!("/*{marker}*/");
    for (index, line) in source.lines().enumerate() {
        if let Some(byte) = line.find(&needle) {
            let column: usize = line[..byte].chars().count() + needle.chars().count() + 1;
            return Position { line: index + 1, column };
        }
    }
    panic!("no marker {needle}")
}

/// What the name marked `marker` in `source` resolves to.
fn resolved(sites: &FileSites, source: &str, name: &str, marker: &str) -> Resolution {
    sites.resolve(name, marked(source, marker))
}

/// The binding a name resolves to; panics on anything else.
fn bound(resolution: Resolution) -> Bound {
    match resolution {
        Resolution::Bound(bound) => bound,
        other => panic!("not bound: {other:?}"),
    }
}

/// The written type of the binding the name marked `marker` resolves to.
fn written(sites: &FileSites, source: &str, name: &str, marker: &str) -> Option<String> {
    bound(resolved(sites, source, name, marker)).ty
}

const SCOPES: &str = r#"
fn shadow() {
    let d: SourceHandle<u32> = node!(1);
    let d: DerivedHandle<u32> = node!(|d| */*own*/d.get() * 2);
    take(/*shadowed*/d);
    let d = /*before*/d.clone();
    {
        let d: Accessor<u32> = make();
        take(/*inner*/d);
    }
    take(/*after_block*/d);
    take(/*later*/e);
    let e: u8 = 1;
}

fn other() {
    take(/*other_fn*/d);
    let n: u8 = 2;
    fn nested() {
        take(/*nested_fn*/n);
    }
    let c = |d: DerivedHandle<u8>, u| (/*closure*/d, /*untyped*/u);
    take(/*outside_closure*/c);
}

fn params(d: &DerivedHandle<u32>, e: impl Readable<Value = u32>, (f, g): (u8, u8)) {
    take((/*ref*/d, /*impl*/e, /*tuple*/f));
}
"#;

#[test]
fn a_name_resolves_to_the_latest_binding_before_it_in_its_scopes() {
    let sites: FileSites = FileSites::parse(SCOPES).expect("parses");
    let ty = |name: &str, marker: &str| -> Option<String> { written(&sites, SCOPES, name, marker) };
    // A `let` shadows the one before it; its own initializer still reads the one before.
    assert_eq!(ty("d", "shadowed").as_deref(), Some("DerivedHandle<u32>"));
    assert_eq!(ty("d", "own").as_deref(), Some("SourceHandle<u32>"));
    assert_eq!(ty("d", "before").as_deref(), Some("DerivedHandle<u32>"));
    // A block's bindings are seen in it and not after it.
    assert_eq!(ty("d", "inner").as_deref(), Some("Accessor<u32>"));
    let after: Bound = bound(resolved(&sites, SCOPES, "d", "after_block"));
    assert_eq!(
        (after.ty, after.init),
        (None, BindingInit::Name { name: "d".to_owned(), at: marked(SCOPES, "before"), via: BindingRoute::Clone })
    );
    // A binding after the use, or in another function, is not seen; nor is the outer function's in a nested one.
    assert_eq!(resolved(&sites, SCOPES, "e", "later"), Resolution::Unbound);
    assert_eq!(resolved(&sites, SCOPES, "d", "other_fn"), Resolution::Unbound);
    assert_eq!(resolved(&sites, SCOPES, "n", "nested_fn"), Resolution::Unbound);
    // A closure's parameters are seen in it alone, typed or not.
    let closure: Bound = bound(resolved(&sites, SCOPES, "d", "closure"));
    assert_eq!((closure.by, closure.ty.as_deref()), (BoundBy::Param, Some("DerivedHandle<u8>")));
    let untyped: Bound = bound(resolved(&sites, SCOPES, "u", "untyped"));
    assert_eq!((untyped.by, untyped.ty), (BoundBy::Param, None));
    assert_eq!(bound(resolved(&sites, SCOPES, "c", "outside_closure")).by, BoundBy::Let);
    // A function's parameters keep their written types, a reference's and `impl`'s included; a pattern's
    // names are bound by a pattern.
    assert_eq!(ty("d", "ref").as_deref(), Some("&DerivedHandle<u32>"));
    assert_eq!(ty("e", "impl").as_deref(), Some("impl Readable<Value = u32>"));
    assert_eq!(bound(resolved(&sites, SCOPES, "f", "tuple")).by, BoundBy::Pattern);
}

const PATTERNS: &str = r#"
fn patterns(opt: Option<u8>, v: Vec<u8>) {
    let d: DerivedHandle<u32> = make();
    if let Some(d) = opt {
        take(/*if_let*/d);
    } else {
        take(/*else*/d);
    }
    match opt {
        Some(d) if /*guard*/d > 1 => take(/*arm*/d),
        _ => take(/*other_arm*/d),
    }
    for d in /*iterated*/d.iter() {
        take(/*for*/d);
    }
    while let Some(d) = next() {
        take(/*while*/d);
    }
    let (d, _) = pair();
    take(/*tuple*/d);
    let s = vec![/*vec*/s];
}
"#;

#[test]
fn a_pattern_binds_names_that_say_nothing_where_it_binds_them() {
    let sites: FileSites = FileSites::parse(PATTERNS).expect("parses");
    let by = |marker: &str| -> BoundBy { bound(resolved(&sites, PATTERNS, "d", marker)).by };
    for marker in ["if_let", "guard", "arm", "for", "while", "tuple"] {
        assert_eq!(by(marker), BoundBy::Pattern, "{marker}");
    }
    for marker in ["else", "other_arm", "iterated"] {
        assert_eq!(by(marker), BoundBy::Let, "{marker}");
    }
    // A name used inside another macro's call is not resolved: the macro may bind it.
    assert_eq!(resolved(&sites, PATTERNS, "s", "vec"), Resolution::InMacro("vec".to_owned()));
}

const NODES: &str = r#"
fn nodes(b: Split) {
    let n: SourceHandle<u32> = node!(1);
    let made = node!(|n| /*dependency*/n.get() + 1);
    let renamed = node!(|b.low as low| /*rename*/low.get());
    let fields = node!(a: u32 = 1, b: /*field*/a, c: |a| (o) { emit { o: 1 } }, d: /*before_own*/d);
    let named: Size = node!(w: 1u32);
    let kept = node!((/*kept*/n));
    let typed = node!(|n|: u64 { 1 });
    let returned = node!(|n| -> u8 { 1 });
    let waited = node!(async { 1 });
    take(/*made*/made, /*named*/named, /*kept_node*/kept, /*typed*/typed, /*returned*/returned, /*waited*/waited);
}
"#;

#[test]
fn a_node_call_binds_its_fields_and_renames_and_its_dependencies_are_the_names_around_it() {
    let sites: FileSites = FileSites::parse(NODES).expect("parses");
    let found = |name: &str, marker: &str| -> Bound { bound(resolved(&sites, NODES, name, marker)) };
    // A `node!` closure's parameter names the node around it, which no closure parameter hides.
    assert_eq!(found("n", "dependency").by, BoundBy::Let);
    assert_eq!(found("low", "rename").by, BoundBy::Pattern);
    let field: Bound = found("a", "field");
    assert_eq!((field.by, field.ty.as_deref()), (BoundBy::Field, Some("u32")));
    assert_eq!(
        field.init,
        BindingInit::Node(BoundNodeForm::Value { value: Box::new(BindingInit::Literal(None)), kept: false })
    );
    // A field's own form does not see it: `d: d` reads the `d` around the call.
    assert_eq!(resolved(&sites, NODES, "d", "before_own"), Resolution::Unbound);
    assert_eq!(found("n", "kept").by, BoundBy::Let);
    let shape = |marker: &str, name: &str| -> BindingInit { found(name, marker).init };
    assert_eq!(shape("made", "made"), BindingInit::Node(BoundNodeForm::Derived(None)));
    assert_eq!(shape("named", "named"), BindingInit::Node(BoundNodeForm::Graph(Some("Size".to_owned()))));
    let kept: BindingInit =
        BindingInit::Name { name: "n".to_owned(), at: marked(NODES, "kept"), via: BindingRoute::Move };
    assert_eq!(
        shape("kept_node", "kept"),
        BindingInit::Node(BoundNodeForm::Value { value: Box::new(kept), kept: true })
    );
    assert_eq!(shape("typed", "typed"), BindingInit::Node(BoundNodeForm::Derived(Some("u64".to_owned()))));
    assert_eq!(shape("returned", "returned"), BindingInit::Node(BoundNodeForm::Derived(Some("u8".to_owned()))));
    assert_eq!(shape("waited", "waited"), BindingInit::Node(BoundNodeForm::Async(None)));
}

const CHAIN: &str = r#"
fn chain() {
    let a: DerivedHandle<u32> = make();
    let b = a.clone();
    let c = &b;
    let d = c.accessor();
    let e = d;
    take(/*end*/e);
    let l0 = 5u32;
    let l1 = l0.clone();
    let l2 = l1.clone();
    let l3 = l2.clone();
    let l4 = l3.clone();
    let l5 = l4.clone();
    let l6 = l5.clone();
    let l7 = l6.clone();
    let l8 = l7.clone();
    let l9 = l8.clone();
    take(/*deep*/l9, /*shallow*/l7);
}
"#;

#[test]
fn following_goes_through_clones_borrows_moves_and_accessors_to_a_depth() {
    let sites: FileSites = FileSites::parse(CHAIN).expect("parses");
    let hops: Vec<BindingStep> = sites.follow("e", marked(CHAIN, "end"));
    let names: Vec<&str> = hops.iter().map(|hop: &BindingStep| hop.name.as_str()).collect();
    assert_eq!(names, ["e", "d", "c", "b", "a"]);
    let vias: Vec<BindingRoute> = hops
        .iter()
        .filter_map(|hop: &BindingStep| match &hop.resolution {
            Resolution::Bound(Bound { init: BindingInit::Name { via, .. }, .. }) => Some(*via),
            _ => None,
        })
        .collect();
    assert_eq!(vias, [BindingRoute::Move, BindingRoute::Accessor, BindingRoute::Borrow, BindingRoute::Clone]);
    assert_eq!(bound(hops[4].resolution.clone()).ty.as_deref(), Some("DerivedHandle<u32>"));
    // Following stops after `MAX_FOLLOW_DEPTH` bindings, the last still naming another.
    let deep: Vec<BindingStep> = sites.follow("l9", marked(CHAIN, "deep"));
    assert_eq!(deep.len(), MAX_FOLLOW_DEPTH);
    assert!(matches!(
        &deep[MAX_FOLLOW_DEPTH - 1].resolution,
        Resolution::Bound(Bound { init: BindingInit::Name { .. }, .. })
    ));
    let shallow: Vec<BindingStep> = sites.follow("l7", marked(CHAIN, "shallow"));
    assert_eq!(shallow.len(), MAX_FOLLOW_DEPTH);
    assert_eq!(
        bound(shallow[MAX_FOLLOW_DEPTH - 1].resolution.clone()).init,
        BindingInit::Literal(Some("u32".to_owned()))
    );
}

/// What the fields of the named site `name` of `source` hold.
fn inferred(source: &str, name: &str) -> Vec<Inferred> {
    let sites: FileSites = FileSites::parse(source).expect("parses");
    let site: Option<&Site> = sites.sites().iter().find(|site: &&Site| site.named.as_deref() == Some(name));
    site.expect("the named site").inferred.clone()
}

/// A field's handle and type, `Derived u32`, or its error.
fn held(found: &Inferred) -> String {
    match &found.error {
        Some(error) => error.clone(),
        None => format!("{:?} {}", found.handle, found.ty.as_deref().unwrap_or("?")),
    }
}

/// What each field of the named site `name` holds, by `held`.
fn holds(source: &str, name: &str) -> Vec<String> {
    inferred(source, name).iter().map(held).collect()
}

const FIELDS: &str = r#"
fn make(start: u32, a: &Accessor<u8>, view: SizeAccessor) -> Pos {
    let n: SourceHandle<u32> = node!(1);
    let doubled: DerivedHandle<u32> = node!(|n| *n.get() * 2);
    let read = n.accessor();
    let five = node!(5u32);
    let size: Size = node!(w: 1u32);
    let flag = true;
    let pos: Pos = node!(
        x: start,
        y: doubled,
        z: &doubled,
        w: doubled.clone(),
        r: read,
        a: a.clone(),
        f: five,
        s: size,
        b: flag,
        l: x.accessor(),
        m: x,
        h: |n|: u16 { 1 },
        q: 2u64,
        inner: node!(i: y, j: node!(n)),
    );
    pos
}
"#;

#[test]
fn a_fields_handle_and_type_follow_its_value_to_its_binding() {
    assert_eq!(
        holds(FIELDS, "Pos"),
        [
            "Source u32",
            "Derived u32",
            "Derived u32",
            "Derived u32",
            "Accessor u32",
            "Accessor u8",
            "Source u32",
            "Named(\"Size\") Size",
            "Source bool",
            "Accessor u32",
            "Source u32",
            "Derived u16",
            "Source u64",
            "Derived u32",
            "Source u32",
        ]
    );
    let paths: Vec<Vec<String>> = inferred(FIELDS, "Pos").into_iter().map(|found: Inferred| found.path).collect();
    assert_eq!(paths[13..], [vec!["inner".to_owned(), "i".to_owned()], vec!["inner".to_owned(), "j".to_owned()]]);
}

const UNSAID: &str = r#"
fn make(view: SizeAccessor) -> Pos {
    let made = make_node();
    let doubled = node!(|n| *n.get() * 2);
    let plain = node!(a: 1u32);
    let five = 5;
    let pos: Pos = node!(
        a: made,
        b: u32 = made,
        c: DerivedHandle<u32> = made,
        d: doubled,
        e: u32 = doubled,
        f: plain,
        g: five,
        h: nowhere,
        i: |n| *n.get(),
        j: make_node(),
        k: DerivedHandle<_> = doubled,
        l: view,
        m: vec![made],
    );
    pos
}
"#;

#[test]
fn a_field_its_file_says_too_little_of_names_why_and_the_fix() {
    let found: Vec<Inferred> = inferred(UNSAID, "Pos");
    let line =
        |marker: &str| -> usize { UNSAID.lines().position(|text: &str| text.contains(marker)).expect("a line") + 1 };
    let (made, doubled, plain, five): (usize, usize, usize, usize) =
        (line("let made"), line("let doubled"), line("let plain"), line("let five"));
    let expected: Vec<String> = vec![
        format!(
            "`made` does not say which node the field `a` holds: `made`, at {made}:9, is bound to a value \
             lithia does not read; write its handle's type, as `a: DerivedHandle<T> = made`, or for a source node its \
             value's, `a: T = made`"
        ),
        "Source u32".to_owned(),
        "Derived u32".to_owned(),
        format!(
            "`doubled` does not say the type of the field `d`'s value: `doubled`, at {doubled}:9, is a \
             derived node whose value's type is not written; write it, as `d: T = doubled`"
        ),
        "Derived u32".to_owned(),
        format!(
            "the field `f` holds `plain`, the sub-graph at {plain}:9, whose type has no name; name it by \
             its `let`, as `let plain: Name = node!(…)`"
        ),
        format!(
            "`five` does not say the type of the field `g`'s value: `five`, at {five}:9, is a number \
             without a suffix, whose type rustc infers; write it, as `g: T = five`"
        ),
        "`nowhere` does not say which node the field `h` holds: no `let`, parameter or field before it binds \
         `nowhere` in its item; write its handle's type, as `h: DerivedHandle<T> = nowhere`, or for a source node its \
         value's, `h: T = nowhere`"
            .to_owned(),
        // A form that names nothing to follow is left to the form rule, and its message to `node!`.
        "Derived ?".to_owned(),
        "Source ?".to_owned(),
        format!(
            "`doubled` does not say the type of the field `k`'s value: `doubled`, at {doubled}:9, is a \
             derived node whose value's type is not written; write it, as `k: DerivedHandle<T> = doubled`"
        ),
        format!(
            "`view` does not say which node the field `l` holds: `view`, at {}:9, is of type \
             `SizeAccessor`, which is no handle lithia knows; write its handle's type, as `l: DerivedHandle<T> = \
             view`, or for a source node its value's, `l: T = view`",
            line("fn make")
        ),
        "Source ?".to_owned(),
    ];
    assert_eq!(found.iter().map(held).collect::<Vec<String>>(), expected);
}

const CASTS: &str = r#"
fn make(start: u64, given: &Count) -> Pos {
    let count: Count = node!(start as u32);
    let small = 3 as u8;
    let initial = node!(|count| *count.get() + 1, { init: 0u16 });
    let fetched = node!(async { 1 }, { init: 0 as i8 });
    let pos: Pos = node!(
        a: start as u32,
        b: small,
        c: count,
        d: given,
        e: initial,
        f: fetched,
        g: (2 as u64),
        h: node!(async { 2 }, { init: 1u8 }),
    );
    pos
}
"#;

#[test]
fn a_cast_and_a_typed_init_say_their_types_and_a_named_leaf_is_its_handle() {
    assert_eq!(
        holds(CASTS, "Pos"),
        ["Source u32", "Source u8", "Source u32", "Source u32", "Derived u16", "Source i8", "Source u64", "Source u8"]
    );
    let sites: FileSites = FileSites::parse(CASTS).expect("parses");
    let count: &Site = sites.sites().iter().find(|site: &&Site| site.named.as_deref() == Some("Count")).expect("Count");
    assert_eq!(count.inferred.iter().map(held).collect::<Vec<String>>(), ["Source u32"]);
    assert!(count.inferred[0].path.is_empty() && !count.sub_graph);
}

const LEAVES: &str = r#"
fn leaves(n: SourceHandle<u32>, d: DerivedHandle<u8>, plain: Pos) {
    let made = make();
    let five = 5;
    let a: A = node!(5u8);
    let b: B = node!(|n|: u64 { 1 });
    let c: C = node!(|n| -> i16 { 1 });
    let e: E = node!(n.accessor());
    let f: F = node!(d);
    let g: G = node!("text", { key: 1u8 });
    let h: H = node!(true as bool);
    let i: I = node!(5);
    let j: J = node!(-2.5);
    let k: K = node!(|n| *n.get());
    let l: L = node!(async move |n| { *n.get() });
    let m: M = node!(async { 1 });
    let o: O = node!(made);
    let p: P = node!(make());
    let q: Q = node!(five.clone());
    let r: R = node!(plain);
    let s: S = node!(a);
}
"#;

#[test]
fn a_named_leaf_is_its_handle_of_the_type_its_value_says_or_an_error_naming_the_fix() {
    let sites: FileSites = FileSites::parse(LEAVES).expect("parses");
    let line =
        |marker: &str| -> usize { LEAVES.lines().position(|text: &str| text.contains(marker)).expect("a line") + 1 };
    let leaf = |name: &str| -> String {
        let site: &Site =
            sites.sites().iter().find(|site: &&Site| site.named.as_deref() == Some(name)).expect("the leaf");
        site.inferred.iter().map(held).collect::<Vec<String>>().join("; ")
    };
    // A `node!` of a value whose type is written and no handle, `plain: Pos`, is a source node of it.
    let typed: Vec<String> = ["A", "B", "C", "E", "F", "G", "H", "S", "R"].map(leaf).to_vec();
    let expected: [&str; 9] = [
        "Source u8",
        "Derived u64",
        "Derived i16",
        "Accessor u32",
        "Derived u8",
        "Source &'static str",
        "Source bool",
        "Source u8",
        "Source Pos",
    ];
    assert_eq!(typed, expected);
    assert_eq!(
        leaf("I"),
        "`5` does not say the type of `I`'s value: it is a number without a suffix, whose type rustc infers; write \
         it, as `5u32` or `5 as u32`"
    );
    assert!(leaf("J").contains("write it, as `-2.5f64` or `-2.5 as f64`"), "{}", leaf("J"));
    assert_eq!(
        leaf("K"),
        "this closure does not say the type of `K`'s value; write it after its parameters or its arrow, as `|n|: T \
         { … }` or `|n| -> T { … }`"
    );
    assert!(leaf("L").contains("as `async |n|: T { … }` or `async |n| -> T { … }`"), "{}", leaf("L"));
    assert_eq!(
        leaf("M"),
        "this async block does not say the type of `M`'s value; give it an `init` that says it, as `{ init: 0u32 }`, \
         or write the node's handle in place of `M`, as `let m: SourceHandle<T> = …`"
    );
    assert_eq!(
        leaf("O"),
        format!(
            "`made` does not say the type of `O`'s value: `made`, at {}:9, is bound to a value lithia \
             does not read; write its type where `made` is bound, as `let made: u32 = …` for a value or `let made: \
             DerivedHandle<u32> = …` for a node",
            line("let made")
        )
    );
    assert_eq!(
        leaf("P"),
        "this value does not say the type of `P`'s value, as a literal with a suffix, a cast or a typed closure does; \
         write one, as `5u32` or `x as u32`, or the node's handle in place of `P`, as `let p: SourceHandle<T> = …`"
    );
    assert!(leaf("Q").contains("`five`, at 4:9, is a number without a suffix"), "{}", leaf("Q"));
}

const FOREIGN: &str = r#"
mod other {
    fn make() -> Elsewhere {
        let made: Elsewhere = node!(pub a: u8 = 1);
        let bar: Bar = node!(2u16);
        made
    }
    mod deep {
        fn make() -> Deeper {
            let deeper: Deeper = node!(pub d: u8 = 1);
            deeper
        }
    }
}

fn typed_path() -> Holds {
    let made: other::Elsewhere = other::make();
    let holds: Holds = node!(pub m: other::Elsewhere = made, pub n: made, pub b: other::Bar = b(), pub d: other::deep::Deeper = d());
    holds
}

mod inner {
    fn up() -> Up {
        let made: super::other::Elsewhere = super::other::make();
        let up: Up = node!(m: made, s: self::super::other::Elsewhere = x());
        up
    }
}
"#;

#[test]
fn a_named_type_of_an_inline_module_is_held_by_its_path() {
    assert_eq!(
        holds(FOREIGN, "Holds"),
        [
            "Named(\"other::Elsewhere\") other::Elsewhere",
            "Named(\"other::Elsewhere\") other::Elsewhere",
            "Source u16",
            "Named(\"other::deep::Deeper\") other::deep::Deeper",
        ]
    );
    assert_eq!(
        holds(FOREIGN, "Up"),
        [
            "Named(\"super::other::Elsewhere\") super::other::Elsewhere",
            "Named(\"self::super::other::Elsewhere\") self::super::other::Elsewhere",
        ]
    );
}

const UNSAID_MORE: &str = r#"
fn pattern(pair: (DerivedHandle<u32>, u8)) -> APattern {
    let (d, _) = pair;
    let a: APattern = node!(d: d);
    a
}

fn untyped_closure_param() {
    let f = |d| {
        let a: AParam = node!(d: d);
        a
    };
}

fn in_a_macro(n: &SourceHandle<u32>) -> Vec<AMacro> {
    vec![{
        let a: AMacro = node!(n: n);
        a
    }]
}

fn deep(n: &SourceHandle<u32>) -> ADeep {
    let l0: SourceHandle<u32> = n.clone();
    let l1 = l0.clone();
    let l2 = l1.clone();
    let l3 = l2.clone();
    let l4 = l3.clone();
    let l5 = l4.clone();
    let l6 = l5.clone();
    let l7 = l6.clone();
    let l8 = l7.clone();
    let l9 = l8.clone();
    let a: ADeep = node!(n: &l9);
    a
}

fn earlier_sub_graph() -> AnEarlier {
    let a: AnEarlier = node!(inner: node!(w: u8 = 1), again: &inner, split: |inner|: u8 (lo: u8) { 1 }, more: split);
    a
}

fn view_of_named() -> AFields {
    let size: Size = node!(pub w: u8 = 1);
    let a: AFields = node!(v: size.accessor());
    a
}

fn kept_value(v: Vec<u8>) -> AKept {
    let kept = node!((v));
    let a: AKept = node!(k: kept);
    a
}

fn async_source() -> AnAsync {
    let later = node!(async { 5u32 });
    let a: AnAsync = node!(l: later);
    a
}

fn values(v: Vec<u8>, r: &Vec<u8>) -> AValue {
    let made = node!(v.clone());
    let moved = node!(v);
    let cloned = node!(r.clone());
    let borrowed = node!(&v);
    let a: AValue = node!(m: made, n: moved, c: cloned, b: borrowed);
    a
}
"#;

#[test]
fn every_reason_a_field_says_too_little_names_the_value_and_the_fix() {
    let line = |marker: &str| -> usize {
        UNSAID_MORE.lines().position(|text: &str| text.contains(marker)).expect("a line") + 1
    };
    let handle = |value: &str, field: &str, why: String| -> String {
        format!(
            "`{value}` does not say which node the field `{field}` holds: {why}; write its handle's type, as \
             `{field}: DerivedHandle<T> = {value}`, or for a source node its value's, `{field}: T = {value}`"
        )
    };
    let typed = |value: &str, field: &str, why: String| -> String {
        format!(
            "`{value}` does not say the type of the field `{field}`'s value: {why}; write it, as `{field}: T = {value}`"
        )
    };
    assert_eq!(
        holds(UNSAID_MORE, "APattern"),
        [handle("d", "d", format!("`d`, at {}:10, is bound by a pattern", line("let (d, _)")))]
    );
    assert_eq!(
        holds(UNSAID_MORE, "AParam"),
        [handle("d", "d", format!("`d`, at {}:14, is a parameter whose type is not written", line("|d|")))]
    );
    assert_eq!(
        holds(UNSAID_MORE, "AMacro"),
        [handle("n", "n", "`n` is used inside `vec!`, whose bindings lithia does not read".to_owned())]
    );
    // The reason names the value the field is given, where following began (spec §4.6).
    assert_eq!(
        holds(UNSAID_MORE, "ADeep"),
        [handle("&l9", "n", "`l9` is followed through more than 8 bindings".to_owned())]
    );
    let inner: String = format!(
        "`&inner` does not say which node the field `again` holds: `inner`, at {}:30, is a field that \
         holds a sub-graph, which no other field can hold; name the sub-graph by a `let` before this `node!`, as \
         `let inner: Name = node!(…)`, and give it to each field that holds it",
        line("let a: AnEarlier")
    );
    let split: String = format!(
        "`split` does not say which node the field `more` holds: `split`, at {}:70, is a field that \
         holds a sub-graph, which no other field can hold; name the sub-graph by a `let` before this `node!`, as \
         `let split: Name = node!(…)`, and give it to each field that holds it",
        line("let a: AnEarlier")
    );
    // The nested sub-graph's own field comes first, as its file writes it.
    assert_eq!(holds(UNSAID_MORE, "AnEarlier"), ["Source u8".to_owned(), inner, split]);
    assert_eq!(
        holds(UNSAID_MORE, "AFields"),
        ["`size.accessor()` does not say which node the field `v` holds: the sub-graph of type `Size` gives its \
          `accessor()` view, which no field holds; give the sub-graph itself, as `v: size`, whose view this type's \
          view holds"]
    );
    assert_eq!(
        holds(UNSAID_MORE, "AKept"),
        [typed(
            "kept",
            "k",
            format!(
                "`kept`, at {}:9, is a source node of a value in parentheses, whose type lithia does not \
                 read",
                line("let kept")
            )
        )]
    );
    assert_eq!(
        holds(UNSAID_MORE, "AnAsync"),
        [typed(
            "later",
            "l",
            format!("`later`, at {}:9, is an async source node whose value's type is not written", line("let later"))
        )]
    );
    // A `node!` of a value whose type is written, as a parameter's, is a source node of that type; a reference
    // to one is not.
    let values: Vec<String> = holds(UNSAID_MORE, "AValue");
    assert_eq!(values[..3], ["Source Vec<u8>", "Source Vec<u8>", "Source Vec<u8>"]);
    assert_eq!(
        values[3],
        handle(
            "borrowed",
            "b",
            format!("`v`, at {}:11, is of type `Vec<u8>`, which is no handle lithia knows", line("fn values"))
        )
    );
}
