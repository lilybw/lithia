// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! What each field of a named sub-graph holds, read at the field or found by following its value to the
//! binding the file gives it: the handle its node is held by and its value's type (spec §4.3).

use std::collections::HashMap;
use std::fmt;

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::ext::IdentExt;
use syn::{Expr, Type};

use super::bindings::{self, Bound, BoundBy, DEPTH, Init, NodeShape, Resolution, Via};
use super::walk::{shown, type_text};
use super::{FileSites, Position};
use crate::{FieldSpec, Form, Hosted, NodeInput, Role, handle_type, role_of, ungrouped};

/// The handle a field's node is held by in a named type, `Pos<K>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handle {
    /// A source node, `K::Source<T>`.
    Source,
    /// A derived node, `K::Derived<T>`.
    Derived,
    /// An accessor, `K::Accessor<T>`.
    Accessor,
    /// A named sub-graph bound elsewhere, `Size<K>`, by its type's name.
    Named(String),
}

/// What a named sub-graph's field holds, as its file says: at the field, or where its value is bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inferred {
    /// The field's names from the site down, without `r#`: `["size", "w"]` for `w` in the field `size`.
    pub path: Vec<String>,
    /// The handle its node is held by.
    pub handle: Handle,
    /// Its value's type, as written at the field or where its value is bound; `None` where neither says it.
    pub ty: Option<String>,
    /// The error for a field whose handle or type its file does not say, naming why and the fix.
    pub error: Option<String>,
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
    /// A name followed to where nothing says what it is, and why.
    Unsaid(String),
    /// A form that names nothing to follow, such as a call: the form rule takes it for a source node.
    Unread,
}

/// A binding as a reason names it: "`d`, at line 4, column 9,".
struct Subject<'a> {
    name: &'a str,
    position: Position,
}

impl fmt::Display for Subject<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`, at line {}, column {},", self.name, self.position.line, self.position.column)
    }
}

/// The primitive types a binding of which is a plain value: a `node!` of one is a source node of it.
const PRIMITIVES: &[&str] = &[
    "bool", "char", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32",
    "f64",
];

/// Fills in what the fields of each named sub-graph site hold, read from its tokens in `streams`.
pub(super) fn fill(sites: &mut FileSites, streams: &HashMap<Position, TokenStream>) {
    let mut filled: Vec<(usize, Vec<Inferred>)> = Vec::new();
    for (index, site) in sites.sites.iter().enumerate() {
        let Some(stream) = streams.get(&site.position) else { continue };
        let Ok(input) = syn::parse2::<NodeInput>(stream.clone()) else { continue };
        let reader: Reader<'_> = Reader { sites, module: &site.module };
        let mut found: Vec<Inferred> = Vec::new();
        reader.fields(&input, &mut Vec::new(), &mut found);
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
        let says: Says = match &input {
            Some(input) => self.shape(&bindings::shape(input), None, 0),
            None => Says::Unread,
        };
        let inferred = |handle: Handle, ty: Option<String>, error: Option<String>| -> Inferred {
            Inferred { path: path.clone(), handle, ty, error }
        };
        let missing = |why: Option<String>, fix: &str| -> Option<String> {
            why.map(|why: String| {
                format!(
                    "`{value}` does not say the type of the field `{name}`'s value: {why}; write it, as \
                     `{name}: {fix} = {value}`"
                )
            })
        };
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
                    "the field `{name}` holds `{value}`, the sub-graph at line {}, column {}, whose type has no \
                     name; name it by its `let`, as `let {bound}: Name = node!(…)`",
                    at.line, at.column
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
            (None, Says::Unsaid(why)) => {
                let message: String = format!(
                    "`{value}` does not say which node the field `{name}` holds: {why}; write its handle's type, \
                     as `{name}: DerivedNode<T> = {value}`, or for a source node its value's, `{name}: T = {value}`"
                );
                inferred(Handle::Source, None, Some(message))
            }
            (None, Says::Unread) => inferred(Handle::Source, None, None),
        }
    }

    /// What a `node!` of `shape` makes; `subject` is the binding it is bound to, which a reason names.
    fn shape(&self, shape: &NodeShape, subject: Option<&Subject<'_>>, depth: usize) -> Says {
        let because =
            |what: &str| -> Option<String> { subject.map(|subject: &Subject<'_>| format!("{subject} {what}")) };
        match shape {
            NodeShape::Derived(Some(ty)) => Says::Node(Handle::Derived, Ok(ty.clone())),
            NodeShape::Derived(None) => {
                Says::Node(Handle::Derived, Err(because("is a derived node whose value's type is not written")))
            }
            NodeShape::Async => {
                Says::Node(Handle::Source, Err(because("is an async source node whose value's type is not written")))
            }
            NodeShape::Graph(Some(name)) => Says::Node(Handle::Named(name.clone()), Ok(name.clone())),
            NodeShape::Graph(None) => match subject {
                Some(subject) => Says::Unnamed(subject.name.to_owned(), subject.position),
                None => Says::Unread,
            },
            NodeShape::Value { value, kept: true } => match value.as_ref() {
                Init::Literal(Some(ty)) => Says::Node(Handle::Source, Ok(ty.clone())),
                _ => Says::Node(
                    Handle::Source,
                    Err(because("is a source node of a value in parentheses, whose type lithia does not read")),
                ),
            },
            NodeShape::Value { value, kept: false } => match self.init(value, subject, depth) {
                // `node!` of a value makes a source node of it; of a node, it is that node (spec §3.1).
                Says::Value(found) => Says::Node(Handle::Source, found),
                Says::Unread => match because("is a `node!` of a value lithia does not read") {
                    Some(why) => Says::Unsaid(why),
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
            Init::Literal(Some(ty)) => Says::Value(Ok(ty.clone())),
            Init::Literal(None) => Says::Value(Err(subject.map(|subject: &Subject<'_>| {
                format!("{subject} is a number without a suffix, whose type rustc infers")
            }))),
            Init::Name { name, at, via } => {
                let says: Says = self.name(name, *at, depth + 1);
                if *via == Via::Accessor { accessor(says) } else { says }
            }
            Init::Node(shape) => self.shape(shape, subject, depth + 1),
        }
    }

    /// What the name `name`, used at `at`, is bound to, followed at most `DEPTH` bindings deep.
    fn name(&self, name: &str, at: Position, depth: usize) -> Says {
        if depth > DEPTH {
            return Says::Unsaid(format!("`{name}` is followed through more than {DEPTH} bindings"));
        }
        match self.sites.resolve(name, at) {
            Resolution::InMacro(call) => {
                Says::Unsaid(format!("`{name}` is used inside `{call}!`, whose bindings lithia does not read"))
            }
            Resolution::Unbound => {
                Says::Unsaid(format!("no `let`, parameter or field before it binds `{name}` in its item"))
            }
            Resolution::Bound(bound) => self.bound(&Subject { name, position: bound.position }, &bound, depth),
        }
    }

    /// What a binding says: its written type, if lithia knows it, else its value.
    fn bound(&self, subject: &Subject<'_>, bound: &Bound, depth: usize) -> Says {
        let written: Option<Type> = bound.ty.as_deref().and_then(|ty: &str| syn::parse_str(ty).ok());
        match bound.by {
            BoundBy::Pattern => return Says::Unsaid(format!("{subject} is bound by a pattern")),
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
                Says::Unsaid(format!("{subject} is of type `{ty}`, which is no handle lithia knows"))
            }
            (None, BoundBy::Param, _) => Says::Unsaid(format!("{subject} is a parameter whose type is not written")),
            (_, _, init) => match self.init(init, Some(subject), depth) {
                Says::Unread => Says::Unsaid(format!("{subject} is bound to a value lithia does not read")),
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
        let named: Option<String> = match ty {
            Type::Path(path) if path.qself.is_none() => {
                path.path.get_ident().map(|ident: &syn::Ident| ident.to_string())
            }
            _ => None,
        };
        named
            .filter(|name: &String| self.names_graph(name))
            .map(|name: String| Says::Node(Handle::Named(name.clone()), Ok(name)))
    }

    /// What an earlier field of the same node of fields holds: a handle written at it, else what its form
    /// makes, of the type written at it.
    fn field(&self, subject: &Subject<'_>, written: Option<&Type>, init: &Init, depth: usize) -> Says {
        if matches!(init, Init::Node(NodeShape::Graph(_))) {
            return Says::Unsaid(format!("{subject} is a field that holds a sub-graph"));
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
            (Says::Unsaid(why), None) => Says::Unsaid(why),
            (Says::Unnamed(name, at), None) => Says::Unnamed(name, at),
            (Says::Unread, None) => {
                Says::Node(Handle::Source, Err(Some(format!("{subject} is a field whose type is not written"))))
            }
        }
    }

    /// Whether `name` is the type of a sub-graph site of this module, which its `types!()` defines.
    fn names_graph(&self, name: &str) -> bool {
        self.sites.sites.iter().any(|site: &super::Site| {
            site.module == self.module && site.sub_graph && site.named.as_deref() == Some(name)
        })
    }
}

/// What `x.accessor()` is, where `x` is what `says` says: an accessor of its value's type.
fn accessor(says: Says) -> Says {
    match says {
        Says::Node(Handle::Named(name), _) => Says::Unsaid(format!(
            "the sub-graph of type `{name}` gives its `accessor()` view, which is no accessor a field holds"
        )),
        Says::Node(_, found) | Says::Value(found) => Says::Node(Handle::Accessor, found),
        Says::Unsaid(why) => Says::Node(Handle::Accessor, Err(Some(why))),
        Says::Unnamed(name, at) => Says::Unnamed(name, at),
        Says::Unread => Says::Node(Handle::Accessor, Err(None)),
    }
}

/// The type `says` finds, or why it finds none.
fn found_in(says: Says) -> Found {
    match says {
        Says::Node(_, found) | Says::Value(found) => found,
        Says::Unsaid(why) => Err(Some(why)),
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

/// A handle's type as a fix spells it, `DerivedNode`.
fn spelled_handle(handle: &Handle) -> &str {
    match handle {
        Handle::Source => "SourceNode",
        Handle::Derived => "DerivedNode",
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
    match ungrouped(expr) {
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
            format!("{name}!({})", shown(&call.mac.tokens))
        }
        _ => "…".to_owned(),
    }
}
