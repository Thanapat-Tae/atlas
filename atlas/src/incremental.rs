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

    /// Apply a bounded delta atomically. On error keep the old snapshot
    /// as a hint subject to live verification and schedule reconciliation.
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
                // A modification to an already indexed literal leaf is safe
                // only if the OS confirms the exact long spelling and access.
                // Never resolve ambiguous ancestors or infer a deleted alias.
                if event.kind != ChangeKind::Modify
                    || relative.parent().is_some_and(ambiguous)
                    || !idx.has_path(path)
                    || !crate::accessible(path)
                    || !fs::canonicalize(path).is_ok_and(|p| {
                        p.to_str().is_some_and(|s| {
                            Path::new(s.strip_prefix(r"\\?\").unwrap_or(s)) == path
                        })
                    })
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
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

        // Gather a delta without mutating the published snapshot. The
        // deadline, permission checks and subtree walks may all abort.
        let mut prune = BTreeSet::new();
        let mut positions = Vec::new();
        let mut additions = Vec::new();
        let mut capped = false;
        let mut skipped = 0;
        let mut unavailable = 0;
        let mut unavailable_dirs = Vec::new();
        // Group sibling metadata reads within this transaction. Validate the
        // entire parent chain and list permission, then check the binding again
        // before committing. Never reuse these proofs for delivery or actions.
        let share_parents = touched.len() > 3;
        let mut parents = BTreeMap::new();
        for (path, kind) in touched {
            if !keep() {
                return Err(interrupted());
            }
            if path.ancestors().skip(1).any(|p| prune.contains(p)) {
                continue;
            }
            let depth = path.components().count() - g.path.components().count();
            let name = fold(&display_name(path.file_name().ok_or_else(denied)?));
            let known = idx
                .entries
                .binary_search_by(|e| e.name.cmp(&name).then_with(|| e.path.as_path().cmp(path)))
                .ok();
            if let Some(pos) = known {
                positions.push(pos);
            }
            if kind == ChangeKind::Remove {
                if known.is_none() {
                    prune.insert(path);
                }
                continue;
            }
            if depth > MAX_DEPTH {
                capped = true;
                continue;
            }
            let parent = path.parent().ok_or_else(denied)?;
            let current = (|| {
                if !share_parents {
                    folder(parent)?;
                    windows::open(parent, true)?;
                    return fs::symlink_metadata(path);
                }
                if let std::collections::btree_map::Entry::Vacant(slot) = parents.entry(parent) {
                    folder(parent)?;
                    slot.insert(windows::identity(parent)?);
                }
                fs::symlink_metadata(path)
            })();
            match current {
                Ok(meta) if !skip(&meta) && (meta.is_file() || meta.is_dir()) => {
                    if meta.is_dir() && windows::open(path, true).is_err() {
                        skipped += 1;
                        prune.insert(path);
                        continue;
                    }
                    if meta.is_dir()
                        && kind == ChangeKind::Modify
                        && known.is_none()
                        && !idx.unavailable_dirs.contains(path)
                    {
                        continue;
                    }
                    let file = meta.is_file();
                    additions.push((path, meta, depth, name));
                    if file && (known.is_some() || !removed.contains(path)) {
                        continue;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Ok(meta) if meta.is_dir() => {
                    skipped += 1;
                    unavailable += 1;
                    unavailable_dirs.push(path.to_owned());
                }
                _ => {
                    skipped += 1;
                    unavailable += 1;
                }
            }
            prune.insert(path);
        }

        // Structural changes need a descendant check, not repeated Windows
        // component parsing for every entry and every notice. Include the
        // separator so sibling names cannot mask a matching parent.
        if !prune.is_empty() {
            let prefixes = prune
                .iter()
                .map(|p| {
                    let mut key = p.as_os_str().as_encoded_bytes().to_vec();
                    key.push(b'\\');
                    key
                })
                .collect::<BTreeSet<_>>();
            for (i, e) in idx.entries.iter().enumerate() {
                if i.is_multiple_of(512) && !keep() {
                    return Err(interrupted());
                }
                let raw = e.path.as_os_str().as_encoded_bytes();
                if prefixes
                    .range::<[u8], _>((Unbounded, Included(raw)))
                    .next_back()
                    .is_some_and(|p| raw.starts_with(p))
                {
                    positions.push(i);
                }
            }
        }
        positions.sort_unstable();
        positions.dedup();
        let max = max.min(MAX_ENTRIES);
        let bytes = bytes.min(MAX_STORAGE);
        let count = idx.count() - positions.len();
        let mut used = idx.storage_bytes()
            - positions
                .iter()
                .map(|&i| cost(&idx.entries[i]))
                .sum::<usize>();
        if count > max || used > bytes {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut incoming: Vec<Entry> = Vec::new();
        let mut restricted = 0;
        for (path, meta, depth, name) in additions {
            if !keep() {
                return Err(interrupted());
            }
            if meta.is_dir() {
                if depth >= MAX_DEPTH {
                    skipped += 1;
                    continue;
                }
                let mut subtree = Index::walk_filtered(
                    path,
                    max - count - incoming.len(),
                    bytes - used,
                    MAX_DEPTH - depth,
                    |_| keep(),
                    |p| self.allows(g, p),
                )?;
                if !self.allows(g, path) || subtree.offline() {
                    return Err(denied());
                }
                used += subtree.storage_bytes();
                skipped += subtree.skipped;
                restricted += subtree.restricted;
                unavailable += subtree.unavailable;
                unavailable_dirs.extend(subtree.unavailable_dirs);
                capped |= subtree.capped;
                incoming.append(&mut subtree.entries);
            } else {
                let entry = Entry::new(path.to_owned(), name, &meta);
                if count + incoming.len() == max || used + cost(&entry) > bytes {
                    capped = true;
                    break;
                }
                used += cost(&entry);
                incoming.push(entry);
            }
        }
        for (parent, identity) in parents {
            if !keep() {
                return Err(interrupted());
            }
            folder(parent)?;
            if windows::identity(parent)? != identity {
                return Err(denied());
            }
        }
        if !self.valid(n) {
            return Err(denied());
        }
        if !keep() {
            return Err(interrupted());
        }
        // Commit only prepared edits. No further filesystem calls, cancellation
        // or fallible validation can strand a half-applied snapshot.
        if positions.len() <= 8 {
            for &i in positions.iter().rev() {
                idx.entries.remove(i);
            }
        } else {
            let mut next = positions.into_iter().peekable();
            let mut i = 0;
            idx.entries.retain(|_| {
                let remove = next.peek() == Some(&i);
                if remove {
                    next.next();
                }
                i += 1;
                !remove
            });
        }
        if incoming.len() <= 16 {
            for entry in incoming {
                let pos = idx.entries.partition_point(|e| {
                    e.name
                        .cmp(&entry.name)
                        .then_with(|| e.path.cmp(&entry.path))
                        .is_lt()
                });
                idx.entries.insert(pos, entry);
            }
        } else {
            idx.entries.append(&mut incoming);
            idx.entries
                .sort_unstable_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
        }
        if !prune.is_empty() {
            let before = idx.unavailable_dirs.len();
            idx.unavailable_dirs
                .retain(|p| !p.ancestors().any(|a| prune.contains(a)));
            let cleared = before - idx.unavailable_dirs.len();
            idx.skipped = idx.skipped.saturating_sub(cleared);
            idx.unavailable = idx.unavailable.saturating_sub(cleared);
        }
        for path in unavailable_dirs {
            idx.mark_directory(path);
        }
        idx.used_bytes = used;
        idx.skipped += skipped;
        idx.restricted += restricted;
        idx.unavailable += unavailable;
        idx.capped |= capped;
        Ok(true)
    }
}

#[cfg(test)]
#[path = "incremental_tests.rs"]
mod tests;
