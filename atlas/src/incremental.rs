//! Event paths are invalidations, never authority. Recheck policy, identity,
//! attributes and parent access before touching a path. No directory walk
//! for ordinary file edits, including parent last-write notifications.
use super::*;
use crate::{Change, ChangeKind, Entry, Watcher, display_name, fold, skip};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Included, Unbounded};

fn cost(entry: &Entry) -> usize {
    entry.path.as_os_str().len() + entry.name.capacity() + size_of::<Entry>()
}

fn interrupted() -> io::Error {
    io::ErrorKind::Interrupted.into()
}

// FILE_NOTIFY_INFORMATION may report an 8.3 alias instead of the long
// name. Do not accept such a spelling as proof of a permitted ancestor.
fn ambiguous(path: &Path) -> bool {
    path.components().any(|part| {
        let raw = part.as_os_str().as_encoded_bytes();
        raw.len() <= 12
            && raw
                .windows(2)
                .any(|w| w[0] == b'~' && w[1].is_ascii_digit())
    })
}

impl Plan {
    /// Discard excluded and private events before they enter the worker queue.
    /// A moved exclusion invalidates this plan, even when the move went out
    /// of scope. On error the caller must stop using the watcher.
    pub fn changes(&self, n: usize, watcher: &mut Watcher, ms: u32) -> io::Result<Vec<Change>> {
        let g = self.roots.get(n).ok_or_else(denied)?;
        if !watcher.watches(&g.path, &g.id) {
            return Err(denied());
        }
        let mut batch = watcher.changes(ms)?;
        if !batch.is_empty() && !self.valid(n) {
            return Err(denied());
        }
        batch.retain(|event| self.allows(g, &event.path));
        Ok(batch)
    }

    /// Apply one bounded batch to an unpublished snapshot. On any error
    /// (including cancellation) discard the snapshot and reconcile.
    pub fn update(
        &self,
        n: usize,
        idx: &mut Index,
        changes: &[Change],
        max: usize,
        bytes: usize,
        mut keep: impl FnMut() -> bool,
    ) -> io::Result<bool> {
        let g = self.roots.get(n).ok_or_else(denied)?;
        if idx.root != g.path || idx.identity != g.id || !self.valid(n) {
            return Err(denied());
        }
        if changes.len() > windows::MAX_BATCH
            || changes
                .iter()
                .map(|v| v.path.as_os_str().len())
                .sum::<usize>()
                > windows::MAX_NAMES
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // Keep the last structural event. A write immediately after a
        // create does not erase the need to inspect a new directory.
        let mut touched = BTreeMap::new();
        let mut removed = BTreeSet::new();
        for event in changes {
            let path = event.path.as_path();
            let relative = path.strip_prefix(&g.path).map_err(|_| denied())?;
            if relative.as_os_str().is_empty()
                || relative
                    .components()
                    .any(|part| !matches!(part, Component::Normal(_)))
            {
                return Err(denied());
            }
            if !self.allows(g, path) {
                continue;
            }
            if ambiguous(relative) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if event.kind == ChangeKind::Modify {
                touched.entry(path).or_insert(event.kind);
            } else {
                if event.kind == ChangeKind::Remove {
                    removed.insert(path);
                }
                touched.insert(path, event.kind);
            }
        }
        if touched.is_empty() {
            return Ok(false);
        }

        // Tiny file batches can use binary search on the existing sorted
        // snapshot. For a burst, compact and sort once instead of repeatedly
        // shifting the tail of a potentially million-entry vector.
        let small = touched.len() <= 8;
        let mut prune = BTreeSet::new();
        let mut add = Vec::new();
        for (path, kind) in touched {
            if !keep() {
                return Err(interrupted());
            }
            // An ancestor was already removed or will be scanned once.
            if path.ancestors().skip(1).any(|p| prune.contains(p)) {
                continue;
            }
            let depth = path.components().count() - g.path.components().count();
            let mut known_file = false;
            if small {
                let name = fold(&display_name(path.file_name().ok_or_else(denied)?));
                if let Ok(pos) = idx.entries.binary_search_by(|e| {
                    e.name.cmp(&name).then_with(|| e.path.as_path().cmp(path))
                }) {
                    idx.entries.remove(pos);
                    known_file = true;
                }
            }
            if kind == ChangeKind::Remove {
                if !known_file {
                    prune.insert(path);
                }
                continue;
            }
            if depth > MAX_DEPTH {
                idx.capped = true;
                continue;
            }
            let parent = path.parent().ok_or_else(denied)?;
            let current = folder(parent)
                .and_then(|_| windows::open(parent, true))
                .and_then(|_| fs::symlink_metadata(path));
            match current {
                Ok(meta) if !skip(&meta) && (meta.is_file() || meta.is_dir()) => {
                    if meta.is_dir() && windows::open(path, true).is_err() {
                        idx.skipped += 1;
                        prune.insert(path);
                        continue;
                    }
                    if meta.is_dir() && kind == ChangeKind::Modify && !known_file {
                        // Directory timestamps change on child edits. Do not
                        // turn these notifications into a walk of siblings.
                        continue;
                    }
                    let file = meta.is_file();
                    add.push((path, meta, depth));
                    if file && small && (known_file || !removed.contains(path)) {
                        continue;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => {
                    idx.skipped += 1;
                    idx.unavailable += 1;
                }
            }
            prune.insert(path);
        }

        let max = max.min(MAX_ENTRIES);
        let bytes = bytes.min(MAX_STORAGE);
        // Non-overlapping prefixes in component order. The closest preceding
        // prefix is the only one that can cover this entry.
        if !prune.is_empty() {
            let mut visited = 0usize;
            let mut cancelled = false;
            idx.entries.retain(|entry| {
                if cancelled {
                    return true;
                }
                visited += 1;
                if visited.is_multiple_of(512) && !keep() {
                    cancelled = true;
                    return true;
                }
                !prune
                    .range::<Path, _>((Unbounded, Included(entry.path.as_path())))
                    .next_back()
                    .is_some_and(|prefix| entry.path.starts_with(prefix))
            });
            if cancelled {
                return Err(interrupted());
            }
        }
        let mut used = idx.storage_bytes();
        if idx.count() > max || used > bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let insert = small && add.iter().all(|(_, meta, _)| meta.is_file());
        for (path, meta, depth) in add {
            if !keep() {
                return Err(interrupted());
            }
            if meta.is_dir() {
                if depth >= MAX_DEPTH {
                    idx.skipped += 1;
                    continue;
                }
                let mut subtree = Index::walk_filtered(
                    path,
                    max - idx.count(),
                    bytes - used,
                    MAX_DEPTH - depth,
                    |_| keep(),
                    |p| self.allows(g, p),
                )?;
                used += subtree.storage_bytes();
                idx.skipped += subtree.skipped;
                idx.restricted += subtree.restricted;
                idx.unavailable += subtree.unavailable;
                idx.capped |= subtree.capped;
                idx.entries.append(&mut subtree.entries);
            } else {
                let name = fold(&display_name(path.file_name().ok_or_else(denied)?));
                let entry = Entry::new(path.to_owned(), name, &meta);
                used += cost(&entry);
                if idx.count() == max || used > bytes {
                    idx.capped = true;
                    break;
                }
                if insert {
                    let pos = idx.entries.partition_point(|e| {
                        e.name
                            .cmp(&entry.name)
                            .then_with(|| e.path.cmp(&entry.path))
                            .is_lt()
                    });
                    idx.entries.insert(pos, entry);
                } else {
                    idx.entries.push(entry);
                }
            }
        }
        if !insert {
            idx.entries
                .sort_unstable_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
        }
        if !self.valid(n) {
            return Err(denied());
        }
        Ok(true)
    }
}

#[cfg(test)]
#[path = "incremental_tests.rs"]
mod tests;
