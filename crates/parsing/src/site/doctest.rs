// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! Standalone doctests: rustdoc names the doc comment each comes from in `UNSTABLE_RUSTDOC_TEST_PATH` and
//! `UNSTABLE_RUSTDOC_TEST_LINE`, and the sites are read from that comment's code as rustdoc takes it out (spec §4.3).

use std::path::Path;
use std::sync::Arc;

use super::{FileSites, NotFound, Position, file_sites};

/// A call to find among a file's sites: a `node!` by its tokens, or a `types!()`.
#[derive(Clone, Copy, Debug)]
pub enum SoughtCall<'a> {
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
    call: SoughtCall<'_>,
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
    call: SoughtCall<'_>,
) -> Result<(Arc<FileSites>, Position), NotFound> {
    let source: String = std::fs::read_to_string(file).map_err(|_: std::io::Error| NotFound::Unread)?;
    // rustdoc's lines count from its own text; the file's line is near the offset it gives plus that line.
    let near: usize = offset.saturating_add_unsigned(line).max(1).unsigned_abs();
    let code: DoctestCode = DoctestCode::around(&source, near).ok_or(NotFound::NoCall)?;
    let shown: String = crate::diagnostics::shown_file(file);
    let sites: FileSites = FileSites::parse_file(&code.text, &shown).map_err(|why: NotFound| match why {
        NotFound::Unparsed { message, at } => NotFound::Unparsed { message, at: code.in_file(&source, at) },
        other => other,
    })?;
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
fn locate(sites: &FileSites, guess: usize, column: usize, call: SoughtCall<'_>) -> Option<Position> {
    let lines: [usize; 3] = [guess, guess.saturating_sub(1), guess + 1];
    let candidates: Vec<Position> = match call {
        SoughtCall::Node(tokens) => sites
            .sites
            .iter()
            .filter(|site: &&super::Site| lines.contains(&site.position.line) && site.written_as(tokens))
            .map(|site: &super::Site| site.position)
            .collect(),
        SoughtCall::Types => sites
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
struct DoctestCode {
    /// Its text, in `fn main() { … }` where rustdoc wraps it.
    text: String,
    /// The file's line of its first line, from 1.
    first: usize,
    /// 1 where the text is wrapped in `fn main`, whose first line comes before the code.
    wrapped: usize,
}

impl DoctestCode {
    /// The fenced block of the doc comment around line `near` of `source` that holds that line, or one beside it.
    fn around(source: &str, near: usize) -> Option<DoctestCode> {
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
        // A fence opens a block, and only one of its character at least as long, with nothing after it, closes it:
        // a shorter one inside is the block's text (CommonMark).
        let fence = |at: usize| -> Option<(char, usize, bool)> {
            let text: &str = doc(at)?.trim_start();
            let mark: char = text.chars().next().filter(|c: &char| matches!(c, '`' | '~'))?;
            let length: usize = text.chars().take_while(|c: &char| *c == mark).count();
            (length >= 3).then(|| (mark, length, text[length * mark.len_utf8()..].trim().is_empty()))
        };
        let mut blocks: Vec<(usize, usize)> = Vec::new();
        let mut opened: Option<(usize, char, usize)> = None;
        for at in start..=end {
            let Some((mark, length, bare)) = fence(at) else { continue };
            match opened {
                None => opened = Some((at, mark, length)),
                Some((open, by, least)) if mark == by && length >= least && bare => {
                    blocks.push((open, at));
                    opened = None;
                }
                Some(_) => {}
            }
        }
        let (open, close): &(usize, usize) =
            blocks.iter().find(|(open, close): &&(usize, usize)| *open + 1 < near + 1 && near <= *close + 1)?;
        let code: Vec<String> = (open + 1..*close)
            .map(|at: usize| {
                let text: &str = doc(at).unwrap_or("");
                let cut: usize = indent.min(text.len() - text.trim_start().len());
                hidden(&text[cut..])
            })
            .collect();
        let text: String = code.join("\n");
        // rustdoc wraps code in `fn main` unless it parses with one among its items.
        let wrapped: usize = usize::from(!super::walk::has_main(&text));
        let text: String = if wrapped == 1 { format!("fn main() {{\n{text}\n}}") } else { text };
        Some(DoctestCode { text, first: open + 2, wrapped })
    }
}

impl DoctestCode {
    /// Where `at`, a position in the code's text, stands in `source`, the text of the file its doc comment is in; a
    /// position in the `fn main` rustdoc wraps it in stands at the code's first or last line.
    fn in_file(&self, source: &str, at: Position) -> Position {
        let lines: Vec<&str> = self.text.lines().collect();
        let code_lines: usize = lines.len().saturating_sub(2 * self.wrapped).max(1);
        let index: usize = at.line.saturating_sub(1 + self.wrapped).min(code_lines - 1);
        let line: usize = self.first + index;
        // The code's line is the end of the file's, after the comment's `///` and the indent rustdoc removes.
        let code: &str = lines.get(index + self.wrapped).copied().unwrap_or("");
        let shift: usize = match source.lines().nth(line - 1) {
            Some(written) if written.ends_with(code) && at.line > self.wrapped => {
                written.chars().count() - code.chars().count()
            }
            _ => 0,
        };
        Position { line, column: at.column + shift }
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
