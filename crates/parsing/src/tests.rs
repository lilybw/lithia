// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Each form's syntax tree, and the errors parsing alone gives (spec §3.1, §3.2, §3.7).

use quote::ToTokens;
use syn::Ident;

use crate::{DepPath, FieldSpec, Form, Hosted, NodeInput, OptionArg, OutputSpec};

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
        ("|count| async { 0 }", "refused"),
        ("value = 1", "refused"),
        ("0, { equals: f }", "source"),
        ("Point { x: 1, y: 2 }, { init: Point { x: 0, y: 0 } }", "source"),
        ("(a, b), { no_equals }", "source"),
        ("|n| (a, b), { no_equals }", "derived"),
        ("|n| (a, b) { emit { a: 1, b: 2 } }, { disposed: MASK }", "derived"),
        ("(a) { emit { a: 1 } }, { disposed: MASK }", "source host"),
        ("x: 0, y: 1, { disposed: MASK }", "fields"),
    ];
    for (src, expected) in cases {
        assert_eq!(form(src), *expected, "`{src}`");
    }
}

#[test]
fn a_closure_binds_plain_parameters_then_outputs_paths() {
    let input: NodeInput = parsed("|count: u32, b.c as color, b.d| *count.get()");
    assert_eq!(input.plain, Some(vec!["count".to_owned()]));
    let paths: Vec<String> =
        input.paths.iter().map(|path: &DepPath| format!("{}.{} {}", path.base, path.field, path.binding())).collect();
    assert_eq!(paths, ["b.c color", "b.d b"]);
    let Form::Derived(closure) = input.form().expect("a derived node") else { panic!("not a derived node") };
    let params: Vec<String> = closure.inputs.iter().map(|pat: &syn::Pat| pat.to_token_stream().to_string()).collect();
    assert_eq!(params, ["count : u32", "color", "b"]);
}

#[test]
fn outputs_fields_and_options_keep_what_was_written() {
    let input: NodeInput = parsed("(a { init: 0, no_equals }, b { equals: f }) { emit { a: 1 } }, { disposed: KEEP }");
    let Some(Hosted::Source(outputs, _)) = &input.hosted else { panic!("not a source host-node") };
    assert_eq!(names(outputs), ["a", "b"]);
    assert!(outputs[0].init.is_some() && outputs[0].no_equals && outputs[1].equals.is_some());
    let options: Vec<String> = input.options.iter().map(|option: &OptionArg| option.name.to_string()).collect();
    assert_eq!(options, ["disposed"]);

    let input: NodeInput = parsed("x: 0, y: |x| *x.get() + 1, { no_equals, }");
    let Some(Hosted::Fields(fields)) = &input.hosted else { panic!("not a node of fields") };
    let forms: Vec<(String, String)> =
        fields.iter().map(|field: &FieldSpec| (field.name.to_string(), field.form.to_string())).collect();
    assert_eq!(forms, [("x".to_owned(), "0".to_owned()), ("y".to_owned(), "| x | * x . get () + 1".to_owned())]);
    assert!(input.options.iter().all(|option: &OptionArg| option.value.is_none()));
}

#[test]
fn parsing_refuses_what_no_form_can_hold() {
    let cases: &[(&str, &str)] = &[
        ("|__lithia_deps| 0", "names starting with `__lithia` are node!'s own"),
        ("|count, count| 0", crate::PARAM),
        ("|a.b.c| 0", crate::PARAM),
        ("(a, a) { }", "output `a` is named twice"),
        ("(a { init: 0, init: 1 }) { }", "`init` is not an output's option here"),
        ("x: 0, x: 1", "field `x` is named twice"),
        ("0, (1, 2)", "expected options in braces, `{ name: value, … }`"),
        ("0, { equals: f }, 1", "options come last, in one group in braces"),
        ("0, { equals: f }, { no_equals }", "options come last, in one group in braces"),
        ("0, { equals = f }", "options in braces are written `name: value`, as `equals: f`"),
        ("0, { lithia::eq }", "expected `:` and the value of `lithia`"),
    ];
    for (src, expected) in cases {
        let message: String = error(src);
        assert!(message.starts_with(expected), "`{src}` gave `{message}`");
    }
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
fn internal_names_are_told_apart() {
    let internal = |name: &str| -> bool { crate::is_internal(&syn::parse_str::<Ident>(name).expect("a name")) };
    assert!(internal("__lithia_y") && internal("__LITHIA_SITE") && internal("r#__lithia_x"));
    assert!(!internal("lithia") && !internal("_lithia"));
}
