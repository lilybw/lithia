// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The sites of each file read in this process, kept until the file's content changes.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{FileSites, NotFound};

/// A file's sites, or why they could not be parsed, with a hash of the content they were read from.
struct Entry {
    content: u64,
    sites: Result<Arc<FileSites>, NotFound>,
}

/// The files read so far, by the path they were asked for by.
static FILES: Mutex<BTreeMap<PathBuf, Entry>> = Mutex::new(BTreeMap::new());

/// A hash of a file's content, which keys its entry: an edit that keeps the file's length and
/// modification time, as two writes within the clock's resolution can, is still a change.
fn hash(source: &str) -> u64 {
    let mut hasher: DefaultHasher = DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// The sites of the file at `path`, read on every call and parsed again only when its content changes.
pub fn file_sites(path: &Path) -> Result<Arc<FileSites>, NotFound> {
    let source: String = std::fs::read_to_string(path).map_err(|_: std::io::Error| NotFound::Unread)?;
    let content: u64 = hash(&source);
    let mut files: MutexGuard<'_, BTreeMap<PathBuf, Entry>> = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = files.get(path)
        && entry.content == content
    {
        return entry.sites.clone();
    }
    let sites: Result<Arc<FileSites>, NotFound> = FileSites::parse(&source).map(Arc::new);
    files.insert(path.to_path_buf(), Entry { content, sites: sites.clone() });
    sites
}
