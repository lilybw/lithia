// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The messages of `node!` and `types!()` that [spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors) lists,
//! each from typed arguments, and the one way a message shows a place, `file:line:column`.

use std::path::Path;

use crate::site::{CollidingSite, Declaration, Mismatch, MissingTypesCause, NamedTypeInfo, Position, TakenName};

/// A place in a file as every message shows it, `file:line:column`, which editors follow; `line:column` where the
/// file is not known ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn place(file: &str, at: Position) -> String {
    match file {
        "" => format!("{}:{}", at.line, at.column),
        _ => format!("{file}:{}:{}", at.line, at.column),
    }
}

/// A file as messages show it: as rustc names it, from the directory it runs in where the file is below it.
pub fn shown_file(path: &Path) -> String {
    match std::env::current_dir() {
        Ok(dir) if path.starts_with(&dir) => path.strip_prefix(&dir).unwrap_or(path).display().to_string(),
        _ => path.display().to_string(),
    }
}

/// Why the field `field`, without `r#`, names no type: `pascal`, its name in PascalCase, is empty or `Self`.
pub fn no_type_name(field: &str, pascal: &str) -> String {
    match pascal {
        "" => format!("`{field}` is empty in PascalCase"),
        _ => format!("`{field}` is `{pascal}` in PascalCase, which Rust reserves"),
    }
}

/// Why a body may not `yield`, and what publishes values instead: its emits, or the value it returns ([spec §3.6],
/// [§4.6]).
///
/// [spec §3.6]: https://lilybw.com/lithia/spec/#36-bodies-items-and-changes
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub const YIELD_NOT_SUPPORTED: &str = "node! does not support `yield`: to publish values as a body goes, write \
                                       `emit { node: value }`, or name the node's outputs in it; the value a body \
                                       returns is its last item";

/// The message for an `emit` in a value that is no body ([spec §3.6], [§4.6]); `lithia::emit!` says the same.
///
/// [spec §3.6]: https://lilybw.com/lithia/spec/#36-bodies-items-and-changes
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub const EMIT_OUTSIDE_A_BODY: &str =
    "`emit` writes a node's own value, `node`, and its outputs, and works only in the body of its node!";

/// The message for a `?`, `return`, `break` or `continue` in a source node's value that would leave the function around
/// `node!` ([spec §3.1](https://lilybw.com/lithia/spec/#31-node)).
pub const LEAVES_THE_DECLARATION: &str = "this value is the node's to compute, so nothing in it can leave the function around `node!`; compute it before: `let value = …; node!(value)`";

/// The message for an `emit` of `name`, which is none of the node's `outputs`
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn no_such_output(name: &str, outputs: &[String]) -> String {
    match outputs {
        [] => format!(
            "`{name}` is not an output of this node, which declares none; `emit {{ node: value }}` writes its own value"
        ),
        _ => {
            let names: Vec<String> = outputs.iter().map(|output: &String| format!("`{output}`")).collect();
            format!("`{name}` is not an output of this node; its outputs are {}", names.join(", "))
        }
    }
}

/// The message for an `emit` of `node` in a named sub-graph whose host-node's type is not written, which holds `()`
/// ([spec §4.3], [§4.6]); a `source` host-node has no place to write one.
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub fn emit_of_a_unit_host(source: bool) -> &'static str {
    match source {
        false => {
            "a named sub-graph's host-node holds `()` unless its type is written: write it after the parameters, as \
             `|n| -> T (…)`, to emit `node`"
        }
        true => {
            "a named sub-graph's source host-node holds `()`, so its body emits no `node`; give the value an output of \
             its own, or leave the `let` unannotated"
        }
    }
}

/// Who reports a name a named site's types take: `types!()`, of the `node!` at a place, or that `node!` itself.
#[derive(Clone, Copy, Debug)]
pub enum MessageSource<'a> {
    /// `types!()`, of the `node!` at this place.
    Types(&'a str),
    /// The `node!` itself.
    Node,
}

impl MessageSource<'_> {
    /// What generates the type, as the message says it: "lithia::types!()" or "lithia".
    fn generator(&self) -> &'static str {
        match self {
            MessageSource::Types(_) => "lithia::types!()",
            MessageSource::Node => "lithia",
        }
    }

    /// The `node!` the message is about: "the `node!` at file:line:column" or "this `node!`".
    pub fn subject(&self) -> String {
        match self {
            MessageSource::Types(at) => format!("the `node!` at {at}"),
            MessageSource::Node => "this `node!`".to_owned(),
        }
    }
}

/// How what names a site's type names the type taken, `Pos` or one of its views' or trait's: "it", or "`Pos`".
pub fn names(taken: &str, by: &str) -> String {
    if taken == by { "it".to_owned() } else { format!("`{by}`") }
}

/// A type a named site generates that its module declares or imports by name, at `item`: `verb` is "declares" or
/// "imports", `declaration` what declares it, for an item or an alias ([spec §4.6]).
///
/// [spec §4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub fn generated_beside(
    speaker: MessageSource<'_>,
    taken: &str,
    namer: &str,
    by: &str,
    verb: &str,
    declaration: Option<&Declaration>,
    item: &str,
) -> String {
    // An item is said with what it is, "the struct `Pos`"; an import as its name.
    let kind: String = match declaration {
        Some(declaration @ (Declaration::Alias(_) | Declaration::Item(_))) => format!("{} ", declaration.what()),
        _ => String::new(),
    };
    format!(
        "{} generates the type `{taken}` for {}, whose {namer} names {}, and this module {verb} {kind}`{taken}` at \
         {item}; rename one of the two",
        speaker.generator(),
        speaker.subject(),
        names(taken, by)
    )
}

/// A type two named sites of a module generate, `taken`: the one `speaker` names, whose `namer` names `by`, and the
/// rival at `rival`, whose `rival_namer` names `rival_by` ([spec §4.6]).
///
/// [spec §4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
#[allow(clippy::too_many_arguments)]
pub fn generated_twice(
    speaker: MessageSource<'_>,
    taken: &str,
    namer: &str,
    by: &str,
    rival: &str,
    rival_namer: &str,
    rival_by: &str,
) -> String {
    let (this, other): (String, String) = (names(taken, by), names(taken, rival_by));
    match speaker {
        MessageSource::Types(at) => format!(
            "lithia::types!() generates the type `{taken}` for two `node!`s of this module: at {rival}, whose \
             {rival_namer} names {other}, and at {at}, whose {namer} names {this}; name one of the two apart"
        ),
        MessageSource::Node => format!(
            "lithia generates the type `{taken}` for this `node!`, whose {namer} names {this}, and for the `node!` at \
             {rival}, whose {rival_namer} names {other}; name one of the two apart"
        ),
    }
}

/// A name two named sites of a module give their types, the earlier at `earlier`
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn named_twice(speaker: MessageSource<'_>, name: &str, earlier: &str) -> String {
    match speaker {
        MessageSource::Types(at) => format!("`{name}` names two `node!`s of this module, at {earlier} and at {at}"),
        MessageSource::Node => format!("`{name}` already names the `node!` at {earlier}; name this one apart"),
    }
}

/// A node path two sub-graphs of a module take, the earlier at `earlier`
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn path_twice(speaker: MessageSource<'_>, path: &str, earlier: &str) -> String {
    match speaker {
        MessageSource::Types(at) => format!(
            "two sub-graphs of this module take the node path `{path}`, at {earlier} and at {at}; bind one by another \
             name"
        ),
        MessageSource::Node => {
            format!("the sub-graph at {earlier} takes this one's node path, `{path}`; bind one by another name")
        }
    }
}

/// Why the module's own alias or import of a named site's type's name takes it, where one does: what it is, where,
/// what names it for `speaker`'s `node!`, and the fix ([spec §4.3], [§4.6]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub fn declared_here(named: &NamedTypeInfo, speaker: MessageSource<'_>) -> Option<String> {
    let taken: &TakenName = named.taken.as_ref().filter(|taken: &&TakenName| taken.name == named.name)?;
    let name: &str = &named.name;
    let naming: String = named.naming(&speaker.subject());
    // Without `types!()` in the module, the fix adds it too.
    let defines = |what: &str| -> String {
        match named.declared {
            true => format!(", and `lithia::types!()` defines {what}"),
            false => format!(" and add `lithia::types!();` among this module's items, which defines {what}"),
        }
    };
    match (&taken.declaration, taken.rival) {
        (Some(Declaration::Alias(target)), CollidingSite::Item(at)) => Some(format!(
            "`{name}` is this module's own type alias of `{target}`, at {}, and {naming} names it: lithia defines \
             the types of nodes itself, so write the handle in place of `{name}`, as {}, or remove the alias{}",
            place(&named.file, at),
            named.in_place(target),
            defines(&format!("`{name}`"))
        )),
        (Some(Declaration::Import(path)), CollidingSite::Import(at)) => {
            // A leaf's handle can stand in its place; a sub-graph's type is built only where its `node!` names it.
            let (why, fix): (&str, String) = match &named.handle {
                Some(handle) => (
                    "lithia defines the types of nodes itself",
                    format!("write the handle in place of `{name}`, as {}", named.in_place(handle)),
                ),
                None => (
                    "lithia defines a sub-graph's type only where its `node!` names it",
                    format!("make `{name}` by the `node!` that names it and call that"),
                ),
            };
            Some(format!(
                "`{name}` is a name this module imports, `{path}`, at {}, and {naming} names it: {why}, so {fix}, \
                 or give the `node!` a name of its own{}",
                place(&named.file, at),
                defines("its type")
            ))
        }
        _ => None,
    }
}

/// Why a named site's module defines no type for it: no `types!()` where `named.missing` says one goes; `what` is
/// "sub-graph" or "node", `or_handle` the fix of writing a leaf's handle in place of its name ([spec §4.3], [§4.6]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub fn no_types(named: &NamedTypeInfo, what: &str, or_handle: &str) -> String {
    let name: &str = &named.name;
    match &named.missing {
        MissingTypesCause::Module => format!(
            "`{name}` names this {what}'s type, which `lithia::types!()` defines for its module; add \
             `lithia::types!();` among this module's items{or_handle}"
        ),
        // A file `include!`d into a module takes that module's types (spec §4.3).
        MissingTypesCause::Includer(at) => format!(
            "`{name}` names this {what}'s type, which `lithia::types!()` defines for the module that includes this \
             file, at {at}; add `lithia::types!();` to that module"
        ),
        MissingTypesCause::Generated => format!(
            "`{name}` names this {what}'s type, which `lithia::types!()` defines for the module that includes this \
             file; add `lithia::types!();` to that module, or to this file"
        ),
        // Each module that includes the file takes its types from its own `types!()` (spec §4.3).
        MissingTypesCause::Includers { lacking, declaring } => format!(
            "`{name}` names this {what}'s type, and two modules include this file: the one at {declaring}, whose \
             `lithia::types!()` defines it, and the one at {lacking}, which calls no `lithia::types!()`; add \
             `lithia::types!();` to that module"
        ),
    }
}

/// Why `types!()` defines nothing where it is given no file, and how rust-analyzer gives it one.
pub const NO_FILE: &str = "lithia::types!() reads its module's file for the sub-graphs it names, and was \
     given no file: rust-analyzer gives a macro its file only under its postcard protocol, with \
     `RUST_ANALYZER_USE_POSTCARD=1` in its environment (in VS Code, `\"rust-analyzer.server.extraEnv\": \
     { \"RUST_ANALYZER_USE_POSTCARD\": \"1\" }`); rustc always gives it, so builds are unaffected";

/// Why a `types!()` inside an item defines nothing.
pub const IN_ITEM: &str = "lithia::types!() stands among its module's items, not inside a function, impl, trait or \
                       `const`: the types it defines are its module's";

/// Why a second `types!()` in a module defines nothing, the first at `first`
/// ([spec §4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn types_again(first: &str) -> String {
    format!(
        "lithia::types!() stands once in a module, and this module calls it at {first} already, which defines the \
         types of all its named sub-graphs"
    )
}

/// Why `types!()` defines nothing in a module that declares the module its types go in, at `item`
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site), [§4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn types_module_taken(item: &str) -> String {
    format!(
        "this module declares `{}` at {item}, the module in which lithia::types!() defines its types; rename it",
        crate::names::TYPES_MODULE
    )
}

/// Why the named sub-graph `name` at `place` cannot have its types: its nested types' module `module` is declared at
/// `item` ([spec §4.3], [§4.6]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub fn nested_module_taken(name: &str, place: &str, module: &str, item: &str) -> String {
    format!(
        "`{name}` at {place} holds sub-graphs, whose types go in the module `{module}`, and this module declares \
         `{module}` at {item}"
    )
}

/// Why `types!()` cannot read the sites of its file, shown as `shown`
/// ([spec §4.3](https://lilybw.com/lithia/spec/#43-site), [§4.6](https://lilybw.com/lithia/spec/#46-compile-errors)).
pub fn types_not_found(why: &crate::site::NotFound, shown: &str) -> String {
    match why {
        crate::site::NotFound::Unread => format!("lithia::types!() could not read its file, {shown}"),
        // syn's reason names what it cannot read, which rustc may accept (spec §4.3).
        crate::site::NotFound::Unparsed { message, at } => format!(
            "lithia::types!() could not parse its file, {shown}, to find the sub-graphs it names: at {}, {message}",
            place(shown, *at)
        ),
        crate::site::NotFound::NoCall => "lithia::types!() is not where its file has it: it stands in a module's own \
                                          source, at item position, not in what another macro writes"
            .to_owned(),
    }
}

/// The message for a parameter that is neither a plain identifier nor a sub-node's path, nor a node's state or error.
pub const PARAM: &str = "dependencies are named by plain identifiers, outputs' paths, and a node's \
                         `.node.state()` or `.node.error()`, each once";

/// The message for two dependencies the body would know by one `name`, `|a, b as a|`.
pub fn bound_twice(name: &str) -> String {
    format!("two dependencies are named `{name}` in the body: give one of them another name with `as`")
}

/// The message for a dependency on a handle's `node` itself, `|b.node|`.
pub const NODE_ITSELF: &str = "a handle's `node` is the node itself: depend on the handle for its value, or on \
                           `.node.state()` or `.node.error()` after it for its state or its error";

/// The message for a visibility on what is no field or output: a dependency or an option.
pub const NO_VISIBILITY: &str = "only fields and outputs take a visibility";

/// The message for a field or an output named `node`, which every handle reserves for its node ([spec §3.3], [§4.6]);
/// `what` is `"field"` or `"output"`. `reserved_name("field")` ends "rename this field".
///
/// [spec §3.3]: https://lilybw.com/lithia/spec/#33-nodes-and-views
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub fn reserved_name(what: &str) -> String {
    format!("lithia reserves `node` for access to a node's state, error and value: rename this {what}")
}

/// The message for a type on a path or beside a new name, `|b.c: T|` and `|b as c: T|`.
pub const TYPED_PATH: &str = "only a plain name takes a type, `|x: T|`: a path and a name given with `as` take none";

/// The message for what follows the node's own type and is neither outputs and a block nor a block.
pub const HOST_BODY: &str =
    "after the node's own type come its outputs and a block, or a block: `|x| -> T (a, b) { … }`, `|x| -> T { … }`";

/// The message for options on a dependency, `|x { … }|`.
pub const DEPENDENCY_OPTIONS: &str = "a dependency takes no options yet; the node's own go in braces after its body";

/// The message for options after a `node!` that is a field's value ([spec §3.2](https://lilybw.com/lithia/spec/#32-options)).
pub const OPTIONS_AFTER_NODE: &str = "this node is made by its own `node!`, which takes its options: `node!(…, { … })`";

/// The message for `{ name }` after what may be a value or outputs, read as options of which `name` has no value.
pub fn option_or_body(name: &str) -> String {
    format!(
        "`{{ {name} }}` is read as options here, and `{name}` needs a value: `{{ {name}: … }}`; to make it a body with outputs before it, write `{{ ({name}) }}`"
    )
}

/// The message for the output `name` that nothing gives a type, which may have been meant as a value and its options.
pub fn untyped_output(name: &str) -> String {
    format!(
        "`{name}` is read as an output here, and the braces after it as the body, which never emits it, so it has no type: emit it, `emit {{ {name}: … }}`, or write its type, `{name}: T`; options after a value are `{{ name: value }}`"
    )
}

/// The message for a struct literal of `path` as a field's value, outside parentheses.
pub fn struct_literal_in_field(path: &syn::Path) -> String {
    let name: String = crate::syntax::spell(quote::quote!(#path));
    format!("braces after a field's value hold its options; write a struct literal in parentheses: `({name} {{ … }})`")
}

/// The message for a struct literal written as a body; `typed` after the node's own type.
pub fn struct_literal(typed: bool) -> &'static str {
    if typed {
        "a struct literal returned from a body is written in its block: `|x| -> T { Name { … } }`"
    } else {
        "a struct literal returned from a body is written in parentheses: `|x| (name { … })`"
    }
}

/// The message for a second group of options, or anything after the group.
pub const NOT_LAST: &str = "options come last, in one group in braces";

/// The message for what is neither a group of options nor an option outside braces.
pub const EXPECTED: &str = "expected options in braces, `{ name: value, … }`; wrap tuple values in parentheses";

/// Attributes on a body's closure or block, which the expansion does not carry over.
pub const DROPPED_ATTRIBUTE: &str =
    "node! does not carry attributes on its closure or block over; put them on the enclosing statement";

/// Why a named site's tokens are not its file's: a macro rewrote them, or a `macro_rules!` body writes the call;
/// `what` is "sub-graph" or "node" ([spec §4.3], [§4.6]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
/// [§4.6]: https://lilybw.com/lithia/spec/#46-compile-errors
pub fn mismatch(Mismatch { name, in_macro, returned }: Mismatch, what: &str) -> String {
    match in_macro {
        Some(rules) => format!(
            "`{name}` cannot name this {what}: it stands in the body of `macro_rules! {rules}`, which \
             `lithia::types!()` does not read; write the `let` that names the type, and its `node!`, where the macro \
             is called, among its input, or leave the `let` unannotated"
        ),
        // A function's value has no `let` to leave unannotated.
        None => format!(
            "`{name}` cannot name this {what}: its tokens are not those its file has here, as where a macro around \
             the call rewrites them, so `lithia::types!()` cannot define its type; write the call where no macro \
             rewrites it{}",
            if returned { "" } else { ", or leave its `let` unannotated" }
        ),
    }
}
