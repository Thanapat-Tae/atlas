//! Positions belong to one immutable set of sorted snapshots. A desktop
//! generation owns its cursor. No filenames, formatted rows or file handles
//! are stored in the history. Five root bits and twenty row bits suffice.
use super::*;
use crate::{Group, Pattern, Query, Results, display_name, encoded_size};
use std::{cmp::Reverse, collections::BinaryHeap, ops::Range};

type Checked = (String, fs::Metadata);
type Cancel<'a> = dyn Fn() -> bool + Sync + 'a;
struct Window<'a> {
    limit: usize,
    bytes: usize,
    desktop: Option<&'a Cancel<'a>>,
}
// Each entry owns its result slot, so completion order cannot affect rank.
// Bound both concurrent file handles and time between cancellation checks.
const LANES: usize = 6;
const WAVE: usize = BATCH + 1;
struct Candidate<'a> {
    key: u32,
    path: &'a Path,
    checked: Option<io::Result<Checked>>,
}
fn inspect(rows: &mut [Candidate<'_>], cancel: &Cancel<'_>) {
    for row in rows {
        if cancel() {
            return;
        }
        row.checked = Some(windows::checked_hit(row.path));
    }
}
fn verify_wave(rows: &mut [Candidate<'_>], cancel: &Cancel<'_>) {
    if rows.len() <= 24 {
        inspect(rows, cancel);
        return;
    }
    let size = rows.len().div_ceil(LANES);
    // https://doc.rust-lang.org/std/thread/struct.Builder.html#method.spawn_scoped
    std::thread::scope(|scope| {
        let mut chunks = rows.chunks_mut(size);
        let Some(local) = chunks.next() else { return };
        for chunk in chunks {
            // If the OS denies another thread, the caller finishes its
            // unclaimed slots after all scoped tasks have joined.
            let _ = std::thread::Builder::new().spawn_scoped(scope, move || inspect(chunk, cancel));
        }
        inspect(local, cancel);
    });
    for row in rows.iter_mut().filter(|r| r.checked.is_none()) {
        if cancel() {
            return;
        }
        row.checked = Some(windows::checked_hit(row.path));
    }
}

const ROW_BITS: u32 = 20;
const RESPONSE: usize = 4_194_304 - 1024;
pub const BATCH: usize = 200;

fn needle(q: &Query) -> Option<&str> {
    q.terms.iter().find_map(|term| match &term.pattern {
        Pattern::Fragment(s) if !term.exclude => Some(s.as_str()),
        _ => None,
    })
}
fn rank(name: &str, prefix: Option<&str>) -> u8 {
    let Some(s) = prefix else { return 2 };
    if !name.starts_with(s) {
        return 2;
    }
    if name == s || Path::new(name).file_stem().is_some_and(|stem| stem == s) {
        0
    } else {
        1
    }
}

#[derive(Default)]
pub struct Cursor {
    tier: u8,
    ranges: Vec<Range<usize>>,
    // At most MAX_ENTRIES compact addresses across the current Plan.
    seen: Vec<u32>,
    skipped: usize,
    shown: usize,
}
impl Cursor {
    fn fill(
        &mut self,
        indexes: &[&Index],
        q: &Query,
        want: usize,
        mut verified: Option<(&mut Vec<Checked>, &Cancel<'_>)>,
        stop: &impl Fn() -> bool,
    ) -> Option<()> {
        let prefix = needle(q);
        if prefix.is_none() {
            self.tier = self.tier.max(2);
        }
        // Preserve the three legacy filename tiers, then merge additional
        // groups in the same deterministic name/path order across roots.
        let groups = q.groups();
        while self.seen.len() < want {
            let Some(&group) = groups.get(usize::from(self.tier.saturating_sub(2))) else {
                break;
            };
            if self.ranges.is_empty() {
                for idx in indexes {
                    let all = &idx.entries;
                    let range = if self.tier < 2
                        && let Some(s) = prefix
                    {
                        let start = all.partition_point(|e| e.name.as_str() < s);
                        let n = all.get(start..)?.partition_point(|e| e.name.starts_with(s));
                        start..start + n
                    } else {
                        0..all.len()
                    };
                    self.ranges.push(range);
                }
            }
            // A miss need not enter the global heap. Seek to the next
            // candidate in each sorted stream, but yield a frontier every
            // 256 rows so a sparse second root cannot stall a broad first
            // viewport. Positions point at (never beyond) pending heads.
            let mut heap = BinaryHeap::new();
            let mut positions = self.ranges.clone();
            let mut parents = vec![(None, 0); indexes.len()];
            let mut seek = |i: usize, r: &mut Range<usize>| {
                let index = *indexes.get(i)?;
                let parent = parents.get_mut(i)?;
                let limit = r.start + 255;
                while r.start < r.end {
                    if stop() {
                        return None;
                    }
                    let e = index.entries.get(r.start)?;
                    let hit = (group != Group::Filename || rank(&e.name, prefix) == self.tier)
                        && q.in_directory(group, &e.name, &e.path, &index.root, parent);
                    if hit || r.start == limit {
                        return Some(Some(Reverse((&e.name, &e.path, i, hit))));
                    }
                    r.start += 1;
                }
                Some(None)
            };
            for (i, r) in positions.iter_mut().enumerate() {
                if let Some(k) = seek(i, r)? {
                    heap.push(k);
                }
            }
            let mut wave = Vec::new();
            while !heap.is_empty() {
                let take = (want - self.seen.len()).min(WAVE);
                while wave.len() < take
                    && let Some(Reverse((_, path, i, hit))) = heap.pop()
                {
                    let r = positions.get_mut(i)?;
                    let pos = r.start;
                    r.start += 1;
                    if let Some(k) = seek(i, r)? {
                        heap.push(k);
                    }
                    if hit {
                        wave.push(Candidate {
                            path,
                            key: (u32::try_from(i).ok()? << ROW_BITS) | u32::try_from(pos).ok()?,
                            checked: None,
                        });
                    }
                }
                if let Some((_, cancel)) = verified.as_ref() {
                    if self.skipped == 0 && q.filters.is_empty() {
                        verify_wave(&mut wave, *cancel)
                    } else {
                        inspect(&mut wave, *cancel)
                    }
                }
                if stop() {
                    return None;
                }
                for Candidate { key, path, checked } in wave.drain(..) {
                    let (id, mut metadata) = match checked {
                        Some(Ok((id, meta))) => (Some(id), Some(meta)),
                        None if verified.is_none() && crate::accessible(path) => (None, None),
                        _ => {
                            self.skipped += 1;
                            continue;
                        }
                    };
                    let root = &indexes.get((key >> ROW_BITS) as usize)?.root;
                    match q.filters.iter().try_fold(true, |ok, f| {
                        if ok {
                            f.matches(path, root, &mut metadata)
                        } else {
                            Some(false)
                        }
                    }) {
                        Some(true) => {}
                        Some(false) => continue,
                        None => {
                            self.skipped += 1;
                            continue;
                        }
                    }
                    if let Some((rows, _)) = verified.as_mut() {
                        rows.push((id?, metadata?));
                    }
                    self.seen.push(key);
                }
                self.ranges.clone_from(&positions);
                if self.seen.len() >= want {
                    return Some(());
                }
            }

            self.tier += 1;
            self.ranges.clear();
        }
        Some(())
    }
    pub fn shown(&self) -> usize {
        self.shown
    }

    /// Pass only the owning generation's indexes and query. None invalidates
    /// the cursor (cancellation, changed access, or an invalid request).
    pub fn batch<'a>(
        &mut self,
        indexes: &[&'a Index],
        q: &Query,
        start: usize,
        stop: impl Fn() -> bool,
    ) -> Option<Results<'a>> {
        self.read(indexes, q, start, BATCH, RESPONSE, stop)
    }
    fn read<'a>(
        &mut self,
        indexes: &[&'a Index],
        q: &Query,
        start: usize,
        limit: usize,
        budget: usize,
        stop: impl Fn() -> bool,
    ) -> Option<Results<'a>> {
        self.collect(
            indexes,
            q,
            start,
            Window {
                limit,
                bytes: budget,
                desktop: None,
            },
            stop,
        )
        .map(|(r, _)| r)
    }
    /// Validate access, identity and metadata together during this call.
    /// The lookahead is never a permission grant for the next delivery.
    pub fn deliver<'a>(
        &mut self,
        indexes: &[&'a Index],
        q: &Query,
        start: usize,
        limit: usize,
        stop: impl Fn() -> bool + Sync,
    ) -> Option<(Results<'a>, Vec<Checked>)> {
        self.collect(
            indexes,
            q,
            start,
            Window {
                limit: limit.clamp(1, BATCH),
                bytes: RESPONSE,
                desktop: Some(&stop),
            },
            &stop,
        )
    }
    fn collect<'a>(
        &mut self,
        indexes: &[&'a Index],
        q: &Query,
        start: usize,
        window: Window,
        stop: impl Fn() -> bool,
    ) -> Option<(Results<'a>, Vec<Checked>)> {
        let Window {
            limit,
            bytes: budget,
            desktop,
        } = window;
        if stop()
            || start > self.shown
            || indexes.len() > MAX_LOCATIONS
            || indexes.iter().map(|v| v.count()).sum::<usize>() > MAX_ENTRIES
            || indexes.iter().any(|v| v.offline())
        {
            return None;
        }
        let old = self.seen.len();
        let end = if start < self.shown {
            self.shown.min(start + limit)
        } else {
            start + limit
        };
        let mut fresh = vec![];
        self.fill(
            indexes,
            q,
            end + 1,
            desktop.map(|cancel| (&mut fresh, cancel)),
            &stop,
        )?;
        let mut details = vec![];
        let mut history = vec![];
        let mut out = Results::default();
        let mut left = budget;
        for (row, key) in self.seen.iter().enumerate().skip(start).take(end - start) {
            if stop() {
                return None;
            }
            let idx = indexes.get((key >> ROW_BITS) as usize)?;
            let entry = idx.entries.get((key & ((1 << ROW_BITS) - 1)) as usize)?;
            if desktop.is_none() && row < old && !crate::accessible(&entry.path) {
                return None;
            }
            let spans = q.spans(&display_name(entry.path.file_name()?));
            let size = encoded_size(&entry.path) + 3 + 44 * spans.len();
            if size > left {
                if out.paths.is_empty() {
                    return None;
                }
                out.message_limit = true;
                break;
            }
            if desktop.is_some() && row < old {
                history.push(Candidate {
                    key: *key,
                    path: &entry.path,
                    checked: None,
                });
            }
            left -= size;
            out.paths.push(&entry.path);
            out.name_ranges.push(spans);
        }
        if let Some(cancel) = desktop {
            // Revalidate every history address, including lookahead, in
            // the same bounded lanes as forward delivery. History always
            // precedes new rows and slots keep their original rank.
            verify_wave(&mut history, cancel);
            for row in history {
                details.push(row.checked?.ok()?);
            }
            let remaining = out.paths.len().checked_sub(details.len())?;
            details.extend(fresh.into_iter().take(remaining));
            if details.len() != out.paths.len() {
                return None;
            }
        }
        // Keep the old high water mark on preemption. Any compact addresses
        // reached so far are revalidated on the next call.
        if stop() {
            return None;
        }
        self.shown = self.shown.max(start + out.paths.len());
        out.total = self.shown;
        out.lower_bound = self.seen.len() > self.shown;
        out.unavailable = self.skipped;
        Some((out, details))
    }
}

pub(super) fn limited<'a>(
    indexes: &[&'a Index],
    q: &Query,
    limit: usize,
    stop: impl Fn() -> bool,
) -> Option<Results<'a>> {
    let mut cursor = Cursor::default();
    cursor.fill(indexes, q, crate::MAX_RESULTS + 1, None, &stop)?;
    let mut result = cursor.read(indexes, q, 0, limit.min(crate::MAX_RESULTS), RESPONSE, stop)?;
    result.total = cursor.seen.len();
    result.lower_bound = result.total > crate::MAX_RESULTS;
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srch_5_sec_7_wave_capacity_and_interruption() -> io::Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let root = std::env::temp_dir().join(format!("atlas-lanes-{}", std::process::id()));
        fs::create_dir(&root)?;
        let present = root.join("合同.txt");
        let absent = root.join("รายงาน.txt");
        fs::File::create_new(&present)?;
        let id = crate::file_identity(&present)?;
        let mut rows: Vec<_> = (0..WAVE)
            .map(|i| Candidate {
                key: i as u32,
                path: if i % 3 == 0 { &absent } else { &present },
                checked: None,
            })
            .collect();
        let n = AtomicUsize::new(0);
        verify_wave(&mut rows, &|| n.fetch_add(1, Ordering::Relaxed) >= 8);
        assert_eq!(rows.iter().filter(|r| r.checked.is_some()).count(), 8);
        verify_wave(&mut rows, &|| false);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.key, i as u32);
            match row.checked.as_ref() {
                Some(Ok((actual, _))) if i % 3 != 0 => assert_eq!(actual, &id),
                Some(Err(_)) if i % 3 == 0 => {}
                _ => panic!("verification slot did not match its input"),
            }
        }
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn srch_5_verified_byte_splits_cancel_and_recheck() -> io::Result<()> {
        use io::ErrorKind::InvalidData;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let sandbox = std::env::temp_dir().join(format!("atlas-live-{}", std::process::id()));
        fs::create_dir(&sandbox)?;
        let dir = sandbox.join("root");
        fs::create_dir(&dir)?;
        let mut paths = vec![];
        for n in 0..32 {
            let path = dir.join(format!("รายงาน 合同 {n:02}.txt"));
            fs::write(&path, [n])?;
            paths.push(path);
        }
        let idx = Index::scan(&dir)?;
        let roots = [&idx];
        let q = Query::parse("ext:txt size:1").map_err(|_| InvalidData)?;
        let mut cursor = Cursor::default();
        let calls = AtomicUsize::new(0);
        assert!(
            cursor
                .deliver(&roots, &q, 0, 24, || {
                    calls.fetch_add(1, Ordering::Relaxed) >= 8
                })
                .is_none()
        );
        assert_eq!(cursor.shown(), 0);
        let budget = paths
            .first()
            .map(|p| encoded_size(p) + 3 + 44)
            .ok_or(InvalidData)?;
        let mut i = 0;
        while i < paths.len() {
            let (r, details) = cursor
                .collect(
                    &roots,
                    &q,
                    i,
                    Window {
                        limit: 24,
                        bytes: budget,
                        desktop: Some(&|| false),
                    },
                    || false,
                )
                .ok_or(InvalidData)?;
            assert!(!details.is_empty());
            assert_eq!(details.len(), r.paths.len());
            assert!(r.message_limit || !r.lower_bound);
            for (path, (id, meta)) in r.paths.into_iter().zip(details) {
                assert_eq!(Some(path), paths.get(i).map(PathBuf::as_path));
                assert_eq!(id, crate::file_identity(path)?);
                assert_eq!(meta.len(), 1);
                i += 1;
            }
        }
        let last = paths.last().ok_or(InvalidData)?;
        fs::remove_file(last)?;
        assert!(cursor.deliver(&roots, &q, 31, 200, || false).is_none());
        fs::rename(&dir, dir.with_extension("revoked"))?;
        assert!(cursor.deliver(&roots, &q, 0, 24, || false).is_none());
        fs::remove_dir_all(sandbox)?;
        Ok(())
    }
    #[test]
    fn srch_6_byte_budget_advances_without_reranking() -> io::Result<()> {
        use io::ErrorKind::InvalidData;
        const {
            assert!(MAX_ENTRIES <= 1 << ROW_BITS && MAX_LOCATIONS <= 1 << (32 - ROW_BITS));
        }
        let dir = std::env::temp_dir().join(format!("atlas-bytes-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let mut paths = vec![];
        for n in 0..11 {
            let path = dir.join(format!("row{n:02}.txt"));
            fs::File::create_new(&path)?;
            paths.push(path);
        }
        let idx = Index::scan(&dir)?;
        let q = Query::parse("ext:txt").map_err(|_| InvalidData)?;
        let budget = paths
            .first()
            .map(|p| encoded_size(p) + 3 + 44)
            .ok_or(InvalidData)?;
        let mut c = Cursor::default();
        let mut ordered = vec![];
        let mut shortened = 0;
        loop {
            let part = c
                .read(&[&idx], &q, ordered.len(), BATCH, budget, || false)
                .ok_or(InvalidData)?;
            assert!(!part.paths.is_empty());
            shortened += usize::from(part.message_limit);
            ordered.extend(part.paths);
            if !part.lower_bound {
                break;
            }
        }
        assert!(shortened > 0);
        assert_eq!(ordered, paths);
        for (i, path) in paths.iter().enumerate().rev() {
            let part = c
                .read(&[&idx], &q, i, BATCH, budget, || false)
                .ok_or(InvalidData)?;
            assert_eq!(part.paths, [path.as_path()]);
            assert_eq!(part.total, paths.len());
            assert_eq!(part.message_limit, i + 1 < paths.len());
        }
        assert!(c.batch(&[&idx], &q, 0, || true).is_none());
        assert!(c.batch(&[&idx], &q, 12, || false).is_none());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
