// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The sites of each file read in this process: a file is read again only when its length or modification time
//! changes, or while that time is too recent to tell a later write apart, and parsed again when its content changes.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use super::{FileSites, NotFound};

/// A file's sites, or why they could not be parsed, with what tells whether the file changed since it was read.
struct Entry {
    /// The file's length when it was read.
    len: u64,
    /// Its modification time then, where the file system gives one.
    modified: Option<SystemTime>,
    /// Whether that time was too close to the read to tell a later write within the clock's resolution apart, so
    /// the next call reads and hashes the file again, as git does for a racily clean file.
    racy: bool,
    /// A hash of the content the sites were read from.
    content: u64,
    /// The crate names besides `lithia` that named lithia's macros when it was parsed (spec §4.3).
    names: Vec<String>,
    sites: Result<Arc<FileSites>, NotFound>,
}

/// The files read so far, by the path they were asked for by.
static FILES: Mutex<BTreeMap<PathBuf, Entry>> = Mutex::new(BTreeMap::new());

/// How close to a read a file's modification time may hide a later write of the same length: the coarsest clock of
/// a common file system, FAT's two seconds, and one more.
const RACY: Duration = Duration::from_secs(3);

thread_local! {
    /// The bytes of files this thread has read and hashed for their sites.
    static READ: Cell<usize> = const { Cell::new(0) };
}

/// The bytes of files this thread has read and hashed to find their sites, for tests of what a call costs.
#[doc(hidden)]
pub fn bytes_read() -> usize {
    READ.with(Cell::get)
}

/// A hash of a file's content: an edit that keeps the file's length and modification time, as two writes within the
/// clock's resolution can, is still a change.
fn hash(source: &str) -> u64 {
    let mut hasher: DefaultHasher = DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// The table of files read, however a panic left it.
fn files() -> MutexGuard<'static, BTreeMap<PathBuf, Entry>> {
    FILES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The sites of the file at `path`, read again only when its length or modification time changes or that time is
/// recent, and parsed again, outside the table's lock, only when its content changes ([spec §4.3]).
///
/// [spec §4.3]: https://lilybw.com/lithia/spec/#43-site
pub fn file_sites(path: &Path) -> Result<Arc<FileSites>, NotFound> {
    let checked: SystemTime = SystemTime::now();
    let metadata: std::fs::Metadata = std::fs::metadata(path).map_err(|_: std::io::Error| NotFound::Unread)?;
    let (len, modified): (u64, Option<SystemTime>) = (metadata.len(), metadata.modified().ok());
    let names: Vec<String> = crate::macros::lithia_names();
    if let Some(entry) = files().get(path)
        && (entry.len, entry.modified, entry.racy) == (len, modified, false)
        && entry.names == names
    {
        return entry.sites.clone();
    }
    let source: String = std::fs::read_to_string(path).map_err(|_: std::io::Error| NotFound::Unread)?;
    READ.with(|read: &Cell<usize>| read.set(read.get() + source.len()));
    let content: u64 = hash(&source);
    // A write after this read within the clock's resolution would keep the time read, and maybe the length.
    let racy: bool = modified
        .is_none_or(|modified: SystemTime| modified.checked_add(RACY).is_none_or(|end: SystemTime| end > checked));
    if let Some(entry) = files().get_mut(path)
        && entry.content == content
        && entry.names == names
    {
        (entry.len, entry.modified, entry.racy) = (len, modified, racy);
        return entry.sites.clone();
    }
    let shown: String = crate::diagnostics::shown_file(path);
    let sites: Result<Arc<FileSites>, NotFound> = FileSites::parse_file(&source, &shown).map(Arc::new);
    files().insert(path.to_path_buf(), Entry { len, modified, racy, content, names, sites: sites.clone() });
    sites
}
