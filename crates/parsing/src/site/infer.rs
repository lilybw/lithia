// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What each field of a named sub-graph holds, and what a named leaf is, read at the field or the value or
//! found by following its value to the binding the file gives it: the handle and its value's type (spec §4.3).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::{Expr, Lit, Type};

use super::bindings::{self, BindingRoute, Bound, BoundBy, DEPTH, Init, NodeShape, Resolution};
use super::walk::type_text;
use super::{Binding, FileSites, Position};
use crate::diagnostics::place;
use crate::hosted::{FieldSpec, Hosted};
use crate::input::{Form, NodeInput};
use crate::layout::{Role, handle_type, role_of};
use crate::syntax::{spell, ungroup_all, unparen_all};

/// The handle a field's node is held by in a named type, `Pos`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handle {
    /// A source node's handle, `SourceHandle<T>`.
    Source,
    /// A derived node's handle, `DerivedHandle<T>`.
    Derived,
    /// An accessor, `Accessor<T>`.
    Accessor,
    /// A named sub-graph bound elsewhere, `Size`, by its type's path from the site's module: `Size`, or
    /// `other::Size` for one an inline module of the file defines.
    Named(String),
}

/// What a named sub-graph's field holds, or a named leaf, as its file says: at the field or the value, or
/// where its value is bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inferred {
    /// The field's names from the site down, without `r#`: `["size", "w"]` for `w` in the field `size`; empty
    /// for a named leaf, which is the site's node itself.
    pub path: Vec<String>,
    /// The handle its node is held by.
    pub handle: Handle,
    /// Its value's type, as written at the field or where its value is bound; `None` where neither says it.
    pub ty: Option<String>,
    /// The error for a field whose handle or type its file does not say, naming why and the fix.
    pub error: Option<String>,
    /// Whether the type written at the field names a named type, `l: other::Level = …`: its handle and value's
    /// type are that type's, in place of the type written.
    pub named: bool,
}

/// A value's type as found, or why it is not: `None` where nothing was followed to tell.
type Found = Result<String, Option<String>>;

/// What following a value finds.
enum Says {
    /// A node, by its handle, and its value's type.
    Node(Handle, Found),
    /// A plain value, of which `node!` makes a source node, and its type.
    Value(Found),
    /// The unnamed sub-graph a name is bound to, at a position.
    Unnamed(String, Position),
    /// A name followed to where nothing says what it is, why, and how to say it.
    Unsaid(String, Fix),
    /// A binding of a written type lithia knows as no handle, and why that says no node: `node!` of it makes a
    /// source node of that type.
    Typed(String, String),
    /// A form that names nothing to follow, such as a call: the form rule takes it for a source node.
    Unread,
}

/// How a message tells the user to say what a field holds.
#[derive(Clone, Debug)]
enum Fix {
    /// Write the handle's type, `DerivedHandle<T>`, or for a source node its value's.
    Handle,
    /// The earlier field of this name holds a sub-graph, which no other field can hold.
    Bind(String),
    /// The value is a view of the named sub-graph its receiver, spelled so, which the field cannot hold.
    Whole(String),
}

/// A binding as a reason names it, in the file `file`: "`d`, at src/lib.rs:4:9,".
struct Subject<'a> {
    name: &'a str,
    position: Position,
    file: &'a str,
}

impl fmt::Display for Subject<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`, at {},", self.name, place(self.file, self.position))
    }
}

/// The primitive types a binding of which is a plain value: a `node!` of one is a source node of it.
const PRIMITIVES: &[&str] = &[
    "bool", "char", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

/// Fills in what the fields of each named sub-graph site hold, and what each named leaf is, read from its
/// tokens in `streams`.
pub(super) fn fill(sites: &mut FileSites, streams: &HashMap<Position, TokenStream>) {
    let mut filled: Vec<(usize, Vec<Inferred>)> = Vec::new();
    for (index, site) in sites.sites.iter().enumerate() {
        let Some(stream) = streams.get(&site.position) else { continue };
        let Ok(input) = syn::parse2::<NodeInput>(stream.clone()) else { continue };
        let reader: Reader<'_> = Reader { sites, module: &site.module, streams, origin: RefCell::new(String::new()) };
        let mut found: Vec<Inferred> = Vec::new();
        match (&site.named, &site.binding) {
            (Some(name), Binding::Let { name: bound, .. }) if !site.sub_graph => {
                found.push(reader.leaf(&input, name, &format!("let {bound}: SourceHandle<T> = …")));
            }
            // The value its function returns writes the handle as the function's return type (spec §4.3).
            (Some(name), Binding::Returned) if !site.sub_graph => {
                found.push(reader.leaf(&input, name, "-> SourceHandle<T>"));
            }
            _ => reader.fields(&input, &mut Vec::new(), &mut found),
        }
        filled.push((index, found));
    }
    for (index, found) in filled {
        sites.sites[index].inferred = found;
    }
}

/// Reads the fields of the sites of one module.
struct Reader<'a> {
    sites: &'a FileSites,
    module: &'a [String],
    /// Each named site's tokens, by its position, from which a named leaf's type is read where a binding names it.
    streams: &'a HashMap<Position, TokenStream>,
    /// The name the value being read is given by, `made` in `y: made`, which a reason that following went too deep
    /// names (spec §4.6).
    origin: RefCell<String>,
}

impl Reader<'_> {
    /// What each field of `input` holds, and of the nested sub-graphs' fields, each under its `path`.
    fn fields(&self, input: &NodeInput, path: &mut Vec<String>, out: &mut Vec<Inferred>) {
        let Some(Hosted::Fields(fields)) = &input.hosted else { return };
        for field in fields {
            path.push(field.name.unraw().to_string());
            match role_of(&field.form) {
                Role::Graph(tokens) => {
                    if let Ok(inner) = syn::parse2::<NodeInput>(tokens) {
                        self.fields(&inner, path, out);
                    }
                }
                _ => out.push(self.decide(field, path.clone())),
            }
            path.pop();
        }
    }

    /// What one field holds: a handle written at it decides, else its form, followed to its binding.
    fn decide(&self, field: &FieldSpec, path: Vec<String>) -> Inferred {
        let name: String = field.name.unraw().to_string();
        let input: Option<NodeInput> = syn::parse2(field.form.clone()).ok();
        let value: String = match input.as_ref().map(NodeInput::form) {
            Some(Ok(Form::Source(value))) => spelled(value),
            _ => "…".to_owned(),
        };
        let shape: Option<NodeShape> = input.as_ref().map(bindings::shape);
        *self.origin.borrow_mut() = shape.as_ref().and_then(shape_root).unwrap_or_else(|| value.clone());
        // The field's form is its value given by name, which its binding decides, unless it is a `node!` itself.
        let says: Says = match &shape {
            Some(shape) => self.shape(shape, None, 0, false),
            None => Says::Unread,
        };
        let inferred = |handle: Handle, ty: Option<String>, error: Option<String>| -> Inferred {
            Inferred { path: path.clone(), handle, ty, error, named: false }
        };
        let missing = |why: Option<String>, fix: &str| -> Option<String> {
            why.map(|why: String| {
                format!(
                    "`{value}` does not say the type of the field `{name}`'s value: {why}; write it, as \
                     `{name}: {fix} = {value}`"
                )
            })
        };
        // A named type written at the field, `m: Size = …` or `m: other::Size = …`, is what it holds (spec §4.3).
        if let Some(written) = &field.ty
            && let Some(named) = self.named_type(
                written,
                &Subject { name: &name, position: bindings::start(field.name.span()), file: self.sites.file() },
                0,
            )
        {
            let found: Option<Inferred> = match named {
                Says::Node(handle, Ok(ty)) => Some(inferred(handle, Some(ty), None)),
                Says::Node(handle, Err(why)) => Some(inferred(handle, None, missing(why, "T"))),
                _ => None,
            };
            if let Some(found) = found {
                return Inferred { named: true, ..found };
            }
        }
        if let Some(written) = &field.ty
            && let Some((role, param)) = handle_type(written)
        {
            let handle: Handle = handle_of(&role);
            let found: Found = match param {
                Some(param) => Ok(type_text(&param)),
                None => found_in(says),
            };
            let fix: String = format!("{}<T>", spelled_handle(&handle));
            return match found {
                Ok(ty) => inferred(handle, Some(ty), None),
                Err(why) => inferred(handle, None, missing(why, &fix)),
            };
        }
        let written: Option<String> = field.ty.as_ref().map(type_text);
        match (written, says) {
            (written, Says::Unnamed(bound, at)) => {
                let message: String = format!(
                    "the field `{name}` holds `{value}`, the sub-graph at {}, whose type has no name; name it by its \
                     `let`, as `let {bound}: Name = node!(…)`",
                    self.sites.place(at)
                );
                inferred(Handle::Source, written, Some(message))
            }
            (Some(ty), Says::Node(handle, _)) => inferred(handle, Some(ty), None),
            // A value, a binding that says nothing, or a form the rule takes for a source node.
            (Some(ty), _) => inferred(Handle::Source, Some(ty), None),
            (None, Says::Node(handle, Ok(ty))) => inferred(handle, Some(ty), None),
            (None, Says::Node(handle, Err(why))) => inferred(handle, None, missing(why, "T")),
            (None, Says::Value(Ok(ty))) => inferred(Handle::Source, Some(ty), None),
            (None, Says::Value(Err(why))) => inferred(Handle::Source, None, missing(why, "T")),
            (None, Says::Unsaid(why, fix)) => {
                let fix: String = match fix {
                    Fix::Handle => format!(
                        "write its handle's type, as `{name}: DerivedHandle<T> = {value}`, or for a source node its \
                         value's, `{name}: T = {value}`"
                    ),
                    Fix::Bind(field) => format!(
                        "name the sub-graph by a `let` before this `node!`, as `let {field}: Name = node!(…)`, and \
                         give it to each field that holds it"
                    ),
                    Fix::Whole(whole) => {
                        format!("give the sub-graph itself, as `{name}: {whole}`, whose view this type's view holds")
                    }
                };
                let message: String =
                    format!("`{value}` does not say which node the field `{name}` holds: {why}; {fix}");
                inferred(Handle::Source, None, Some(message))
            }
            (None, Says::Typed(_, why)) => {
                let message: String = format!(
                    "`{value}` does not say which node the field `{name}` holds: {why}; write its handle's type, \
                     as `{name}: DerivedHandle<T> = {value}`, or for a source node its value's, `{name}: T = {value}`"
                );
                inferred(Handle::Source, None, Some(message))
            }
            (None, Says::Unread) => inferred(Handle::Source, None, None),
        }
    }

    /// What the named leaf `input`, whose type is named `name` and whose handle `handle` would write in its place, is:
    /// its handle and its value's type, as its value says, or why it says no type and the fix (spec §4.3, §4.6).
    fn leaf(&self, input: &NodeInput, name: &str, handle: &str) -> Inferred {
        let shape: NodeShape = bindings::shape(input);
        *self.origin.borrow_mut() = shape_root(&shape).unwrap_or_default();
        let says: Says = self.shape(&shape, None, 0, true);
        let inferred = |handle: Handle, ty: Option<String>, error: Option<String>| -> Inferred {
            Inferred { path: Vec::new(), handle, ty, error, named: false }
        };
        let unsaid: String = match (input.form(), says) {
            (_, Says::Node(handle, Ok(ty))) => return inferred(handle, Some(ty), None),
            (_, Says::Value(Ok(ty))) => return inferred(Handle::Source, Some(ty), None),
            (Ok(Form::Derived(closure)), _) => {
                let mut params: String = spell(closure.inputs.to_token_stream());
                if closure.asyncness.is_some() {
                    params = format!("async |{params}|");
                } else {
                    params = format!("|{params}|");
                }
                format!(
                    "this closure does not say the type of `{name}`'s value; write it after its parameters or its \
                     arrow, as `{params}: T {{ … }}` or `{params} -> T {{ … }}`"
                )
            }
            (Ok(Form::AsyncSource(_)), _) => format!(
                "this async block does not say the type of `{name}`'s value; give it an `init` that says it, as \
                 `{{ init: 0u32 }}`, or write the node's handle in place of `{name}`, as `{handle}`"
            ),
            (Ok(Form::Source(value)), says) => {
                let value: &Expr = unparen_all(value);
                if let Some(number) = unsuffixed(value) {
                    let example: &str = if number.contains('.') {
                        "f64"
                    } else if number.starts_with('-') {
                        "i32"
                    } else {
                        "u32"
                    };
                    format!(
                        "`{number}` does not say the type of `{name}`'s value: it is a number without a suffix, \
                         whose type rustc infers; write it, as `{number}{example}` or `{number} as {example}`"
                    )
                } else {
                    let spelled: String = match spelled(value).as_str() {
                        "…" => "this value".to_owned(),
                        spelled => format!("`{spelled}`"),
                    };
                    match says {
                        Says::Unnamed(bound, at) => format!(
                            "{spelled} is the sub-graph at {}, whose type has no name for `{name}` to name; name it \
                             by its `let`, as `let {bound}: Name = node!(…)`",
                            self.sites.place(at)
                        ),
                        Says::Node(_, Err(Some(why)))
                        | Says::Value(Err(Some(why)))
                        | Says::Unsaid(why, _)
                        | Says::Typed(_, why) => {
                            let root: String = root(&bindings::init_of(value)).unwrap_or_else(|| "d".to_owned());
                            format!(
                                "{spelled} does not say the type of `{name}`'s value: {why}; write its type where \
                                 `{root}` is bound, as `let {root}: u32 = …` for a value or `let {root}: \
                                 DerivedHandle<u32> = …` for a node"
                            )
                        }
                        _ => format!(
                            "{spelled} does not say the type of `{name}`'s value, as a literal with a suffix, a cast \
                             or a typed closure does; write one, as `5u32` or `x as u32`, or the node's handle in \
                             place of `{name}`, as `{handle}`"
                        ),
                    }
                }
            }
            // A host-node form is a sub-graph, and an input `node!` refuses is reported by its `node!`.
            (_, _) => return inferred(Handle::Source, None, None),
        };
        inferred(Handle::Source, None, Some(unsaid))
    }

    /// What a `node!` of `shape` makes; `subject` is the binding it is bound to, which a reason names. A `node!`
    /// written out, `explicit`, of a value of a type that is no handle is a source node of that type.
    fn shape(&self, shape: &NodeShape, subject: Option<&Subject<'_>>, depth: usize, explicit: bool) -> Says {
        let because =
            |what: &str| -> Option<String> { subject.map(|subject: &Subject<'_>| format!("{subject} {what}")) };
        match shape {
            NodeShape::Derived(Some(ty)) => Says::Node(Handle::Derived, Ok(ty.clone())),
            NodeShape::Derived(None) => {
                Says::Node(Handle::Derived, Err(because("is a derived node whose value's type is not written")))
            }
            NodeShape::Async(Some(ty)) => Says::Node(Handle::Source, Ok(ty.clone())),
            NodeShape::Async(None) => {
                Says::Node(Handle::Source, Err(because("is an async source node whose value's type is not written")))
            }
            NodeShape::Graph(Some(name)) => Says::Node(Handle::Named(name.clone()), Ok(name.clone())),
            NodeShape::Graph(None) => match subject {
                Some(subject) => Says::Unnamed(subject.name.to_owned(), subject.position),
                None => Says::Unread,
            },
            NodeShape::Value { value, kept: true } => match value.as_ref() {
                Init::Literal(Some(ty)) | Init::Cast(ty) => Says::Node(Handle::Source, Ok(ty.clone())),
                _ => Says::Node(
                    Handle::Source,
                    Err(because("is a source node of a value in parentheses, whose type lithia does not read")),
                ),
            },
            NodeShape::Value { value, kept: false } => match self.init(value, subject, depth) {
                // `node!` of a value makes a source node of it; of a node, it is that node (spec §3.1).
                Says::Value(found) => Says::Node(Handle::Source, found),
                // A value of a type that is no handle is such a value, of that type (spec §4.3).
                Says::Typed(ty, _) if explicit => Says::Node(Handle::Source, Ok(ty)),
                Says::Unread => match because("is a `node!` of a value lithia does not read") {
                    Some(why) => Says::Unsaid(why, Fix::Handle),
                    None => Says::Unread,
                },
                other => other,
            },
        }
    }

    /// What a value read as `init` is; `subject` is the binding it is bound to, which a reason names.
    fn init(&self, init: &Init, subject: Option<&Subject<'_>>, depth: usize) -> Says {
        match init {
            Init::Unread => Says::Unread,
            Init::Literal(Some(ty)) | Init::Cast(ty) => Says::Value(Ok(ty.clone())),
            Init::Literal(None) => Says::Value(Err(subject.map(|subject: &Subject<'_>| {
                format!("{subject} is a number without a suffix, whose type rustc infers")
            }))),
            Init::Name { name, at, via } => {
                let says: Says = self.name(name, *at, depth + 1);
                match via {
                    BindingRoute::Accessor => accessor(says, name),
                    BindingRoute::Clone => cloned(says),
                    BindingRoute::Borrow => borrowed(says),
                    BindingRoute::Move => says,
                }
            }
            Init::Node(shape) => self.shape(shape, subject, depth + 1, true),
        }
    }

    /// What the name `name`, used at `at`, is bound to, followed at most `DEPTH` bindings deep.
    fn name(&self, name: &str, at: Position, depth: usize) -> Says {
        if depth > DEPTH {
            // The reason names the value the field or leaf is given, where following began (spec §4.6).
            let origin: String = self.origin.borrow().clone();
            let origin: &str = if origin.is_empty() { name } else { &origin };
            return Says::Unsaid(format!("`{origin}` is followed through more than {DEPTH} bindings"), Fix::Handle);
        }
        match self.sites.resolve(name, at) {
            Resolution::InMacro(call) => Says::Unsaid(
                format!("`{name}` is used inside `{call}!`, whose bindings lithia does not read"),
                Fix::Handle,
            ),
            Resolution::Unbound => {
                Says::Unsaid(format!("no `let`, parameter or field before it binds `{name}` in its item"), Fix::Handle)
            }
            Resolution::Bound(bound) => {
                self.bound(&Subject { name, position: bound.position, file: self.sites.file() }, &bound, depth)
            }
        }
    }

    /// What a binding says: its written type, if lithia knows it, else its value.
    fn bound(&self, subject: &Subject<'_>, bound: &Bound, depth: usize) -> Says {
        let written: Option<Type> = bound.ty.as_deref().and_then(|ty: &str| syn::parse_str(ty).ok());
        match bound.by {
            BoundBy::Pattern => return Says::Unsaid(format!("{subject} is bound by a pattern"), Fix::Handle),
            BoundBy::Field => return self.field(subject, written.as_ref(), &bound.init, depth),
            BoundBy::Let | BoundBy::Param => {}
        }
        if let Some(ty) = &written
            && let Some(says) = self.written(ty, &bound.init, subject, depth)
        {
            return says;
        }
        match (&bound.ty, bound.by, &bound.init) {
            (Some(ty), _, Init::Unread) => {
                Says::Typed(ty.clone(), format!("{subject} is of type `{ty}`, which is no handle lithia knows"))
            }
            (None, BoundBy::Param, _) => {
                Says::Unsaid(format!("{subject} is a parameter whose type is not written"), Fix::Handle)
            }
            (_, _, init) => match self.init(init, Some(subject), depth) {
                Says::Unread => {
                    Says::Unsaid(format!("{subject} is bound to a value lithia does not read"), Fix::Handle)
                }
                other => other,
            },
        }
    }

    /// What a binding's written type says: a handle's, a named sub-graph's, or a primitive value's.
    fn written(&self, ty: &Type, init: &Init, subject: &Subject<'_>, depth: usize) -> Option<Says> {
        if primitive(ty) {
            return Some(Says::Value(Ok(type_text(ty))));
        }
        let mut ty: &Type = ty;
        while let Type::Reference(reference) = ty {
            ty = &reference.elem;
        }
        if let Some((role, param)) = handle_type(ty) {
            let found: Found = match param {
                Some(param) => Ok(type_text(&param)),
                None => found_in(self.init(init, Some(subject), depth)).map_err(|why: Option<String>| {
                    why.or_else(|| Some(format!("{subject} is of type `{}`", type_text(ty))))
                }),
            };
            return Some(Says::Node(handle_of(&role), found));
        }
        self.named_type(ty, subject, depth)
    }

    /// What a named type, written bare or by a path through the file's inline modules, holds: the sub-graph, or a
    /// named leaf's handle of the type its value says; `None` for any other type (spec §4.3).
    fn named_type(&self, ty: &Type, subject: &Subject<'_>, depth: usize) -> Option<Says> {
        let Type::Path(path) = ty else { return None };
        if path.qself.is_some() || path.path.leading_colon.is_some() {
            return None;
        }
        let segments: Vec<&syn::PathSegment> = path.path.segments.iter().collect();
        let (last, prefix): (&&syn::PathSegment, &[&syn::PathSegment]) = segments.split_last()?;
        if segments.iter().any(|segment: &&syn::PathSegment| !segment.arguments.is_none()) {
            return None;
        }
        let mut module: Vec<String> = self.module.to_vec();
        for segment in prefix {
            match segment.ident.to_string().as_str() {
                "self" => {}
                "super" => {
                    module.pop()?;
                }
                "crate" => return None,
                _ => module.push(segment.ident.unraw().to_string()),
            }
        }
        if !self.sites.has_module(&module) {
            return None;
        }
        let name: String = last.ident.unraw().to_string();
        if self.names_graph(&module, &name) {
            let written: String = type_text(ty);
            return Some(Says::Node(Handle::Named(written.clone()), Ok(written)));
        }
        // A named leaf's type is its handle's, of the value its `node!` says (spec §4.3).
        self.named_leaf(&module, &name, subject, depth)
    }

    /// What the node of the named leaf of `module` whose `let` names `name` is, as its `node!` says.
    fn named_leaf(&self, module: &[String], name: &str, subject: &Subject<'_>, depth: usize) -> Option<Says> {
        let site: &super::Site = self.sites.sites.iter().find(|site: &&super::Site| {
            site.module == module && !site.sub_graph && site.named.as_deref() == Some(name)
        })?;
        let input: NodeInput =
            self.streams.get(&site.position).and_then(|s: &TokenStream| syn::parse2(s.clone()).ok())?;
        let leaf: Subject<'_> = Subject { name, position: site.position, file: self.sites.file() };
        Some(match self.shape(&bindings::shape(&input), Some(&leaf), depth + 1, true) {
            Says::Node(handle, found) => Says::Node(handle, found),
            Says::Value(found) => Says::Node(Handle::Source, found),
            _ => Says::Unsaid(
                format!("{subject} is of type `{name}`, a named node whose value's type is not said"),
                Fix::Handle,
            ),
        })
    }

    /// What an earlier field of the same node of fields holds: a handle written at it, else what its form
    /// makes, of the type written at it.
    fn field(&self, subject: &Subject<'_>, written: Option<&Type>, init: &Init, depth: usize) -> Says {
        // A field written `inner: node!(…)` holds the sub-graph of the `node!` its value is, as one written bare.
        if holds_graph(init) {
            return Says::Unsaid(
                format!("{subject} is a field that holds a sub-graph, which no other field can hold"),
                Fix::Bind(subject.name.to_owned()),
            );
        }
        if let Some(ty) = written
            && let Some((role, param)) = handle_type(ty)
        {
            let found: Found = match param {
                Some(param) => Ok(type_text(&param)),
                None => found_in(self.init(init, Some(subject), depth)),
            };
            return Says::Node(handle_of(&role), found);
        }
        let written: Option<String> = written.map(type_text);
        match (self.init(init, Some(subject), depth), written) {
            (Says::Node(handle, _), Some(ty)) => Says::Node(handle, Ok(ty)),
            (Says::Node(handle, found), None) => Says::Node(handle, found),
            // A field's form that says nothing is a source node of its type, as the field's rule takes it.
            (_, Some(ty)) => Says::Node(Handle::Source, Ok(ty)),
            (Says::Value(found), None) => Says::Node(Handle::Source, found),
            (Says::Typed(ty, _), None) => Says::Node(Handle::Source, Ok(ty)),
            (Says::Unsaid(why, fix), None) => Says::Unsaid(why, fix),
            (Says::Unnamed(name, at), None) => Says::Unnamed(name, at),
            (Says::Unread, None) => {
                Says::Node(Handle::Source, Err(Some(format!("{subject} is a field whose type is not written"))))
            }
        }
    }

    /// Whether `name` is the type of a sub-graph site of `module`, which its `types!()` defines.
    fn names_graph(&self, module: &[String], name: &str) -> bool {
        self.sites
            .sites
            .iter()
            .any(|site: &super::Site| site.module == module && site.sub_graph && site.named.as_deref() == Some(name))
    }
}

/// Whether a field's value, as read, is a sub-graph: one written bare, or `node!` of one.
fn holds_graph(init: &Init) -> bool {
    match init {
        Init::Node(NodeShape::Graph(_)) => true,
        Init::Node(NodeShape::Value { value, kept: false }) => holds_graph(value),
        _ => false,
    }
}

/// The name a `node!` input's value is given by, `d` in `node!(d)` or `d.clone()`, where it is one.
fn shape_root(shape: &NodeShape) -> Option<String> {
    match shape {
        NodeShape::Value { value, .. } => root(value),
        _ => None,
    }
}

/// What `x.accessor()` is, where `x`, spelled `receiver`, is what `says` says: an accessor of its value's type.
fn accessor(says: Says, receiver: &str) -> Says {
    match says {
        Says::Node(Handle::Named(name), _) => Says::Unsaid(
            format!("the sub-graph of type `{name}` gives its `accessor()` view, which no field holds"),
            Fix::Whole(receiver.to_owned()),
        ),
        Says::Node(_, found) | Says::Value(found) => Says::Node(Handle::Accessor, found),
        Says::Unsaid(why, _) | Says::Typed(_, why) => Says::Node(Handle::Accessor, Err(Some(why))),
        Says::Unnamed(name, at) => Says::Unnamed(name, at),
        Says::Unread => Says::Node(Handle::Accessor, Err(None)),
    }
}

/// What `x.clone()` is, where `x` is what `says` says: the same, a value of a type behind a reference as owned.
fn cloned(says: Says) -> Says {
    match says {
        Says::Typed(ty, why) => Says::Typed(ty.strip_prefix('&').map_or_else(|| ty.clone(), str::to_owned), why),
        other => other,
    }
}

/// What `&x` is, where `x` is what `says` says: the same for a handle, which a field clones, and no value of a
/// type that is no handle, whose reference no node can hold.
fn borrowed(says: Says) -> Says {
    match says {
        Says::Typed(_, why) => Says::Unsaid(why, Fix::Handle),
        other => other,
    }
}

/// The type `says` finds, or why it finds none.
fn found_in(says: Says) -> Found {
    match says {
        Says::Node(_, found) | Says::Value(found) => found,
        Says::Unsaid(why, _) | Says::Typed(_, why) => Err(Some(why)),
        Says::Unnamed(..) | Says::Unread => Err(None),
    }
}

/// The handle a role written at a field or binding names.
fn handle_of(role: &Role) -> Handle {
    match role {
        Role::Derived => Handle::Derived,
        Role::Accessor => Handle::Accessor,
        _ => Handle::Source,
    }
}

/// A handle's type as a fix spells it, `DerivedHandle`.
pub(super) fn spelled_handle(handle: &Handle) -> &str {
    match handle {
        Handle::Source => "SourceHandle",
        Handle::Derived => "DerivedHandle",
        Handle::Accessor => "Accessor",
        Handle::Named(name) => name,
    }
}

/// Whether `ty` is a primitive scalar or `&'static str`, whose binding is a plain value.
fn primitive(ty: &Type) -> bool {
    match ty {
        Type::Path(path) if path.qself.is_none() => {
            path.path.get_ident().is_some_and(|ident: &syn::Ident| PRIMITIVES.contains(&ident.to_string().as_str()))
        }
        Type::Reference(reference) => {
            reference.mutability.is_none()
                && reference.lifetime.as_ref().is_some_and(|lifetime: &syn::Lifetime| lifetime.ident == "static")
                && matches!(&*reference.elem, Type::Path(path) if path.path.is_ident("str"))
        }
        _ => false,
    }
}

/// A field's value as a message spells it: `d`, `&d`, `d.clone()`, `node!(d)`, or `…` for anything longer.
fn spelled(expr: &Expr) -> String {
    match ungroup_all(expr) {
        expr @ Expr::Path(_) => {
            bindings::bare(expr).map_or_else(|| "…".to_owned(), |ident: &syn::Ident| ident.to_string())
        }
        Expr::Reference(reference) => format!("&{}", spelled(&reference.expr)),
        Expr::MethodCall(call) if call.args.is_empty() => format!("{}.{}()", spelled(&call.receiver), call.method),
        Expr::Paren(paren) => format!("({})", spelled(&paren.expr)),
        Expr::Lit(lit) => lit.to_token_stream().to_string(),
        Expr::Macro(call) => {
            let name: String = call
                .mac
                .path
                .segments
                .last()
                .map_or_else(String::new, |last: &syn::PathSegment| last.ident.to_string());
            format!("{name}!({})", spell(call.mac.tokens.clone()))
        }
        _ => "…".to_owned(),
    }
}

/// A number without a suffix as written, `5`, `2.5` or `-5`; `None` for any other value.
fn unsuffixed(expr: &Expr) -> Option<String> {
    match ungroup_all(expr) {
        Expr::Lit(syn::ExprLit { lit: Lit::Int(int), .. }) if int.suffix().is_empty() => Some(int.to_string()),
        Expr::Lit(syn::ExprLit { lit: Lit::Float(float), .. }) if float.suffix().is_empty() => Some(float.to_string()),
        Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Neg(_)) => {
            unsuffixed(&unary.expr).map(|number: String| format!("-{number}"))
        }
        _ => None,
    }
}

/// The name a value given by name is reached from: `d` in `d`, `&d`, `d.clone()` or `node!(d)`.
fn root(init: &Init) -> Option<String> {
    match init {
        Init::Name { name, .. } => Some(name.clone()),
        Init::Node(NodeShape::Value { value, .. }) => root(value),
        _ => None,
    }
}
