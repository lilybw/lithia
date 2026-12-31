// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Each form's syntax tree, and the errors parsing alone gives (spec §3.1, §3.2, §3.7).

use quote::ToTokens;
use syn::{Ident, Type, Visibility};

use lithia_parsing::hosted::{DepPath, FieldSpec, HostForm, OutputSpec};

use lithia_parsing::input::{Form, NodeInput, OptionArg};

fn parsed(src: &str) -> NodeInput {
    syn::parse_str(src).unwrap_or_else(|error: syn::Error| panic!("`{src}` does not parse: {error}"))
}

fn error(src: &str) -> String {
    match syn::parse_str::<NodeInput>(src) {
        Ok(_) => panic!("`{src}` parses"),
        Err(error) => error.to_string(),
    }
}

fn names(outputs: &[OutputSpec]) -> Vec<String> {
    outputs.iter().map(|output: &OutputSpec| output.name.to_string()).collect()
}

/// Which form the input makes, by its variant's name.
fn form(src: &str) -> &'static str {
    match parsed(src).form() {
        Ok(Form::Source(_)) => "source",
        Ok(Form::AsyncSource(_)) => "async source",
        Ok(Form::Derived(_)) => "derived",
        Ok(Form::SourceHost(..)) => "source host",
        Ok(Form::Fields(_)) => "fields",
        Err(_) => "refused",
    }
}

#[test]
fn each_form_is_told_apart() {
    let cases: &[(&str, &str)] = &[
        ("0", "source"),
        ("(|| 0)", "source"),
        ("async { 0 }", "async source"),
        ("|count| count.get() * 2", "derived"),
        ("async move |count| *count.get()", "derived"),
        ("(a, b) { emit { a: 1, b: 2 } }", "source host"),
        ("(a) async move { emit { a: 1 } }", "async source"),
        ("|count| (a) { emit { a: *count.get() } }", "derived"),
        ("x: 0, y: |x| *x.get() + 1", "fields"),
        ("|| 0", "refused"),
        ("|count| async { 0 }", "derived"),
        ("|count| #[inline] async { 0 }", "refused"),
        ("value = 1", "refused"),
        ("0, { equals: f }", "source"),
        ("Point { x: 1, y: 2 }, { init: Point { x: 0, y: 0 } }", "source"),
        ("(a, b), { no_equals }", "source"),
        ("|n| (a, b), { no_equals }", "derived"),
        ("|n| (a, b) { emit { a: 1, b: 2 } }, { disposed: MASK }", "derived"),
        ("(a) { emit { a: 1 } }, { disposed: MASK }", "source host"),
        ("x: 0, y: 1, { disposed: MASK }", "fields"),
        ("pub w: 2, h: u32 = 3", "fields"),
        ("pub(crate) w: u32 = 2", "fields"),
        ("(x: u32 { init: 0 }, y: f32, z) { emit { x: 1 } }", "source host"),
        ("(pub x: u32) async { emit { x: 1 } }", "async source"),
        ("|n| (pub low: u32, high) { emit { low: 1 } }", "derived"),
        ("|n| pub next { emit { next: 1 } }", "derived"),
        ("|n| next: u64 { emit { next: 1 } }", "derived"),
    ];
    for (src, expected) in cases {
        assert_eq!(form(src), *expected, "`{src}`");
    }
}

#[test]
fn a_closure_binds_plain_parameters_then_outputs_paths() {
    let input: NodeInput = parsed("|count: u32, b.c as color, b.d| *count.get()");
    assert_eq!(input.plain_params, Some(vec!["count".to_owned()]));
    let paths: Vec<String> =
        input.paths.iter().map(|path: &DepPath| format!("{} {}", path.key(), path.binding())).collect();
    assert_eq!(paths, ["b.c color", "b.d b"]);
    let Form::Derived(closure) = input.form().expect("a derived node") else { panic!("not a derived node") };
    let params: Vec<String> = closure.inputs.iter().map(|pat: &syn::Pat| pat.to_token_stream().to_string()).collect();
    assert_eq!(params, ["count : u32", "color", "b"]);
}

#[test]
fn a_closure_depends_on_a_nodes_state_and_error_as_written() {
    let input: NodeInput =
        parsed("|a, a.node.state(), b.node.error() as failure, b.c.node.state() as c, d.e.node.error()| 1");
    let paths: Vec<String> =
        input.paths.iter().map(|path: &DepPath| format!("{} {}", path.key(), path.binding())).collect();
    assert_eq!(paths, ["a.node.state() a", "b.node.error() failure", "b.c.node.state() c", "d.e.node.error() d"]);
    assert_eq!(input.plain_params, Some(vec!["a".to_owned()]));
    // The node itself is no dependency, nor another method of it, nor a path written twice.
    for refused in ["|a.node| 1", "|a.node.get()| 1", "|a.node.state(1)| 1", "|a.node.state(), a.node.state()| 1"] {
        assert!(syn::parse_str::<NodeInput>(refused).is_err(), "`{refused}`");
    }
}

#[test]
fn a_dependency_is_a_path_of_any_length_under_any_name() {
    let input: NodeInput =
        parsed("|a as b, b as a, form.pos.x, form.pos.y as y, form.pos.node.state() as s, form.pos.x.node.error()| 1");
    let paths: Vec<String> =
        input.paths.iter().map(|path: &DepPath| format!("{} {}", path.key(), path.binding())).collect();
    assert_eq!(
        paths,
        ["a b", "b a", "form.pos.x form", "form.pos.y y", "form.pos.node.state() s", "form.pos.x.node.error() form"]
    );
    assert_eq!(input.plain_params, Some(Vec::new()));
    let refused: [(&str, &str); 9] = [
        ("|a, a as b| 1", "each once"),
        ("|a.b, a.b as c| 1", "each once"),
        ("|a, b as a| 1", "two dependencies are named `a`"),
        ("|a as c, b as c| 1", "two dependencies are named `c`"),
        ("|a.b as c, c.d| 1", "two dependencies are named `c`"),
        ("|a as b: u32| 1", "only a plain name takes a type"),
        ("|a: u32 as b| 1", "only a plain name takes a type"),
        ("|a.b.node| 1", "a handle's `node` is the node itself"),
        ("|a.node.state().b| 1", "each once"),
    ];
    for (input, expected) in refused {
        let error: String = syn::parse_str::<NodeInput>(input).err().expect(input).to_string();
        assert!(error.contains(expected), "`{input}`: {error}");
    }
}

#[test]
fn a_closure_binds_its_parameters_once_more_in_order() {
    let input: NodeInput = parsed("|count: u32, b.c as color, b.d| *count.get()");
    let Form::Derived(closure) = input.form().expect("a derived node") else { panic!("not a derived node") };
    let params: Vec<String> = closure.inputs.iter().map(|pat: &syn::Pat| pat.to_token_stream().to_string()).collect();
    assert_eq!(params, ["count : u32", "color", "b"]);
}

#[test]
fn outputs_fields_and_options_keep_what_was_written() {
    let input: NodeInput = parsed("(a { init: 0, no_equals }, b { equals: f }) { emit { a: 1 } }, { disposed: KEEP }");
    let Some(HostForm::Source(outputs, _)) = &input.hosted else { panic!("not a source host-node") };
    assert_eq!(names(outputs), ["a", "b"]);
    assert!(outputs[0].init.is_some() && outputs[0].no_equals && outputs[1].equals.is_some());
    let options: Vec<String> = input.options.iter().map(|option: &OptionArg| option.name.to_string()).collect();
    assert_eq!(options, ["disposed"]);

    let input: NodeInput = parsed("x: 0, y: |x| *x.get() + 1, { no_equals, }");
    let Some(HostForm::Fields(fields)) = &input.hosted else { panic!("not a node of fields") };
    let forms: Vec<(String, String)> =
        fields.iter().map(|field: &FieldSpec| (field.name.to_string(), field.form.to_string())).collect();
    assert_eq!(forms, [("x".to_owned(), "0".to_owned()), ("y".to_owned(), "| x | * x . get () + 1".to_owned())]);
    assert!(input.options.iter().all(|option: &OptionArg| option.value.is_none()));
}

#[test]
fn a_fields_options_join_the_input_of_its_own_node() {
    let forms = |src: &str| -> Vec<String> {
        fields_of(src).into_iter().map(|(.., form): (String, String, String, String)| form).collect()
    };
    assert_eq!(forms("x: 0 { no_equals }, y: 1, { key: 2 }"), ["0 , { no_equals }", "1"]);
    assert_eq!(forms("x: vec!{1} { no_equals }"), ["vec ! { 1 } , { no_equals }"]);
    assert_eq!(forms("x: vec!{1}, y: Vec::<u8>::new() {}"), ["vec ! { 1 }", "Vec ::< u8 >:: new () , { }"]);
    assert_eq!(forms("x: LIMIT { no_equals }, y: LIMIT"), ["LIMIT , { no_equals }", "LIMIT"]);
    assert_eq!(forms("x: 0, y: |x| *x.get() { init: 1 }"), ["0", "| x | * x . get () , { init : 1 }"]);
    assert_eq!(forms("y: |x| { 1 } { no_equals }"), ["| x | { 1 } , { no_equals }"]);
    assert_eq!(forms("y: |x| limit { no_equals }"), ["| x | limit , { no_equals }"]);
    assert_eq!(forms("y: |x| low { emit { low: 1 } } { key: 1 }"), ["| x | low { emit { low : 1 } } , { key : 1 }"]);
    assert_eq!(forms("y: |x| -> u32 { 1 } { key: 1 }"), ["| x | -> u32 { 1 } , { key : 1 }"]);
    assert_eq!(forms("y: (a, b) { } { key: 1 }"), ["(a , b) { } , { key : 1 }"]);
    assert_eq!(forms("y: unsafe { f() } { key: 1 }"), ["unsafe { f () } , { key : 1 }"]);
    assert_eq!(forms("y: if a { 1 } else { 2 } { key: 1 }"), ["if a { 1 } else { 2 } , { key : 1 }"]);
    assert_eq!(forms("y: (Point { x: 1 }), z: f(Point { x: 1 })"), ["(Point { x : 1 })", "f (Point { x : 1 })"]);
}

/// What isn't a list of outputs is a value, and so is a name before braces that hold options.
#[test]
fn a_field_in_parentheses_is_a_value_unless_it_lists_outputs() {
    let values: &[(&str, &str)] = &[
        ("(Point { x: 1 }) { no_equals }", "(Point { x : 1 }) , { no_equals }"),
        ("(n + 1) { no_equals }", "(n + 1) , { no_equals }"),
        ("(1u32..4) { key: 1 }", "(1u32 .. 4) , { key : 1 }"),
        ("(shapes::LIMIT) { no_equals }", "(shapes :: LIMIT) , { no_equals }"),
        ("(n) { no_equals }", "(n) , { no_equals }"),
        ("(a, b) { no_equals }", "(a , b) , { no_equals }"),
        ("() { no_equals }", "() , { no_equals }"),
        ("|a| (*a.get()) { no_equals }", "| a | (* a . get ()) , { no_equals }"),
        ("|a| (n) { no_equals }", "| a | (n) , { no_equals }"),
    ];
    let hosts: &[&str] = &[
        "(n) { emit { n : 1 } }",
        "(a , b) { }",
        "(n : u8) { }",
        "(pub n) { }",
        "(n { no_equals }) { f () }",
        "(n) async { }",
        "| a | (n) { emit { n : 1 } }",
    ];
    let kept = |src: &str| -> String { fields_of(&format!("x: {src}")).remove(0).3 };
    for (src, expected) in values {
        assert_eq!(kept(src), *expected, "`{src}`");
    }
    for src in hosts {
        assert_eq!(kept(src), *src, "`{src}`");
    }
}

#[test]
fn one_output_takes_its_options_without_parentheses() {
    // One group in braces is the body, or a field's options where it holds nothing else; before a body, the output's.
    for (alone, listed) in [
        ("|x| out { init: 0 } { emit { out: 1 } }", "|x| (out { init: 0 }) { emit { out: 1 } }"),
        ("|x| out: u32 { init: 0 } { emit { out: 1 } }", "|x| (out: u32 { init: 0 }) { emit { out: 1 } }"),
        ("|x| pub out { no_equals } { *x.get() }", "|x| (pub out { no_equals }) { *x.get() }"),
        ("|x| -> u8 out { no_equals } { 1 }, { key: 1 }", "|x| -> u8 (out { no_equals }) { 1 }, { key: 1 }"),
        ("|x| out: u32 { emit { out: 1 } }", "|x| (out: u32) { emit { out: 1 } }"),
        ("|x| out {}", "|x| (out) {}"),
    ] {
        assert_eq!(outputs_of(alone), outputs_of(listed), "`{alone}`");
        assert_eq!(parsed(alone).options.len(), parsed(listed).options.len(), "`{alone}`");
    }
    let hosted: NodeInput = parsed("|x| out { init: 0, resilience: NONE } { 1 }");
    let Some(HostForm::Derived(outputs)) = &hosted.hosted else { panic!("a derived host-node") };
    assert!(outputs[0].init.is_some() && outputs[0].resilience.is_some());
    let forms: Vec<(String, String, String, String)> =
        fields_of("a: |x| out { init: 0 } { 1 } { key: 1 }, b: |x| limit { no_equals }, c: |x| low { f() } { key: 1 }");
    let forms: Vec<&str> = forms.iter().map(|field: &(String, String, String, String)| field.3.as_str()).collect();
    assert_eq!(
        forms,
        [
            "| x | out { init : 0 } { 1 } , { key : 1 }",
            "| x | limit , { no_equals }",
            "| x | low { f () } , { key : 1 }"
        ]
    );
    assert!(error("|x| out { inti: 0 } { 1 }").contains("`inti` is not an output's option"));
    assert!(error("|x| out { key: 0 } { 1 }").contains("`key` is not an output's option"));
    assert!(error("|x| Point { x: 0 }").contains("struct literal"));
}

#[test]
fn parsing_refuses_what_no_form_can_hold() {
    let cases: &[(&str, &str)] = &[
        ("|__lithia_deps| 0", "names starting with `__lithia` are node!'s own"),
        ("|count, count| 0", lithia_parsing::diagnostics::PARAM),
        ("|a.b.c, a.b.c| 0", lithia_parsing::diagnostics::PARAM),
        ("(a, a) { }", "output `a` is named twice"),
        ("(a { init: 0, init: 1 }) { }", "`init` is not an output's option here"),
        ("x: 0, x: 1", "field `x` is named twice"),
        // A raw name is the name without `r#`, as a struct's field is.
        ("(r#high, high) { }", "output `high` is named twice"),
        ("r#x: 0, x: 1", "field `x` is named twice"),
        ("0, (1, 2)", "expected options in braces, `{ name: value, … }`"),
        ("0, { equals: f }, 1", "options come last, in one group in braces"),
        ("0, { equals: f }, { no_equals }", "options come last, in one group in braces"),
        ("0, { equals = f }", "options in braces are written `name: value`, as `equals: f`"),
        ("x: 0 { no_equals } { key: 1 }", lithia_parsing::diagnostics::NOT_LAST),
        ("x: node!(0) { no_equals }", lithia_parsing::diagnostics::OPTIONS_AFTER_NODE),
        ("x: lithia::node!(0) {}", lithia_parsing::diagnostics::OPTIONS_AFTER_NODE),
        ("x: 0 { equals = f }", "options in braces are written `name: value`, as `equals: f`"),
        ("p: Point { x: 1 }", "braces after a field's value hold its options"),
        ("p: shapes::Empty {}", "braces after a field's value hold its options"),
        ("p: a + Point { x: 1 }", "braces after a field's value hold its options"),
        ("p: |a| shapes::Point { x: 1 }", "braces after a field's value hold its options"),
        ("|a { disposed: MASK }| 0", lithia_parsing::diagnostics::DEPENDENCY_OPTIONS),
        ("|a.b as c { disposed: MASK }| 0", lithia_parsing::diagnostics::DEPENDENCY_OPTIONS),
        ("0, { lithia::eq }", "expected `:` and the value of `lithia`"),
        // An output's option says how to write it as a node's does.
        ("(a { equals = f }) { }", "options in braces are written `name: value`, as `equals: f`"),
        ("(a: u8 { init = 0 }) { }", "options in braces are written `name: value`, as `init: 0`"),
    ];
    for (src, expected) in cases {
        let message: String = error(src);
        assert!(message.starts_with(expected), "`{src}` gave `{message}`");
    }
}

#[test]
fn a_field_or_an_output_named_node_is_refused_in_every_form_that_declares_one() {
    let (field, output): (String, String) =
        (lithia_parsing::diagnostics::reserved_name("field"), lithia_parsing::diagnostics::reserved_name("output"));
    let cases: &[(&str, &String)] = &[
        ("node: 1, w: 2", &field),
        ("w: 2, r#node: 3", &field),
        ("pub node: u32 = 1", &field),
        ("|n| (low, node) { }", &output),
        ("|n| node { }", &output),
        ("|n| r#node { }", &output),
        ("|n| pub node: u32 { }", &output),
        ("|n| -> u8 node { 0 }", &output),
        ("|n| -> u8 (node: u32 { init: 0 }) { 0 }", &output),
        ("(low, node) { }", &output),
        ("(node) async { }", &output),
    ];
    for (src, expected) in cases {
        assert_eq!(&error(src), *expected, "`{src}`");
    }
    // A plain local binding is no field: a dependency renamed `node`, or the parameter itself.
    for allowed in ["|node| *node.get()", "|b.c as node| 1"] {
        let _ = parsed(allowed);
    }
}

#[test]
fn a_named_types_field_refused_for_a_sub_node_named_node_is_a_sub_graph_still() {
    // Its `node!` refuses the name, so the layout neither asks the field's type nor takes it for a source node.
    assert_eq!(roles("a: 1, b: node!(node: 2), c: node!(|a| node { }), d: node!(x: 3, x: 4)"), "SGGS");
}

#[test]
fn options_outside_braces_are_refused_with_their_spelling_in_braces() {
    let cases: &[(&str, &str)] = &[
        ("0, equals = f", "write options in braces: `{ equals: f }`"),
        ("0, no_equals", "write options in braces: `{ no_equals }`"),
        ("|a| *a.get(), key = k, batches = WHOLE", "write options in braces: `{ key: k, batches: WHOLE }`"),
        ("x: 0, y: 1, disposed = MASK", "write options in braces: `{ disposed: MASK }`"),
        ("0, { no_equals }, disposed = MASK", "write options in braces: `{ disposed: MASK }`"),
        ("0, key = |a, b| (a.0, b.id, b.version, b.group, b.name)", "write options in braces: `{ key: … }`"),
        ("0, equals = lithia::eq", "write options in braces: `{ equals: lithia::eq }`"),
        (
            "fetch(7), init = User::guest(), key = &rows[-1].id",
            "write options in braces: `{ init: User::guest(), key: &rows[-1].id }`",
        ),
        (
            "0, init = vec![1, 2], equals = |a: &u32, b: &u32| a == b",
            "write options in braces: `{ init: vec![1, 2], equals: … }`",
        ),
        ("0, key = (a.0, b) + 1", "write options in braces: `{ key: … }`"),
        ("0, { equals = lithia::eq }", "options in braces are written `name: value`, as `equals: lithia::eq`"),
    ];
    for (src, expected) in cases {
        assert_eq!(error(src), *expected, "`{src}`");
    }
}

#[test]
fn hidden_options_pass_only_where_an_expansion_wrote_them() {
    // What a user writes stands in the text under its span; what an expansion writes does not (spec §3.2).
    let own: &str = "names starting with `__lithia` are node!'s own";
    for option in lithia_parsing::input::HIDDEN_OPTIONS {
        let written: String = format!("5u32, {{ {option}: x }}");
        let refused: syn::Result<NodeInput> = syn::parse_str(&written);
        assert!(refused.is_err_and(|error: syn::Error| error.to_string() == own), "{written}");
        let name: Ident = Ident::new(option, proc_macro2::Span::call_site());
        assert!(syn::parse2::<NodeInput>(quote::quote!(5u32, { #name: x })).is_ok(), "{option}");
    }
    let other: syn::Result<NodeInput> = syn::parse2(quote::quote!(5u32, { __lithia_other: x }));
    assert!(other.is_err_and(|error: syn::Error| error.to_string() == own));
}

#[test]
fn internal_names_are_told_apart() {
    let internal =
        |name: &str| -> bool { lithia_parsing::input::is_internal(&syn::parse_str::<Ident>(name).expect("a name")) };
    assert!(internal("__lithia_y") && internal("__LITHIA_SITE") && internal("r#__lithia_x"));
    assert!(!internal("lithia") && !internal("_lithia"));
}

/// A visibility as written, or `""` for none.
fn spelled_vis(vis: &Visibility) -> String {
    vis.to_token_stream().to_string()
}

/// A type as written, or `""` for none.
fn spelled_type(ty: Option<&Type>) -> String {
    ty.map(|ty: &Type| ty.to_token_stream().to_string()).unwrap_or_default()
}

/// Each output of a host-node form: its visibility, name and type.
fn outputs_of(src: &str) -> Vec<(String, String, String)> {
    let input: NodeInput = parsed(src);
    let outputs: &[OutputSpec] = input.hosted.as_ref().and_then(HostForm::outputs).expect("outputs");
    outputs
        .iter()
        .map(|output: &OutputSpec| -> (String, String, String) {
            (spelled_vis(&output.vis), output.name.to_string(), spelled_type(output.ty.as_ref()))
        })
        .collect()
}

/// Each field of a node of fields: its visibility, name, type and form.
fn fields_of(src: &str) -> Vec<(String, String, String, String)> {
    let input: NodeInput = parsed(src);
    let Some(HostForm::Fields(fields)) = &input.hosted else { panic!("`{src}` is no node of fields") };
    fields
        .iter()
        .map(|field: &FieldSpec| -> (String, String, String, String) {
            let ty: String = spelled_type(field.ty.as_ref());
            (spelled_vis(&field.vis), field.name.to_string(), ty, field.form.to_string())
        })
        .collect()
}

/// Owned copies of `(visibility, name, type)` triples, to compare with `outputs_of`.
fn triples(parts: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    parts
        .iter()
        .map(|(vis, name, ty): &(&str, &str, &str)| (vis.to_string(), name.to_string(), ty.to_string()))
        .collect()
}

#[test]
fn typed_outputs_keep_their_types_and_options() {
    let outputs: Vec<(String, String, String)> = outputs_of("(x: u32 { init: 0 }, y: f32, z) { emit { x: 1 } }");
    assert_eq!(outputs, triples(&[("", "x", "u32"), ("", "y", "f32"), ("", "z", "")]));

    let input: NodeInput = parsed("(x: Vec<u32> { init: vec![], equals: f }, y: u8 { no_equals }) { }");
    let outputs: &[OutputSpec] = input.hosted.as_ref().and_then(HostForm::outputs).expect("outputs");
    assert_eq!(spelled_type(outputs[0].ty.as_ref()), "Vec < u32 >");
    assert!(outputs[0].init.is_some() && outputs[0].equals.is_some() && outputs[1].no_equals);

    let single: Vec<(String, String, String)> = outputs_of("|n| next: u64 { emit { next: 1 } }");
    assert_eq!(single, triples(&[("", "next", "u64")]));
}

#[test]
fn visibilities_go_on_fields_and_outputs() {
    let outputs: Vec<(String, String, String)> =
        outputs_of("|n| (pub x, pub(crate) y: u8, pub(in crate::a) z { init: 0 }, w) { emit { x: 1 } }");
    let expected: Vec<(String, String, String)> =
        triples(&[("pub", "x", ""), ("pub (crate)", "y", "u8"), ("pub (in crate :: a)", "z", ""), ("", "w", "")]);
    assert_eq!(outputs, expected);

    let single: Vec<(String, String, String)> = outputs_of("|n| pub(super) next { emit { next: 1 } }");
    assert_eq!(single, triples(&[("pub (super)", "next", "")]));

    let fields: Vec<(String, String, String, String)> =
        fields_of("pub w: 2, pub(super) h: u8 = 3, d: 1, { no_equals }");
    let expected: Vec<(String, String, String, String)> = vec![
        ("pub".to_owned(), "w".to_owned(), String::new(), "2".to_owned()),
        ("pub (super)".to_owned(), "h".to_owned(), "u8".to_owned(), "3".to_owned()),
        (String::new(), "d".to_owned(), String::new(), "1".to_owned()),
    ];
    assert_eq!(fields, expected);
}

#[test]
fn a_field_is_typed_where_a_type_parses_before_a_top_level_assignment() {
    let cases: &[(&str, &str, &str)] = &[
        ("w: u32 = 2", "u32", "2"),
        ("h: 3u32", "", "3u32"),
        ("x: a = b", "a", "b"),
        ("x: Vec<u32> = vec![]", "Vec < u32 >", "vec ! []"),
        ("x: (u32, u32) = (1, 2)", "(u32 , u32)", "(1 , 2)"),
        ("x: u64 = |w| *w.get() * 2", "u64", "| w | * w . get () * 2"),
        ("x: a == b", "", "a == b"),
        ("x: (a, b)", "", "(a , b)"),
        ("x: (a, b) { emit { a: 1, b: 2 } }", "", "(a , b) { emit { a : 1 , b : 2 } }"),
        ("x: (Point { x: 1 })", "", "(Point { x : 1 })"),
        ("x: &y", "", "& y"),
        ("x: compute", "", "compute"),
    ];
    for (src, ty, form) in cases {
        let fields: Vec<(String, String, String, String)> = fields_of(src);
        assert_eq!((fields[0].2.as_str(), fields[0].3.as_str()), (*ty, *form), "`{src}`");
    }
}

#[test]
fn visibilities_and_types_are_refused_where_none_is_taken() {
    let cases: &[(&str, &str)] = &[
        ("|pub n| *n.get()", lithia_parsing::diagnostics::NO_VISIBILITY),
        ("|n, pub(crate) m| *n.get()", lithia_parsing::diagnostics::NO_VISIBILITY),
        ("0, { pub equals: f }", lithia_parsing::diagnostics::NO_VISIBILITY),
        ("(low { pub init: 0 }) { }", lithia_parsing::diagnostics::NO_VISIBILITY),
        ("|b.c: u32| 0", lithia_parsing::diagnostics::TYPED_PATH),
        ("|b.c as d: u32| 0", lithia_parsing::diagnostics::TYPED_PATH),
        ("|n| (x: 2) { }", "expected the output's type after `:`"),
        ("(w: 2, h: 3) { }", "a node of fields has no body of its own"),
        ("(w: u32 = 2) { }", "a node of fields has no body of its own"),
        ("(pub w: 2) { }", "a node of fields has no body of its own"),
    ];
    for (src, expected) in cases {
        let message: String = error(src);
        assert!(message.starts_with(expected), "`{src}` gave `{message}`");
    }
}

/// The node's own type, its outputs' names and the body's statement count, of a derived form.
fn host_of(src: &str) -> (String, Vec<String>) {
    let input: NodeInput = parsed(src);
    let outputs: Vec<String> = input.hosted.as_ref().and_then(HostForm::outputs).map(names).unwrap_or_default();
    (spelled_type(input.ty.as_ref()), outputs)
}

#[test]
fn the_nodes_own_type_follows_its_parameters() {
    let cases: &[(&str, &str, &[&str])] = &[
        ("|a| -> u32 (x, y) { emit { x: 1, y: 2 }; 3 }", "u32", &["x", "y"]),
        ("|a| -> (u32, u32) (x) { (1, 2) }", "(u32 , u32)", &["x"]),
        ("|a| -> Vec<u8> (pub x: u64 { init: 0 }) { vec![] }", "Vec < u8 >", &["x"]),
        ("|a| -> fn() -> u32 (x) { f }", "fn () -> u32", &["x"]),
        ("async |a| -> u32 (x) { 3 }", "u32", &["x"]),
        ("async move |a| -> &'static str (x) { \"hi\" }", "& 'static str", &["x"]),
        ("|a| -> u32 x { 3 }", "u32", &["x"]),
        ("|a| -> u32 pub x: u64 { 3 }", "u32", &["x"]),
        ("|a| -> std::time::Duration (x) { d }", "std :: time :: Duration", &["x"]),
        ("|a| -> std::time::Duration x { d }", "std :: time :: Duration", &["x"]),
        ("|a| -> (u32, u32) x { (1, 2) }", "(u32 , u32)", &["x"]),
        ("|a| -> Vec<u8> x { vec![] }", "Vec < u8 >", &["x"]),
        ("|a| -> &dyn Fn (u32) { f }", "& dyn Fn (u32)", &[]),
        ("|a| -> u32 { 3 }", "u32", &[]),
        ("|a| (x) { 3 }", "", &["x"]),
        ("|a| ::core::convert::identity(1)", "", &[]),
    ];
    for (src, ty, outputs) in cases {
        let expected: (String, Vec<String>) =
            ((*ty).to_owned(), outputs.iter().map(|o: &&str| (*o).to_owned()).collect());
        assert_eq!(host_of(src), expected, "{src}");
    }
    assert_eq!(form("|a| -> u32 { 3 }"), "derived");
    assert_eq!(form("|a| -> u32 (x) { 3 }, { disposed: MASK }"), "derived");
}

#[test]
fn the_nodes_own_type_takes_a_block_and_a_type() {
    let body: &str = "after the node's own type come its outputs and a block, or a block";
    for src in [
        "|a| -> u32 *a.get()",
        "|a| -> u32 a + 1",
        "|a| -> Vec<u8> (x)",
        "|a| -> u32",
        "|a| -> u32 x",
        "|a| -> u32: u32 { 1 }",
    ] {
        assert!(error(src).contains(body), "{src}: {}", error(src));
    }
    assert!(error("|a| -> Point { x: 1 }").contains("written in its block"));
    assert!(error("|a| -> u32 x { y: 1 }").contains("written in its block"));
    // A type in parentheses is a type: `(x)` is `x`, followed by a block.
    assert_eq!(host_of("|a| -> (x) { 1 }"), ("(x)".to_owned(), Vec::new()));
}

/// The role of each field of `src`, a node of fields: `S`ource, `D`erived, `A`ccessor, `G`raph or `N`amed.
fn roles(src: &str) -> String {
    let layout: lithia_parsing::layout::Layout = parsed(src).layout().expect("a sub-graph");
    layout
        .subs
        .iter()
        .map(|sub: &lithia_parsing::layout::SubNodeSpec| match sub.role {
            lithia_parsing::layout::Role::Source => 'S',
            lithia_parsing::layout::Role::Derived => 'D',
            lithia_parsing::layout::Role::Accessor => 'A',
            lithia_parsing::layout::Role::Graph(_) => 'G',
            lithia_parsing::layout::Role::Named(_) => 'N',
        })
        .collect()
}

#[test]
fn a_named_types_fields_take_the_handle_their_form_makes() {
    let fields: &str = "a: 1, b: |a| *a.get(), c: async move |a| 1, d: async { 2 }, e: a.accessor(), \
                        f: node!(3), g: node!(|a| 4), h: node!(a.accessor()), i: node!(x: 1), \
                        j: |a| (o) { emit { o: 1 } }, k: (o) { emit { o: 1 } }, l: lithia::node!(|a| -> u8 { 5 }), \
                        m: make(), n: (|| 6)";
    assert_eq!(roles(fields), "SDDSASDAGGGDSS");
    let derived: lithia_parsing::layout::Layout =
        parsed("|n| -> u64 (pub a: u32, b) { }").layout().expect("a sub-graph");
    assert!(matches!(derived.host, lithia_parsing::layout::Role::Derived));
    assert_eq!(derived.host_ty.to_token_stream().to_string(), "u64");
    assert!(
        derived
            .subs
            .iter()
            .all(|sub: &lithia_parsing::layout::SubNodeSpec| matches!(sub.role, lithia_parsing::layout::Role::Derived))
    );
    let source: lithia_parsing::layout::Layout = parsed("(a: u32) async { }").layout().expect("a sub-graph");
    assert!(matches!(
        (&source.host, &source.subs[0].role),
        (lithia_parsing::layout::Role::Source, lithia_parsing::layout::Role::Source)
    ));
    assert_eq!(source.host_ty.to_token_stream().to_string(), "()");
    assert!(parsed("|n| *n.get()").layout().is_none());
    assert!(parsed("5").layout().is_none());
}

#[test]
fn only_lithias_node_makes_a_field_a_sub_graph() {
    // Another crate's `node!` is a value of a macro, which makes a source node (spec §4.3).
    assert_eq!(roles("a: node!(pub w: u32 = 1), b: ::lithia::node!(w: 1), c: other::node!(pub w: u32 = 1)"), "GGS");
    assert_eq!(roles("a: node!(|x| (o) { emit { o: 1 } }), b: other::node!(|x| (o) { emit { o: 1 } })"), "GS");
}

#[test]
fn nested_types_are_named_by_their_field_and_module() {
    let module = |name: &str| -> String { lithia_parsing::names::module_name(name).to_string() };
    assert_eq!(
        [module("Pos"), module("HttpServer"), module("HTTPServer"), module("Vec3D")],
        ["pos", "http_server", "http_server", "vec3_d"]
    );
    assert_eq!([module("Type"), module("Crate"), module("Self_")], ["r#type", "crate_", "self_"]);
    let field: Ident = syn::parse_str("r#inner_size").expect("an identifier");
    assert_eq!(lithia_parsing::names::nested_name(&field).expect("a name").to_string(), "InnerSize");
    let none = |name: &str| -> String {
        lithia_parsing::names::nested_name(&syn::parse_str(name).expect("an identifier")).expect_err("no type name")
    };
    assert_eq!(none("self_"), "`self_` is `Self` in PascalCase, which Rust reserves");
    assert_eq!(none("__"), "`__` is empty in PascalCase");
}

#[test]
fn the_type_option_joins_any_options_given() {
    let typed = |src: &str| -> String {
        let tokens: proc_macro2::TokenStream = src.parse().expect("tokens");
        lithia_parsing::layout::with_type(tokens, &quote::quote!(pos::Size)).to_string()
    };
    assert_eq!(typed("w: 1"), "w : 1 , { __lithia_type : pos :: Size }");
    assert_eq!(typed("w: 1,"), "w : 1 , { __lithia_type : pos :: Size }");
    assert_eq!(typed("w: 1, { disposed: MASK }"), "w : 1 , { __lithia_type : pos :: Size , disposed : MASK }");
    assert_eq!(typed("w: 1 { key: 2 }"), "w : 1 { key : 2 } , { __lithia_type : pos :: Size }");
    assert_eq!(typed("w: 1, {}"), "w : 1 , { __lithia_type : pos :: Size }");
    assert_eq!(typed("|x| (a) { emit { a: 1 } }"), "| x | (a) { emit { a : 1 } } , { __lithia_type : pos :: Size }");
    // The option the expansion writes is its own, which only an expansion's tokens pass (spec §3.2).
    let tokens: proc_macro2::TokenStream = "w: 1, { disposed: MASK }".parse().expect("tokens");
    let input: NodeInput =
        syn::parse2(lithia_parsing::layout::with_type(tokens, &quote::quote!(pos::Size))).expect("parses");
    assert_eq!(input.options.len(), 2);
}
