// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The frontend on fixture files: the naming rule, the places it reaches, and the resolver.

use std::fs;
use std::path::PathBuf;

use super::Position;

mod places;
mod resolving;
mod rules;

/// Where each `needle` in `source` starts, as a macro's span would give it: in characters, past a byte-order mark.
fn positions(source: &str, needle: &str) -> Vec<Position> {
    let source: &str = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut found: Vec<Position> = Vec::new();
    for (index, line) in source.lines().enumerate() {
        for (byte, _) in line.match_indices(needle) {
            found.push(Position { line: index + 1, column: line[..byte].chars().count() + 1 });
        }
    }
    found
}

/// A scratch directory of this process, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    /// The directory `name` tells apart from this process's others.
    fn new(name: &str) -> Scratch {
        let path: PathBuf = std::env::temp_dir().join(format!("lithia-parsing-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).expect("a scratch directory");
        Scratch(path)
    }

    /// Writes `text` to `name` in the directory and returns its path.
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path: PathBuf = self.0.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("its directory");
        fs::write(&path, text).expect("written");
        path
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _: std::io::Result<()> = fs::remove_dir_all(&self.0);
    }
}
