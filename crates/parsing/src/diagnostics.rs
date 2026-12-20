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
