// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Standalone doctests: rustdoc compiles each from a text of its own, which it says comes from a doc comment of a
//! file, through `UNSTABLE_RUSTDOC_TEST_PATH` and `UNSTABLE_RUSTDOC_TEST_LINE`; the sites are read from the code
//! in that comment, as rustdoc takes it out (spec §4.3).

use std::path::Path;
use std::sync::Arc;

use super::{FileSites, NotFound, Position, file_sites};

/// A call to find among a file's sites: a `node!` by its tokens, or a `types!()`.
#[derive(Clone, Copy, Debug)]
pub enum Call<'a> {
    /// A `node!` call whose input prints as these tokens.
    Node(&'a str),
    /// A `types!()` call.
    Types,
}

/// The sites of the file a call at `line` and `column` of `file` stands in, and its position among them: the file's
/// own, or in a standalone doctest those of the code rustdoc took from a doc comment of the file.
pub fn sites_of(
    file: &Path,
    line: usize,
    column: usize,
    call: Call<'_>,
) -> Result<(Arc<FileSites>, Position), NotFound> {
    let at: Position = Position { line, column };
    match doctest_line(file) {
        Some(offset) => in_doctest(file, offset, line, column, call),
        None => file_sites(file).map(|sites: Arc<FileSites>| (sites, at)),
    }
}

/// `sites_of` for a call at `line` and `column` of a standalone doctest whose lines rustdoc counts from `offset`
/// in `file`.
pub(crate) fn in_doctest(
    file: &Path,
    offset: isize,
    line: usize,
    column: usize,
    call: Call<'_>,
) -> Result<(Arc<FileSites>, Position), NotFound> {
    let source: String = std::fs::read_to_string(file).map_err(|_: std::io::Error| NotFound::Unread)?;
    // rustdoc's lines count from its own text; the file's line is near the offset it gives plus that line.
    let near: usize = offset.saturating_add_unsigned(line).max(1).unsigned_abs();
    let code: Code = Code::around(&source, near).ok_or(NotFound::NoCall)?;
    let sites: FileSites = FileSites::parse(&code.text)?;
    let guess: usize = (near + code.wrapped).saturating_sub(code.first) + 1;
    let found: Option<Position> = locate(&sites, guess, column, call);
    found.map(|position: Position| (Arc::new(sites), position)).ok_or(NotFound::NoCall)
}

/// The line rustdoc gives a standalone doctest of `file`, from which it counts the doctest's own lines.
fn doctest_line(file: &Path) -> Option<isize> {
    let path: std::ffi::OsString = std::env::var_os("UNSTABLE_RUSTDOC_TEST_PATH")?;
    if Path::new(&path) != file {
        return None;
    }
    std::env::var("UNSTABLE_RUSTDOC_TEST_LINE").ok()?.trim().parse().ok()
}

/// The call of `call`'s kind on line `guess` of `sites`, or one line either side, as rustdoc's count may be off by
/// one where it wraps the code in `fn main`: the one at `column`, else the only one of its tokens on that line.
fn locate(sites: &FileSites, guess: usize, column: usize, call: Call<'_>) -> Option<Position> {
    let lines: [usize; 3] = [guess, guess.saturating_sub(1), guess + 1];
    let candidates: Vec<Position> = match call {
        Call::Node(tokens) => sites
            .sites
            .iter()
            .filter(|site: &&super::Site| lines.contains(&site.position.line) && site.written_as(tokens))
            .map(|site: &super::Site| site.position)
            .collect(),
        Call::Types => sites
            .calls
            .iter()
            .filter(|call: &&super::Call| lines.contains(&call.position.line))
            .map(|call: &super::Call| call.position)
            .collect(),
    };
    for line in lines {
        let on: Vec<&Position> = candidates.iter().filter(|at: &&Position| at.line == line).collect();
        if let Some(exact) = on.iter().find(|at: &&&Position| at.column == column) {
            return Some(**exact);
        }
        if let [only] = on.as_slice() {
            return Some(**only);
        }
    }
    None
}

/// The code of a doc comment's fenced block, as rustdoc takes it out.
struct Code {
    /// Its text, in `fn main() { … }` where rustdoc wraps it.
    text: String,
    /// The file's line of its first line, from 1.
    first: usize,
    /// 1 where the text is wrapped in `fn main`, whose first line comes before the code.
    wrapped: usize,
}

impl Code {
    /// The fenced block of the doc comment around line `near` of `source` that holds that line, or one beside it.
    fn around(source: &str, near: usize) -> Option<Code> {
        let lines: Vec<&str> = source.lines().collect();
        let doc = |at: usize| -> Option<&str> {
            let line: &str = lines.get(at)?.trim_start();
            line.strip_prefix("///").or_else(|| line.strip_prefix("//!"))
        };
        // The doc comment around the line, by its lines' indices from 0.
        let mut start: usize = near.saturating_sub(1).min(lines.len().saturating_sub(1));
        doc(start)?;
        while start > 0 && doc(start - 1).is_some() {
            start -= 1;
        }
        let mut end: usize = start;
        while doc(end + 1).is_some() {
            end += 1;
        }
        // rustdoc removes the indent all of the comment's lines share.
        let indent: usize = (start..=end)
            .filter_map(doc)
            .filter(|text: &&str| !text.trim().is_empty())
            .map(|text: &str| text.len() - text.trim_start().len())
            .min()
            .unwrap_or(0);
        let fence = |at: usize| -> bool {
            doc(at)
                .is_some_and(|text: &str| text.trim_start().starts_with("```") || text.trim_start().starts_with("~~~"))
        };
        let fences: Vec<usize> = (start..=end).filter(|at: &usize| fence(*at)).collect();
        let block: &[usize] = fences
            .chunks(2)
            .find(|pair: &&[usize]| matches!(pair, [open, close] if *open + 1 < near + 1 && near <= *close + 1))?;
        let [open, close] = block else { return None };
        let code: Vec<String> = (open + 1..*close)
            .map(|at: usize| {
                let text: &str = doc(at).unwrap_or("");
                let cut: usize = indent.min(text.len() - text.trim_start().len());
                hidden(&text[cut..])
            })
            .collect();
        let text: String = code.join("\n");
        // rustdoc wraps code without a `fn main` in one.
        let wrapped: usize = usize::from(!text.contains("fn main"));
        let text: String = if wrapped == 1 { format!("fn main() {{\n{text}\n}}") } else { text };
        Some(Code { text, first: open + 2, wrapped })
    }
}

/// A line of a doctest as rustdoc compiles it: `# x` is `x`, `#` alone is empty, and `##` stands for `#`.
fn hidden(line: &str) -> String {
    let trimmed: &str = line.trim();
    if trimmed.starts_with("##") {
        line.replacen("##", "#", 1)
    } else if let Some(rest) = trimmed.strip_prefix("# ") {
        rest.to_owned()
    } else if trimmed == "#" {
        String::new()
    } else {
        line.to_owned()
    }
}
