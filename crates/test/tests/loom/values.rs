// SPDX-FileCopyrightText: 2026 lithia Authors
// SPDX-License-Identifier: MPL-2.0

//! The word cell a value of a word type lives in: readers take no lock, so each ordering of its
//! sequence count is what keeps a read whole and after its stamp (spec §6.1, §11.4 step 5).

use super::*;
use lithia::__private::model::WordModel;
use loom::sync::atomic::AtomicU64;

/// A read that returns a new word sees its stamp, taken before the count let readers in.
#[test]
fn a_word_is_read_only_once_its_stamp_is_taken() {
    check(|| {
        let cell: Arc<WordModel> = Arc::new(WordModel::new(Some(0)));
        let stamp: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
        let writer: loom::thread::JoinHandle<()> = {
            let (cell, stamp): (Arc<WordModel>, Arc<AtomicU64>) = (cell.clone(), stamp.clone());
            loom::thread::spawn(move || cell.store_then(1, || stamp.store(1, Ordering::Relaxed)))
        };
        if cell.load() == Some(1) {
            assert_eq!(stamp.load(Ordering::Relaxed), 1, "a word was read before its stamp was taken");
        }
        writer.join().unwrap();
        assert_eq!(cell.load(), Some(1));
    });
}

/// A read of a cell that was empty returns nothing or the word written, never the bits it held before.
#[test]
fn a_word_read_as_it_is_first_written_is_none_or_the_word() {
    check(|| {
        let cell: Arc<WordModel> = Arc::new(WordModel::new(None));
        let writer: loom::thread::JoinHandle<()> = {
            let cell: Arc<WordModel> = cell.clone();
            loom::thread::spawn(move || cell.store_then(7, || ()))
        };
        let read: Option<u64> = cell.load();
        assert!(matches!(read, None | Some(7)), "read {read:?} of a cell only 7 was written to");
        writer.join().unwrap();
    });
}
