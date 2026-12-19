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
        "|n| (low, high { init: 0, equals: |a: &u32, b: &u32| a == b }, mid { no_equals }) { emit { low: 1 } }",
    ),
    ("async derived outputs", "async |n| (out { init: 0 }) { tokio::task::yield_now().await; emit { out: *n.get() } }"),
    ("node options after outputs", "|n| (low) { emit { low: *n.get() } }, { disposed: MASK }"),
    ("struct literal in parentheses", "|n| (Point { x: *n.get(), y: 0 })"),
    ("source outputs", "(out_a { init: 0 }, out_b) { emit { out_a: 3, out_b: 4 } }"),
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
    ("output and node dependencies", "|b, b.c, n| *b.get() + *b.c.get() + *n.get()"),
    ("typed outputs", "|n| (pub low: u32 { init: 0 }, high: u32, mid) { emit { low: 1, high: 2, mid: 3 } }"),
    ("typed source outputs", "(pub(crate) x: u32 { init: 0 }, y: f32) { emit { x: 1, y: 2.0 } }"),
    ("typed async source outputs", "(pub x: u32 { init: 0 }) async { emit { x: 1 } }"),
    ("typed one output", "|n| pub next: u64 { emit { next: 1 } }"),
    ("typed fields", "pub w: u64 = 2, h: 3u64, pub(super) area: u64 = |w, h| *w.get() * *h.get()"),
    ("own type and outputs", "|n|: u32 (low, high) { emit { low: 1, high: 2 }; 3 }"),
    ("own type and one output", "|n|: u32 low { emit { low: 1 }; 3 }"),
    ("own type and one typed output", "|n|: u32 pub low: u8 { emit { low: 1 }; 3 }"),
    ("own type alone", "|n|: u32 { *n.get() }"),
    ("own type of an async body", "async move |n|: u32 (low) { emit { low: 1 }; 3 }"),
    ("own type in a field's form", "w: 2, h: |w|: u32 (twice) { emit { twice: *w.get() * 2 }; *w.get() }"),
    ("raw outputs emitted by their plain names", "|n| (r#high, r#low) { emit { high: 1, r#low: 2 } }"),
];

/// Inputs the macro refuses, with the message the spec gives for each (§4.6).
const ERRORS: &[(&str, &str, &str)] = &[
    (
        "emit of a name that is not an output",
        "|n| (low, high) { emit { low: 1, middle: 0 } }",
        "`middle` is not an output of this node",
    ),
    (
        "emit without outputs",
        "|n| { emit { low: 0 }; *n.get() }",
        "`emit` writes a node's outputs and works only in the body of a node! that declares them",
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
        "a path of a path",
        "|b.c.d| *b.c.d.get()",
        "dependencies are named by plain identifiers or outputs' paths, each once",
    ),
    (
        "an output dependency named twice",
        "|b.c, b.c| *b.c.get()",
        "dependencies are named by plain identifiers or outputs' paths, each once",
    ),
    ("a visibility on a dependency", "|pub n| *n.get()", lithia_parsing::NO_VISIBILITY),
    ("a visibility on an option", "0, { pub no_equals }", lithia_parsing::NO_VISIBILITY),
    ("a visibility on an output's option", "(a { pub init: 0 }) { }", lithia_parsing::NO_VISIBILITY),
    ("a type on an output dependency", "|b.c: u32| *b.c.get()", "a dependency on an output takes no type"),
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
                crate::node::expand(input, crate::node::fixed_naming, crate::node::no_ecosystem)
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
                crate::node::expand(input, crate::node::fixed_naming, crate::node::no_ecosystem)
            });
        match expanded {
            Ok(_) => failed.push(format!("{name}: accepted")),
            Err(error) if !error.to_string().contains(message) => failed.push(format!("{name}: {error}")),
            Err(_) => {}
        }
    }
    assert!(failed.is_empty(), "errors not given:\n{}", failed.join("\n"));
}

/// What `node!` of `input` gives, its naming from `name`: its expansion, or its error's message.
fn expanded(input: &str, name: crate::node::NameOf) -> Result<String, String> {
    let parsed: crate::node::NodeInput = syn::parse_str(input).expect("the input parses");
    crate::node::expand(parsed, name, crate::node::no_ecosystem)
        .map(|tokens: proc_macro2::TokenStream| tokens.to_string())
        .map_err(|error: syn::Error| error.into_compile_error().to_string())
}

#[test]
fn a_named_site_is_refused_where_it_cannot_be_built_named() {
    fn mismatched(_: &str, _: bool) -> Result<lithia_parsing::Naming, lithia_parsing::Mismatch> {
        Err(lithia_parsing::Mismatch { name: "Pos".to_owned(), in_macro: None })
    }
    // Tokens that are not the file's: built unnamed, it would not be the `Pos` its `let` names.
    let refused: String = expanded("x: u32 = 1", mismatched).expect_err("refused");
    assert!(
        refused.contains("`Pos` cannot name this sub-graph: its tokens are not those its file has here"),
        "{refused}"
    );
    // A nested sub-graph whose field has no name in PascalCase has no type to build.
    let refused: String = expanded("self_: node!(z: u8 = 1)", crate::node::named_naming).expect_err("refused");
    assert!(refused.contains("this sub-graph has no type of its own: `self_` is `Self` in PascalCase"), "{refused}");
}

#[test]
fn a_fields_sub_graph_takes_its_outers_name_and_route() {
    let built: String =
        expanded("w: 2u32, split: |w| (low) { emit { low: *w.get() } }", crate::node::fixed_naming).expect("expands");
    assert!(built.contains(r#"__name : ("NodeL1C1Split" , "_/NodeL1C1/split")"#), "{built}");
    // A field's own node takes them too, and its site carries them, as the outer's site carries its own.
    assert!(built.contains(r#"__name : ("NodeL1C1W" , "_/NodeL1C1/w")"#), "{built}");
    assert!(built.contains(r#""NodeL1C1" , :: core :: concat ! (:: core :: module_path ! () , "/" , "_/NodeL1C1")"#));
    // A named sub-graph's nested type is named as its type is, with its outer's route and its field's.
    let named: String = expanded("size: node!(pub w: u32 = 3)", crate::node::named_naming).expect("expands");
    let given: &str = r#"__name : ("pos::Size" , "make/pos/size") , __type : self :: lithia_types :: pos :: Size"#;
    assert!(named.contains(given), "{named}");
}
