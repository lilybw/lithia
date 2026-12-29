// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The forms of `node!` with outputs and fields, and the errors the macro gives for them (spec §3.7, §4.6).
//! The errors rustc gives, at a path or a type, are in lithia-validation's compile cases.

/// Forms that parse and expand.
const FORMS: &[(&str, &str)] = &[
    ("derived outputs", "|n| (low, high) { emit { low: *n.get() % 10 }; emit { high: *n.get() / 10 }; }"),
    ("derived outputs and value", "|input| (out_a, out_b) { emit { out_a: 1, out_b: 2 }; \"hi\" }"),
    ("one output", "|count| following { emit { following: *count.get() + 1 } }"),
    (
        "output options",
        "|n| (low, high { init: 0, equals: |a: &u32, b: &u32| a == b }, mid { no_equals }) { emit { low: 1, mid: 2 } }",
    ),
    ("async derived outputs", "async |n| (out { init: 0 }) { tokio::task::yield_now().await; emit { out: *n.get() } }"),
    ("node options after outputs", "|n| (low) { emit { low: *n.get() } }, { disposed: MASK }"),
    ("struct literal in parentheses", "|n| (Point { x: *n.get(), y: 0 })"),
    ("an empty output list", "|n| () { *n.get() }"),
    ("an empty output list of a source", "() { 3 }"),
    ("source outputs", "(out_a: u64, out_b) { emit { out_a: 3, out_b: 4 } }"),
    ("async source outputs", "(x { init: 1 }) async { gate.notified().await; emit { x: 2 } }"),
    (
        "async move source outputs",
        "(level, peak) async move { while let Some(v) = rx.recv().await { emit { level: v, peak: v } } }",
    ),
    ("fields", "w: 2, h: 3, area: node!(|w, h| *w.get() * *h.get())"),
    ("fields and options", "b: 5, c: 3, { disposed: MASK }"),
    ("field of fields", "node!(b: 5)"),
    ("output dependency", "|b.c| *b.c.get() + 1"),
    ("renamed output dependency", "|rect.area as area| *area.get() * 2"),
    ("renamed dependency", "|area as size, rect.pos.x| size.get() + rect.pos.x.get()"),
    ("output and node dependencies", "|b, b.c, n| *b.get() + *b.c.get() + *n.get()"),
    ("typed outputs", "|n| (pub low: u32 { init: 0 }, high: u32, mid) { emit { low: 1, high: 2, mid: 3 } }"),
    ("typed source outputs", "(pub(crate) x: u32, y: f32) { emit { x: 1, y: 2.0 } }"),
    ("typed async source outputs", "(pub x: u32 { init: 0 }) async { emit { x: 1 } }"),
    ("typed one output", "|n| pub next: u64 { emit { next: 1 } }"),
    ("typed fields", "pub w: u64 = 2, h: 3u64, pub(super) area: u64 = |w, h| *w.get() * *h.get()"),
    ("own type and outputs", "|n|: u32 (low, high) { emit { low: 1, high: 2 }; 3 }"),
    ("own type and one output", "|n|: u32 low { emit { low: 1 }; 3 }"),
    ("own type and one typed output", "|n|: u32 pub low: u8 { emit { low: 1 }; 3 }"),
    ("own type alone", "|n|: u32 { *n.get() }"),
    ("own type of an async body", "async move |n|: u32 (low) { emit { low: 1 }; 3 }"),
    ("own type in a field's form", "w: 2, h: |w|: u32 (twice) { emit { twice: *w.get() * 2 }; *w.get() }"),
    ("the node's own value", "|n| { emit { node: *n.get() } }"),
    ("the node's own value beside outputs", "|n| (low) { emit { node: *n.get(), low: 1 }; 2 }"),
    ("the node's own value of a typed node", "|n|: u32 (low) { if c { emit { node: 1 } } emit { low: 1 } }"),
    ("the node's own value of a source host-node", "(low) { if c { emit { node: 1 } } emit { low: 1 } }, { init: 0 }"),
    ("the node's own value from a block", "async move { while let Some(x) = rx.recv().await { emit { node: x } } }"),
    ("the node's own value of a keyed node", "|n| { emit { node: *n.get() } }, { key: 1u8 }"),
    ("the node's own value from a block that runs at once", "{ if c { emit { node: 1 } } }, { init: 0 }"),
    ("an empty output list", "() async { 5 }"),
    ("raw outputs emitted by their plain names", "|n| (r#high, r#low) { emit { high: 1, r#low: 2 } }"),
    ("a macro named as an awaiting one, run at once", "{ let v = select!(3); emit { node: v } }"),
    ("an await in a macro's arguments, run at once", "{ let f = later!(load().await); emit { node: 1 } }"),
    ("an await a macro only writes down, run at once", "(low) { emit { low: stringify!(x.await) } }"),
    ("an awaiting name in outputs' block, run at once", "(low) { emit { low: join!(3) } }"),
];

/// Inputs the macro refuses, with the message the spec gives for each (spec §4.6).
const ERRORS: &[(&str, &str, &str)] = &[
    (
        "emit of a name that is not an output",
        "|n| (low, high) { emit { low: 1, middle: 0 } }",
        "`middle` is not an output of this node",
    ),
    (
        "an output that nothing gives a type",
        "(out) { }",
        "`out` is read as an output here, and the braces after it as the body, which never emits it, so it has no type",
    ),
    ("a body read as options", "p: (out) { init }", "`{ init }` is read as options here, and `init` needs a value"),
    (
        "emit without outputs",
        "|n| { emit { low: 0 }; *n.get() }",
        "`low` is not an output of this node, which declares none; `emit { node: value }` writes its own value",
    ),
    (
        "a value that leaves the function around it",
        "load().await?",
        lithia_parsing::diagnostics::LEAVES_THE_DECLARATION,
    ),
    (
        "a value that returns from the function around it",
        "match found { Some(found) => found, None => return }",
        lithia_parsing::diagnostics::LEAVES_THE_DECLARATION,
    ),
    ("emit in a value", "if c { emit { node: 0 } }", lithia_parsing::diagnostics::EMIT_OUTSIDE_A_BODY),
    ("emit in a value taken as it is", "({ emit { node: 0 } })", lithia_parsing::diagnostics::EMIT_OUTSIDE_A_BODY),
    ("emit of an output in a block without any", "{ emit { low: 0 } }", "`low` is not an output of this node"),
    ("the node's own value named twice in an emit", "|n| { emit { node: 1, node: 2 } }", "`node` is named twice"),
    (
        "`init` on a source host-node that returns its value",
        "(low) { 2 }, { init: 0 }",
        "this one has its value when it is created",
    ),
    ("output named twice in the list", "|n| (low, low) { emit { low: 1 } }", "output `low` is named twice"),
    ("output named twice in an emit", "|n| (low) { emit { low: 1, low: 2 } }", "output `low` is named twice"),
    (
        "struct literal in braces",
        "|n| Point { x: *n.get(), y: 0 }",
        "a struct literal returned from a body is written in parentheses",
    ),
    (
        "struct update in braces",
        "|n| low { ..base }",
        "a struct literal returned from a body is written in parentheses",
    ),
    (
        "fields given a body",
        "(w: 2, h: 3) { emit { w: 4 } }",
        "a node of fields has no body of its own; declare outputs to give it one",
    ),
    (
        "a path past a node's state",
        "|b.node.state().c| *b.get()",
        "dependencies are named by plain identifiers, outputs' paths, and a node's ",
    ),
    ("an output dependency named twice", "|b.c, b.c| *b.c.get()", "each once"),
    ("one name for two dependencies", "|a as c, b as c| *c.get()", "two dependencies are named `c`"),
    ("a visibility on a dependency", "|pub n| *n.get()", lithia_parsing::diagnostics::NO_VISIBILITY),
    ("a visibility on an option", "0, { pub no_equals }", lithia_parsing::diagnostics::NO_VISIBILITY),
    ("a visibility on an output's option", "(a { pub init: 0 }) { }", lithia_parsing::diagnostics::NO_VISIBILITY),
    ("a type on an output dependency", "|b.c: u32| *b.c.get()", "only a plain name takes a type"),
    ("an output's type missing", "|n| (low: 2) { emit { low: 1 } }", "expected the output's type after `:`"),
    ("an expression after the own type", "|n|: u32 *n.get()", "after the node's own type come its outputs and a block"),
    (
        "a struct literal after the own type",
        "|n|: Point { x: 1 }",
        "a struct literal returned from a body is written in its block",
    ),
    ("the own type missing", "|n|: { 1 }", "expected the node's own type after `:`"),
];

#[test]
fn forms_with_outputs_parse_and_expand() {
    let mut failed: Vec<String> = Vec::new();
    for (name, input) in FORMS {
        let expanded: syn::Result<proc_macro2::TokenStream> =
            syn::parse_str::<crate::node::NodeInput>(input).and_then(|input: crate::node::NodeInput| {
                crate::node::expand(input, crate::tests::fixed_naming, crate::tests::no_ecosystem)
            });
        if let Err(error) = expanded {
            failed.push(format!("{name}: {error}"));
        }
    }
    assert!(failed.is_empty(), "forms refused:\n{}", failed.join("\n"));
}

#[test]
fn errors_of_outputs_carry_the_specs_messages() {
    let mut failed: Vec<String> = Vec::new();
    for (name, input, message) in ERRORS {
        let expanded: syn::Result<proc_macro2::TokenStream> =
            syn::parse_str::<crate::node::NodeInput>(input).and_then(|input: crate::node::NodeInput| {
                crate::node::expand(input, crate::tests::fixed_naming, crate::tests::no_ecosystem)
            });
        match expanded {
            Ok(_) => failed.push(format!("{name}: accepted")),
            Err(error) if !error.to_string().contains(message) => failed.push(format!("{name}: {error}")),
            Err(_) => {}
        }
    }
    assert!(failed.is_empty(), "errors not given:\n{}", failed.join("\n"));
}

#[test]
fn an_empty_output_list_makes_the_node_without_one() {
    for (with, without) in [
        ("() async { 5 }", "async { 5 }"),
        ("() async move { emit { node: 5 } }", "async move { emit { node: 5 } }"),
        ("() { 5 }", "{ 5 }"),
        ("|n| () { *n.get() }", "|n| { *n.get() }"),
        ("|n|: u32 () { *n.get() }", "|n|: u32 { *n.get() }"),
    ] {
        let [with, without]: [String; 2] = [with, without].map(|input: &str| -> String {
            let mut parsed: crate::node::NodeInput = syn::parse_str(input).expect("the input parses");
            // The site keeps the input as it is written.
            parsed.tokens = String::new();
            crate::node::expand(parsed, crate::tests::fixed_naming, crate::tests::no_ecosystem)
                .expect("the input expands")
                .to_string()
        });
        assert_eq!(with, without);
    }
}

/// What `node!` of `input` gives, its naming from `name`: its expansion, or its error's message.
fn expanded(input: &str, name: crate::node::NameOf) -> Result<String, String> {
    let parsed: crate::node::NodeInput = syn::parse_str(input).expect("the input parses");
    crate::node::expand(parsed, name, crate::tests::no_ecosystem)
        .map(|tokens: proc_macro2::TokenStream| tokens.to_string())
        .map_err(|error: syn::Error| error.into_compile_error().to_string())
}

#[test]
fn a_block_awaits_only_where_its_own_code_does() {
    let runs_in_its_task = |input: &str| -> bool {
        expanded(input, crate::tests::fixed_naming).expect("expands").contains(":: EmittingBlock")
    };
    assert!(runs_in_its_task("{ let v = load().await; emit { node: v } }"));
    // What a macro call holds is the macro's, its name and an `.await` in it too (spec §4.6).
    for input in ["{ let v = select!(3); emit { node: v } }", "{ let f = later!(load().await); emit { node: 1 } }"] {
        assert!(!runs_in_its_task(input), "{input}");
    }
}

#[test]
fn a_named_site_is_refused_where_it_cannot_be_built_named() {
    fn mismatched(_: &str, _: bool) -> Result<lithia_parsing::site::Naming, lithia_parsing::site::Mismatch> {
        Err(lithia_parsing::site::Mismatch { name: "Pos".to_owned(), in_macro: None, returned: false })
    }
    // Tokens that are not the file's: built unnamed, it would not be the `Pos` its `let` names.
    let refused: String = expanded("x: u32 = 1", mismatched).expect_err("refused");
    assert!(
        refused.contains("`Pos` cannot name this sub-graph: its tokens are not those its file has here"),
        "{refused}"
    );
    // A function's value has no `let` to leave unannotated, so its message offers none.
    fn returned(_: &str, _: bool) -> Result<lithia_parsing::site::Naming, lithia_parsing::site::Mismatch> {
        Err(lithia_parsing::site::Mismatch { name: "Pos".to_owned(), in_macro: None, returned: true })
    }
    let refused: String = expanded("x: u32 = 1", returned).expect_err("refused");
    assert!(refused.contains("write the call where no macro rewrites it\""), "{refused}");
    // A nested sub-graph whose field has no name in PascalCase has no type to build.
    let refused: String = expanded("self_: node!(z: u8 = 1)", crate::tests::named_naming).expect_err("refused");
    assert!(refused.contains("this sub-graph has no type of its own: `self_` is `Self` in PascalCase"), "{refused}");
}

#[test]
fn a_fields_sub_graph_takes_its_outers_name_and_node_path() {
    let built: String =
        expanded("w: 2u32, split: |w| (low) { emit { low: *w.get() } }", crate::tests::fixed_naming).expect("expands");
    assert!(built.contains(r#"__lithia_name : ("NodeL1C1Split" , "@L1C1.split")"#), "{built}");
    // A field's own node takes them too, and its site carries them, as the outer's site carries its own.
    assert!(built.contains(r#"__lithia_name : ("NodeL1C1W" , "@L1C1.w")"#), "{built}");
    assert!(built.contains(r#""NodeL1C1" , :: core :: concat ! (:: core :: module_path ! () , "" , "@L1C1")"#));
    // A named sub-graph's nested type is named as its type is, with its outer's node path and its field's.
    let named: String = expanded("size: node!(pub w: u32 = 3)", crate::tests::named_naming).expect("expands");
    let given: &str =
        r#"__lithia_name : ("pos::Size" , "make@pos.size") , __lithia_type : self :: lithia_types :: pos :: Size"#;
    assert!(named.contains(given), "{named}");
}

#[test]
fn a_field_written_as_a_node_call_is_named_by_its_field() {
    // The `node!` a field is written as is read as the field's own node, not as a call of the file of its own.
    let built: String =
        expanded("x: node!(5u32), y: node!(|x| *x.get(), { equals: same })", crate::tests::fixed_naming)
            .expect("expands");
    let x: &str = r#":: lithia :: node ! (5u32 , { __lithia_name : ("NodeL1C1X" , "@L1C1.x") })"#;
    assert!(built.contains(x), "{built}");
    assert!(built.contains(r#"{ __lithia_name : ("NodeL1C1Y" , "@L1C1.y") , equals : same }"#), "{built}");
    // In a named sub-graph too, and a form that is more than one `node!` is left whole; each is given its field's type.
    let named: String =
        expanded("pub x: u32 = node!(5u32), z: u8 = node!(1u8) + 1u8", crate::tests::named_naming).expect("expands");
    let holds = |ty: &str| -> String { format!("__lithia_holds : :: core :: marker :: PhantomData :: < {ty} >") };
    assert!(named.contains(&format!(r#"(5u32 , {{ __lithia_name : ("PosX" , "make@pos.x") , {} }})"#, holds("u32"))));
    assert!(named.contains(&format!(
        r#"node ! (1u8) + 1u8 , {{ __lithia_name : ("PosZ" , "make@pos.z") , {} , __lithia_field : () , __lithia_output : () }}"#,
        holds("u8")
    )));
}

#[test]
fn a_typed_fields_value_is_given_the_type_its_field_writes() {
    // The type a field writes, at the field or in its handle's type, is its node's `__lithia_holds`, which a value takes
    // before its kind is read; a field with no type, `_` or a named type held as written has none (spec §3.7).
    let built: String = expanded(
        r#"a: String = "a".into(), b: SourceHandle<u8> = 1.into(), c: DerivedHandle<_> = |a| a.get().len(), d: 4u8"#,
        crate::tests::fixed_naming,
    )
    .expect("expands");
    let field = |ty: &str| -> String {
        format!(
            ", __lithia_holds : :: core :: marker :: PhantomData :: < {ty} > , __lithia_field : () , __lithia_output : () }}"
        )
    };
    assert!(built.contains(&format!(r#"__lithia_name : ("NodeL1C1A" , "@L1C1.a") {}"#, field("String"))), "{built}");
    assert!(built.contains(&format!(r#"__lithia_name : ("NodeL1C1B" , "@L1C1.b") {}"#, field("u8"))), "{built}");
    assert_eq!(built.matches("__lithia_holds :").count(), 2, "{built}");
    // Its node's value takes it ahead of the probes that read its kind; only an expansion writes the option.
    let input: proc_macro2::TokenStream =
        quote::quote!("a".into(), { __lithia_holds: ::core::marker::PhantomData::<String> });
    let parsed: crate::node::NodeInput = syn::parse2(input).expect("the input parses");
    let field: String = crate::node::expand(parsed, crate::tests::fixed_naming, crate::tests::no_ecosystem)
        .expect("expands")
        .to_string();
    let (taken, kind): (Option<usize>, Option<usize>) =
        (field.find("__lithia_holds ()"), field.find("__lithia_kind ()"));
    assert!(taken.zip(kind).is_some_and(|(taken, kind): (usize, usize)| taken < kind), "{field}");
}

#[test]
fn a_named_site_says_whether_its_let_or_its_functions_return_type_names_it() {
    fn returned(_: &str, _: bool) -> Result<lithia_parsing::site::Naming, lithia_parsing::site::Mismatch> {
        let taken: lithia_parsing::site::TakenName = lithia_parsing::site::TakenName {
            name: "PosDto".to_owned(),
            rival: lithia_parsing::site::CollidingSite::Site(lithia_parsing::site::Position { line: 4, column: 9 }),
            by: Some("Pos".to_owned()),
            namer: "`let`",
            declaration: None,
        };
        let named: lithia_parsing::site::NamedTypeInfo = lithia_parsing::site::NamedTypeInfo {
            name: "PosDto".to_owned(),
            file: "src/a.rs".to_owned(),
            declared: true,
            missing: lithia_parsing::site::MissingTypesCause::Module,
            taken: Some(taken),
            fields: Vec::new(),
            differs: None,
            namer: "function's return type",
            bound: None,
            handle: None,
        };
        Ok(lithia_parsing::site::Naming {
            name: "PosDto".to_owned(),
            path: "make@return".to_owned(),
            named: Some(named),
        })
    }
    let refused: String = expanded("x: u32 = 1", returned).expect_err("refused");
    let message: &str = "lithia generates the type `PosDto` for this `node!`, whose function's return type names it, \
                         and for the `node!` at src/a.rs:4:9, whose `let` names `Pos`";
    assert!(refused.contains(message), "{refused}");
}
