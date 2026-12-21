// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Where a `node!` call stands: its enclosing function, found through the marker function it declares (spec §4.3).

/// Name of the marker function `node!` declares to find its enclosing function.
const SCOPE_MARKER: &str = "__lithia_scope";

/// Trims the marker function's own name off a `type_name`, leaving the enclosing path.
/// `assert_eq!(fn_path("app::run::__lithia_scope"), "app::run");`
pub fn fn_path(type_name: &'static str) -> &'static str {
    let trimmed: &'static str = type_name.strip_suffix(SCOPE_MARKER).unwrap_or(type_name);
    trimmed.strip_suffix("::").unwrap_or(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_marker() {
        assert_eq!(fn_path("a::b::__lithia_scope"), "a::b");
        assert_eq!(fn_path("a::b::{{closure}}::__lithia_scope"), "a::b::{{closure}}");
        assert_eq!(fn_path("plain"), "plain");
    }
}
