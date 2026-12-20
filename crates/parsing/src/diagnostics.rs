// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The messages of `node!` and `types!()` that spec §4.6 lists, each from typed arguments, and the one way a
//! message shows a place, `file:line:column`.

/// Why the field `field`, without `r#`, names no type: `pascal`, its name in PascalCase, is empty or `Self`.
pub fn no_type_name(field: &str, pascal: &str) -> String {
    match pascal {
        "" => format!("`{field}` is empty in PascalCase"),
        _ => format!("`{field}` is `{pascal}` in PascalCase, which Rust reserves"),
    }
}

/// Why a `yield` nested in a closure, an async block or an item of a body is refused (spec §4.6).
pub const NESTED_YIELD: &str =
    "`yield` publishes the enclosing node! body's items and only works directly in that body";

/// Why a `yield` inside a macro call is refused, as one in `select!` (spec §4.6).
pub const YIELD_IN_MACRO: &str =
    "node! cannot see a `yield` inside a macro call such as `select!`; yield what the macro returns, after it";

/// Why a body with outputs may not `yield`: it emits (spec §3.7, §4.6).
pub const YIELD_WITH_OUTPUTS: &str = "a body with outputs emits; `yield` is for a body without them";
