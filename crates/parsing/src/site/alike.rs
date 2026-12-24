// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Whether the `node!`s one named `let` takes, as in `let p: Pos = if c { node!(…) } else { node!(…) }`, or one
//! function returns, make one type: the same fields and outputs, types, roles and host type (spec §4.3).

use quote::ToTokens;
use syn::ext::IdentExt;

use super::{Inferred, Site, SiteBinding};
use crate::diagnostics::place;
use crate::input::NodeInput;
use crate::layout::{Layout, Role, SubNodeSpec};
use crate::site::InferredHandle;

/// The first way `site` makes another type than `head`, the earlier site of its `let`, naming both; `None` where
/// they make one.
pub(super) fn difference(file: &str, head: &Site, site: &Site) -> Option<String> {
    let name: &str = site.named.as_deref().unwrap_or("this type");
    let why: String = if head.sub_graph != site.sub_graph {
        let made = |site: &Site| -> &str { if site.sub_graph { "a sub-graph" } else { "a node" } };
        format!("one makes {} and the other {}", made(head), made(site))
    } else if site.sub_graph {
        let (first, this): (Layout, Layout) = (layout(head)?, layout(site)?);
        layouts(&first, &this, "")?
    } else {
        leaves(head, site)?
    };
    let (h, s) = (head.position, site.position);
    // The values a function returns are of its one return type, so only making them alike mends them.
    let (values, fix): (&str, &str) = match head.binding {
        SiteBinding::Returned => ("the values one function may return", "make them alike"),
        _ => ("the values one `let` may take", "make them alike, or bind them by `let`s that name two types"),
    };
    Some(format!(
        "`{name}` names the `node!`s at {} and at {}, {values}, which make one type, but they differ: {why}; {fix}",
        place(file, h),
        place(file, s)
    ))
}

/// A sub-graph site's layout, its fields' handles and types as its file says.
fn layout(site: &Site) -> Option<Layout> {
    let mut layout: Layout = site.input().as_ref().and_then(NodeInput::layout)?;
    layout.infer(&site.inferred);
    Some(layout)
}

/// How two named leaves differ: their handles or their values' types.
fn leaves(head: &Site, site: &Site) -> Option<String> {
    let leaf = |site: &Site| -> Option<Inferred> {
        site.inferred.iter().find(|found: &&Inferred| found.path.is_empty()).cloned()
    };
    let (first, this): (Inferred, Inferred) = (leaf(head)?, leaf(site)?);
    if first.handle != this.handle {
        return Some(format!("one is {} and the other {}", handle(&first.handle), handle(&this.handle)));
    }
    if first.ty != this.ty {
        return Some(format!("one holds {} and the other {}", ty(first.ty.as_deref()), ty(this.ty.as_deref())));
    }
    None
}

/// A leaf's handle, for a message.
fn handle(handle: &InferredHandle) -> String {
    match handle {
        InferredHandle::Source => "a source node".to_owned(),
        InferredHandle::Derived => "a derived node".to_owned(),
        InferredHandle::Accessor => "an accessor".to_owned(),
        InferredHandle::Named(name) => format!("the sub-graph `{name}`"),
    }
}

/// A value's type, for a message: "`u32`", or "a type not written".
fn ty(ty: Option<&str>) -> String {
    ty.map_or_else(|| "a type not written".to_owned(), |ty: &str| format!("`{ty}`"))
}

/// How two layouts differ, the sub-nodes' names below `path`, `size.` for the fields of `size`.
fn layouts(first: &Layout, this: &Layout, path: &str) -> Option<String> {
    let kind = |layout: &Layout| -> &str { if layout.fields { "fields" } else { "outputs" } };
    if first.fields != this.fields {
        return Some(format!("one has {} and the other {}", kind(first), kind(this)));
    }
    let host = |layout: &Layout| -> &str { if matches!(layout.host, Role::Derived) { "derived" } else { "source" } };
    if host(first) != host(this) {
        return Some(format!("one's host-node is a {} node and the other's a {} node", host(first), host(this)));
    }
    let (a, b): (String, String) = (spelled(&first.host_ty), spelled(&this.host_ty));
    if a != b {
        return Some(format!("one's host-node holds `{a}` and the other's `{b}`"));
    }
    for at in 0..first.subs.len().max(this.subs.len()) {
        let (a, b): (Option<&SubNodeSpec>, Option<&SubNodeSpec>) = (first.subs.get(at), this.subs.get(at));
        let what: &str = if first.fields { "field" } else { "output" };
        let (a, b): (&SubNodeSpec, &SubNodeSpec) = match (a, b) {
            (Some(a), Some(b)) if a.name.unraw() == b.name.unraw() => (a, b),
            (Some(a), Some(b)) => {
                let (a, b) = (a.name.unraw(), b.name.unraw());
                return Some(format!("one's {what} `{path}{a}` stands where the other has `{path}{b}`"));
            }
            (Some(only), None) | (None, Some(only)) => {
                return Some(format!("only one has the {what} `{path}{}`", only.name.unraw()));
            }
            (None, None) => continue,
        };
        let name: String = format!("{path}{}", a.name.unraw());
        let (vis_a, vis_b): (String, String) =
            (a.vis.to_token_stream().to_string(), b.vis.to_token_stream().to_string());
        if vis_a != vis_b {
            let shown =
                |vis: &str| -> String { if vis.is_empty() { "private".to_owned() } else { format!("`{vis}`") } };
            return Some(format!("the {what} `{name}` is {} in one and {} in the other", shown(&vis_a), shown(&vis_b)));
        }
        match (&a.nested, &b.nested) {
            (Some(inner_a), Some(inner_b)) => {
                if let Some(why) = layouts(inner_a, inner_b, &format!("{name}.")) {
                    return Some(why);
                }
                continue;
            }
            (Some(_), None) | (None, Some(_)) => {
                return Some(format!("the {what} `{name}` holds a sub-graph in one and a node in the other"));
            }
            (None, None) => {}
        }
        let (role_a, role_b): (String, String) = (role(&a.role), role(&b.role));
        if role_a != role_b {
            return Some(format!("the {what} `{name}` holds {role_a} in one and {role_b} in the other"));
        }
        let (ty_a, ty_b): (Option<String>, Option<String>) = (a.ty.as_ref().map(spelled), b.ty.as_ref().map(spelled));
        if ty_a != ty_b {
            return Some(format!(
                "the {what} `{name}` holds {} in one and {} in the other",
                ty(ty_a.as_deref()),
                ty(ty_b.as_deref())
            ));
        }
    }
    None
}

/// A sub-node's handle, for a message.
fn role(role: &Role) -> String {
    match role {
        Role::Source => "a source node".to_owned(),
        Role::Derived => "a derived node".to_owned(),
        Role::Accessor => "an accessor".to_owned(),
        Role::Graph(_) => "a sub-graph".to_owned(),
        Role::Named(name) => format!("the sub-graph `{}`", name.to_token_stream()),
    }
}

/// A type as a message shows it, as written.
fn spelled(ty: &syn::Type) -> String {
    super::walk::type_text(ty)
}
