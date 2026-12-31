//! Reading a PR's code: its diff, what you have reviewed of it, and its text in colour.

pub mod colour;
pub mod diff;
pub mod editor;
pub mod html;
pub mod repo;
pub mod talk;

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use brd_model::PrId;
use brd_model::review::Opened;

use crate::sources::github::Github;
use crate::store::{self, Store};

const AGAIN: Duration = Duration::from_secs(600);

/// Read a PR as it is now. `looking`: you do, so what is pushed later is new to you.
pub fn open(store: &Mutex<Store>, id: &PrId, looking: bool) -> store::Result<Opened> {
    let read = || {
        let (pr, merge_base) = Github::new()?.open(id)?;
        let dir = repo::fetch(id, [&merge_base, &pr.head_sha])?;
        let files = repo::files(&dir, &merge_base, &pr.head_sha)?;
        Ok((pr, merge_base, files))
    };
    let (pr, merge_base, files) = read().map_err(store::Error::BadRequest)?;
    let lines: Vec<&str> = files.iter().flat_map(|f| f.ids()).collect();
    let mut s = store.lock().expect("store lock");
    let (reviewed, before) = s.opened(&pr, &lines, looking)?;
    Ok(Opened {
        pr,
        merge_base,
        files,
        reviewed,
        before,
    })
}

/// Count again what is left of the PRs you have begun and that were pushed to since. `failed`
/// holds the heads that could not be read, and when; they are asked for again after a while.
pub fn follow(store: &Mutex<Store>, failed: &mut HashMap<String, Instant>) -> store::Result<()> {
    failed.retain(|_, at| at.elapsed() < AGAIN);
    let moved = store.lock().expect("store lock").moved()?;
    for (id, head) in moved {
        if failed.contains_key(&head) {
            continue;
        }
        if let Err(e) = open(store, &id, false) {
            eprintln!("brd: {}: {e}", id.short());
            failed.insert(head, Instant::now());
        }
    }
    Ok(())
}
