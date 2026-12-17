// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The sites of each file read in this process, kept until the file changes.

use std::collections::BTreeMap;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use super::{FileSites, NotFound};

/// A file's sites, or why they could not be read, with the file's modification time and length then.
struct Entry {
    modified: SystemTime,
    len: u64,
    sites: Result<Arc<FileSites>, NotFound>,
}

/// The files read so far, by the path they were asked for by.
static FILES: Mutex<BTreeMap<PathBuf, Entry>> = Mutex::new(BTreeMap::new());

/// The sites of the file at `path`, read again only when its modification time or length changes.
pub fn file_sites(path: &Path) -> Result<Arc<FileSites>, NotFound> {
    let metadata: Metadata = fs::metadata(path).map_err(|_: std::io::Error| NotFound::Unread)?;
    let modified: SystemTime = metadata.modified().map_err(|_: std::io::Error| NotFound::Unread)?;
    let len: u64 = metadata.len();
    let mut files: MutexGuard<'_, BTreeMap<PathBuf, Entry>> = FILES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(entry) = files.get(path)
        && entry.modified == modified
        && entry.len == len
    {
        return entry.sites.clone();
    }
    let source: String = fs::read_to_string(path).map_err(|_: std::io::Error| NotFound::Unread)?;
    let sites: Result<Arc<FileSites>, NotFound> = FileSites::parse(&source).map(Arc::new);
    files.insert(path.to_path_buf(), Entry { modified, len, sites: sites.clone() });
    sites
}
