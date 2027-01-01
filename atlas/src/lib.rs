//! Atlas. A bounded, read-only filename snapshot of one selected folder.
#![deny(unsafe_code)]
pub mod cli;

pub fn version() -> &'static str {
    include_str!("../../VERSION").trim()
}
mod filter;
#[cfg(windows)]
pub mod locations;
#[cfg(windows)]
pub mod session;
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(windows)]
pub use windows::{Change, ChangeKind, Watcher, file_identity};

// https://doc.rust-lang.org/std/os/windows/ffi/trait.OsStringExt.html
// Keep the raw path as identity. Angle brackets cannot occur literally in
// ordinary Windows names, so even two malformed names stay distinguishable.
pub fn display_name(value: &std::ffi::OsStr) -> std::borrow::Cow<'_, str> {
    if let Some(s) = value.to_str() {
        return s.into();
    }
    #[cfg(windows)]
    {
        use std::{fmt::Write, os::windows::ffi::OsStrExt};
        let mut text = String::new();
        for unit in char::decode_utf16(value.encode_wide()) {
            match unit {
                Ok(c) => text.push(c),
                Err(e) => {
                    let _ = write!(text, "<U+{:04X}>", e.unpaired_surrogate());
                }
            }
        }
        text.into()
    }
    #[cfg(not(windows))]
    {
        value.to_string_lossy()
    }
}

// Verify every ancestor, the leaf attributes and parent listing permission
// for each operation. A successful result alone never authorizes the leaf.
fn valid_path(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if folder(parent).is_err()
        || !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !skip(&m))
    {
        return false;
    }
    #[cfg(windows)]
    {
        windows::open(parent, true).is_ok()
    }
    #[cfg(not(windows))]
    {
        true
    }
}
pub fn accessible(path: &Path) -> bool {
    if !valid_path(path) {
        return false;
    }
    #[cfg(windows)]
    {
        windows::open(path, false).is_ok()
    }
    #[cfg(not(windows))]
    {
        fs::File::open(path).is_ok()
    }
}
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const MAX_CHARS: usize = 1024;
pub const MAX_TERMS: usize = 32;
pub const MAX_RESULTS: usize = 500;
pub const MAX_ENTRIES: usize = 1_000_000;
pub const MAX_STORAGE: usize = 192 * 1024 * 1024;
const MAX_DEPTH: usize = 128;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    TooLong,
    TooMany,
    Quote,
    Empty,
    Content,
    Filter,
    Metadata,
}
impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Self::TooLong => "QUERY_TOO_LONG",
            Self::TooMany => "TOO_MANY_TERMS",
            Self::Quote => "UNCLOSED_QUOTE",
            Self::Empty => "EMPTY_TERM",
            Self::Content => "CONTENTS_UNAVAILABLE",
            Self::Filter => "INVALID_EXTENSION",
            Self::Metadata => "INVALID_METADATA_FILTER",
        }
    }
}
fn nfkc(input: &str) -> std::borrow::Cow<'_, str> {
    #[cfg(windows)]
    if let Some(s) = windows::nfkc(input) {
        return s.into();
    }
    input.into()
}
fn fold(input: &str) -> String {
    if input.bytes().all(|b| (33..=126).contains(&b)) {
        return input.to_ascii_lowercase();
    }
    normalize(&nfkc(input), |_, _, _| {})
}

// Prefixes are needed only for visible, compatibility-normalized names.
// Composition can replace several preceding scalars. Keep the whole source
// span of the changed suffix, including the original combining marks.
fn mapped_name(input: &str) -> (String, Vec<(usize, usize)>) {
    let normalized = nfkc(input);
    let mut source = Vec::new();
    if normalized != input {
        let mut previous = String::new();
        for (start, c) in input.char_indices() {
            let end = start + c.len_utf8();
            let Some(prefix) = input.get(..end) else {
                break;
            };
            let next = nfkc(prefix);
            let keep = previous
                .chars()
                .zip(next.chars())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum::<usize>();
            let left = source.get(keep).copied().map_or(start, |(s, _)| s);
            source.truncate(keep);
            source.resize(next.len(), (left, end));
            previous = next.into_owned();
        }
    }
    let mut map = Vec::new();
    let name = normalize(&normalized, |n, start, end| {
        let left = source.get(start).map_or(start, |&(s, _)| s);
        let right = source.get(end.saturating_sub(1)).map_or(end, |&(_, e)| e);
        map.extend(std::iter::repeat_n((left, right), n));
    });
    (name, map)
}
// Each normalized byte refers to a complete scalar (or whitespace run)
// in the original string. The index walk does not allocate an offset map.
fn normalize(input: &str, mut origin: impl FnMut(usize, usize, usize)) -> String {
    let mut out = String::new();
    let mut space = None;
    for (start, c) in input.char_indices() {
        if c.is_whitespace() {
            if !out.is_empty() {
                space.get_or_insert(start);
            }
            continue;
        }
        if let Some(from) = space.take() {
            out.push(' ');
            origin(1, from, start);
        }
        let mapped = match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            _ => c,
        };
        let before = out.len();
        out.extend(mapped.to_lowercase());
        origin(out.len() - before, start, start + c.len_utf8());
    }
    out
}
enum Pattern {
    Fragment(String),
    Extensions(Vec<String>),
}
struct Term {
    exclude: bool,
    plain: bool,
    pattern: Pattern,
}
impl Term {
    fn in_name(&self, name: &str) -> bool {
        match &self.pattern {
            Pattern::Fragment(s) => name.contains(s),
            Pattern::Extensions(values) => Path::new(name)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| values.iter().any(|s| s == e)),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Filename,
    Mixed,
    Folder,
}
pub struct Query {
    terms: Vec<Term>,
    filters: Vec<filter::Filter>,
    pub unknown_filter: bool,
}
impl Query {
    pub fn parse(text: &str) -> Result<Self, Error> {
        if text.chars().count() > MAX_CHARS {
            return Err(Error::TooLong);
        }
        let mut result = Self {
            terms: Vec::new(),
            filters: Vec::new(),
            unknown_filter: false,
        };
        let mut token = String::new();
        let mut inside = false;
        let mut started = false;
        let mut literal = false;
        let mut quoted = false;
        for ch in text.chars().chain(std::iter::once(' ')) {
            if ch == '"' {
                quoted = true;
                if !started {
                    literal = true;
                }
                inside = !inside;
                started = true;
            } else if !inside && ch.is_whitespace() {
                if !started {
                    continue;
                }
                if result.terms.len() + result.filters.len() == MAX_TERMS {
                    return Err(Error::TooMany);
                }
                let raw = fold(&token);
                let exclude = !literal && raw.starts_with('-') && raw != "-";
                // Quotes anywhere in a word keep it filename-only. Preserve the
                // parser's existing leading-quote rule for explicit filters.
                let plain = !std::mem::take(&mut quoted) && !exclude && !raw.contains(':');
                let body = if exclude {
                    raw.strip_prefix('-').ok_or(Error::Empty)?
                } else {
                    &raw
                };
                if !literal && let Some(filter) = filter::Filter::parse(body, exclude)? {
                    result.filters.push(filter);
                    started = false;
                    literal = false;
                    token.clear();
                    continue;
                }
                let pattern = if !literal
                    && let Some(ext) = body
                        .strip_prefix("ext:")
                        .or_else(|| body.strip_prefix("type:"))
                {
                    let values: Vec<String> = ext
                        .split(',')
                        .map(|s| s.trim_start_matches('.').to_owned())
                        .collect();
                    if values
                        .iter()
                        .any(|s| s.is_empty() || s.contains([' ', '.', '/', '\\']))
                    {
                        return Err(Error::Filter);
                    }
                    Pattern::Extensions(values)
                } else {
                    if !literal && body.starts_with("content:") {
                        return Err(Error::Content);
                    }
                    let value = if literal {
                        body
                    } else if let Some(n) = body.strip_prefix("name:") {
                        n
                    } else {
                        result.unknown_filter |= body.contains(':');
                        body
                    };
                    if value.is_empty() {
                        return Err(Error::Empty);
                    }
                    Pattern::Fragment(value.to_owned())
                };
                result.terms.push(Term {
                    exclude,
                    plain,
                    pattern,
                });
                started = false;
                literal = false;
                token.clear();
            } else {
                started = true;
                token.push(ch);
            }
        }
        if inside {
            return Err(Error::Quote);
        }
        Ok(result)
    }
    fn spans(&self, original: &str) -> Vec<[usize; 2]> {
        let (normalized, map) = mapped_name(original);
        let mut hits = vec![false; original.len()];
        for term in self.terms.iter().filter(|t| !t.exclude) {
            let (fragment, suffix) = match &term.pattern {
                Pattern::Fragment(f) => (f.as_str(), false),
                Pattern::Extensions(_) => {
                    let Some(ext) = Path::new(&normalized).extension().and_then(|s| s.to_str())
                    else {
                        continue;
                    };
                    (ext, true)
                }
            };
            for (i, _) in normalized.char_indices() {
                let end = i + fragment.len();
                if (suffix && end != normalized.len()) || normalized.get(i..end) != Some(fragment) {
                    continue;
                }
                if let (Some(&(left, _)), Some(&(_, right))) =
                    (map.get(i), map.get(end.saturating_sub(1)))
                    && let Some(bytes) = hits.get_mut(left..right)
                {
                    bytes.fill(true);
                }
            }
        }
        let mut spans = Vec::new();
        let mut start = None;
        for (i, hit) in hits.into_iter().chain(std::iter::once(false)).enumerate() {
            if hit {
                start.get_or_insert(i);
            } else if let Some(left) = start.take() {
                spans.push([left, i]);
            }
        }
        spans
    }
    fn matches(&self, name: &str) -> bool {
        self.terms.iter().all(|t| t.in_name(name) != t.exclude)
    }
    fn groups(&self) -> &'static [Group] {
        match self
            .terms
            .iter()
            .filter(|t| !t.exclude && matches!(t.pattern, Pattern::Fragment(_)))
            .count()
        {
            _ if !self.terms.iter().any(|t| t.plain) => &[Group::Filename],
            1 => &[Group::Filename, Group::Folder],
            _ => &[Group::Filename, Group::Mixed, Group::Folder],
        }
    }
    fn in_group(&self, group: Group, name: &str, path: &Path, root: &Path) -> bool {
        self.in_directory(group, name, path, root, &mut (None, 0))
    }
    // Each cursor pass owns at most one borrowed parent and a bit mask per
    // root. A page, a new query or a changed snapshot invalidates them all.
    fn in_directory<'a>(
        &self,
        group: Group,
        name: &str,
        path: &'a Path,
        root: &Path,
        prior: &mut (Option<&'a Path>, u32),
    ) -> bool {
        if group == Group::Filename {
            return self.matches(name);
        }
        let mut filename = false;
        // The parser caps the query at 32 terms. Keep only absent positive
        // words and fold each component at most once, even for duplicates.
        const { assert!(MAX_TERMS <= u32::BITS as usize) }
        let mut missing = 0u32;
        for (i, t) in self.terms.iter().enumerate() {
            if t.in_name(name) != t.exclude {
                filename |= !t.exclude && matches!(t.pattern, Pattern::Fragment(_));
            } else if t.plain {
                missing |= 1 << i;
            } else {
                return false;
            }
        }
        if missing == 0 || filename != (group == Group::Mixed) {
            return false;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        if prior.0.is_none_or(|p| p.as_os_str() != parent.as_os_str()) {
            let plain = self
                .terms
                .iter()
                .enumerate()
                .fold(0u32, |bits, (i, t)| bits | (u32::from(t.plain) << i));
            *prior = (Some(parent), self.absent(path, root, plain, |_| {}));
        }
        missing & prior.1 == 0
    }

    /// Return the nearest contributing components for a visible result.
    /// Work from the file towards its granted root, never beyond it.
    pub fn matched_folders(&self, path: &Path, root: &Path) -> Vec<String> {
        let mut clues = Vec::new();
        if let Some(file) = path.file_name() {
            let name = fold(&display_name(file));
            let mut missing = 0;
            for (i, term) in self.terms.iter().enumerate() {
                if term.plain && !term.in_name(&name) {
                    missing |= 1 << i;
                }
            }
            if missing != 0
                && self.absent(path, root, missing, |part| clues.push(part.to_owned())) != 0
            {
                clues.clear();
            }
        }
        clues.reverse();
        clues
    }

    fn absent(
        &self,
        path: &Path,
        root: &Path,
        mut missing: u32,
        mut matched: impl FnMut(&str),
    ) -> u32 {
        if root.as_os_str().is_empty() {
            return missing;
        }
        let Some(relative) = path.parent().and_then(|p| p.strip_prefix(root).ok()) else {
            return missing;
        };
        // Include the granted folder itself, never its ancestors or a drive
        // prefix. A plain word cannot span a separator.
        for part in relative.iter().rev().chain(root.file_name()) {
            let label = display_name(part);
            let normalized = fold(&label);
            let before = missing;
            for (i, term) in self.terms.iter().enumerate() {
                if missing & (1 << i) != 0 && term.in_name(&normalized) {
                    missing &= !(1 << i);
                }
            }
            if before != missing {
                matched(&label);
                if missing == 0 {
                    return 0;
                }
            }
        }
        missing
    }
}

#[derive(PartialEq, Eq)]
struct Entry {
    path: PathBuf,
    name: String,
    #[cfg(windows)]
    size: u64,
    #[cfg(windows)]
    written: u64,
}
impl Entry {
    fn new(path: PathBuf, name: String, _meta: &fs::Metadata) -> Self {
        #[cfg(windows)]
        use std::os::windows::fs::MetadataExt;
        Self {
            path,
            name,
            #[cfg(windows)]
            size: _meta.len(),
            #[cfg(windows)]
            written: _meta.last_write_time(),
        }
    }
}
pub struct Index {
    root: PathBuf,
    #[cfg(windows)]
    identity: String,
    entries: Vec<Entry>,
    // Maintained at insertion and at atomic delta commit. Avoid scanning a
    // million paths merely to budget a single notification.
    used_bytes: usize,
    pub skipped: usize,
    restricted: usize,
    unavailable: usize,
    // Transient markers only. A directory timestamp change normally needs
    // no walk, except when a formerly unavailable subtree returns.
    unavailable_dirs: std::collections::BTreeSet<PathBuf>,
    pub capped: bool,
}
#[derive(Default)]
pub struct Results<'a> {
    pub name_ranges: Vec<Vec<[usize; 2]>>,
    pub paths: Vec<&'a Path>,
    pub total: usize,
    pub unavailable: usize,
    pub lower_bound: bool,
    pub message_limit: bool,
}

// Skip reparse, offline and recall-on-access entries. Never open the contents.
// https://learn.microsoft.com/en-us/windows/win32/fileio/file-attribute-constants
#[cfg(windows)]
fn skip(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    skip_attributes(meta.file_attributes())
}
#[cfg(windows)]
fn skip_attributes(flags: u32) -> bool {
    flags & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0
}
#[cfg(windows)]
#[test]
fn idx_7_8_9_reparse_offline_and_recall_before_descent() {
    for kind in [0, 0x10, 0x20, 0x30] {
        assert!(!skip_attributes(kind));
        for unsafe_flag in [0x400, 0x1000, 0x40000, 0x400000] {
            assert!(skip_attributes(kind | unsafe_flag));
        }
    }
}
#[cfg(not(windows))]
fn skip(meta: &fs::Metadata) -> bool {
    meta.is_symlink()
}

fn folder(root: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(root)?;
    #[cfg(windows)]
    if !matches!(absolute.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    #[cfg(windows)]
    if !windows::local(&absolute) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for component in absolute.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if component.parent().is_none() && !component.has_root() {
            continue;
        }
        let meta = fs::symlink_metadata(component)?;
        if !meta.is_dir() || skip(&meta) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    Ok(absolute)
}
impl Index {
    fn mark_directory(&mut self, path: PathBuf) {
        // Bound independent recovery metadata even if an entire drive is offline.
        if self.unavailable_dirs.len() < 1024 && path.as_os_str().len() <= 1024 {
            self.unavailable_dirs.insert(path);
        } else {
            self.capped = true;
        }
    }
    pub fn scan(root: &Path) -> io::Result<Self> {
        Self::bounded(root, MAX_ENTRIES, MAX_STORAGE, MAX_DEPTH)
    }
    fn bounded(root: &Path, max: usize, bytes: usize, depth: usize) -> io::Result<Self> {
        Self::walk(root, max, bytes, depth, |_| true)
    }
    pub fn scan_while(root: &Path, keep: impl FnMut(usize) -> bool) -> io::Result<Self> {
        Self::scan_limited(root, MAX_ENTRIES, keep)
    }
    pub fn scan_limited(
        root: &Path,
        limit: usize,
        keep: impl FnMut(usize) -> bool,
    ) -> io::Result<Self> {
        Self::walk(root, limit.min(MAX_ENTRIES), MAX_STORAGE, MAX_DEPTH, keep)
    }
    fn walk(
        root: &Path,
        max: usize,
        bytes: usize,
        depth: usize,
        mut keep: impl FnMut(usize) -> bool,
    ) -> io::Result<Self> {
        Self::walk_filtered(root, max, bytes, depth, &mut keep, |_| true)
    }
    #[cfg(windows)]
    fn has_path(&self, path: &Path) -> bool {
        let Some(raw) = path.file_name() else {
            return false;
        };
        let name = fold(&display_name(raw));
        self.entries
            .binary_search_by(|e| e.name.cmp(&name).then_with(|| e.path.as_path().cmp(path)))
            .is_ok()
    }
    fn walk_filtered(
        root: &Path,
        max: usize,
        bytes: usize,
        depth: usize,
        mut keep: impl FnMut(usize) -> bool,
        mut allow: impl FnMut(&Path) -> bool,
    ) -> io::Result<Self> {
        let root = folder(root)?;
        if root.ancestors().any(|p| {
            p.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("AtlasAlpha-v1"))
        }) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut idx = Self {
            root: root.clone(),
            #[cfg(windows)]
            identity: windows::identity(&root)?,
            entries: Vec::new(),
            used_bytes: 0,
            skipped: 0,
            restricted: 0,
            unavailable: 0,
            unavailable_dirs: Default::default(),
            capped: false,
        };
        let mut stack = vec![fs::read_dir(root)?];
        let mut used = 0;
        while let Some(iter) = stack.last_mut() {
            if !keep(idx.count()) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let entry = match iter.next() {
                None => {
                    stack.pop();
                    continue;
                }
                Some(Err(_)) => {
                    idx.skipped += 1;
                    continue;
                }
                Some(Ok(e)) => e,
            };
            let path = entry.path();
            if !allow(&path) {
                idx.skipped += 1;
                idx.restricted += 1;
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                idx.skipped += 1;
                continue;
            };
            if skip(&meta) {
                idx.skipped += 1;
                idx.unavailable += 1;
                if meta.is_dir() {
                    idx.mark_directory(path);
                }
                continue;
            }
            let Some(raw) = path.file_name().map(display_name) else {
                idx.skipped += 1;
                continue;
            };
            if meta.is_dir() {
                if raw.eq_ignore_ascii_case("AtlasAlpha-v1") {
                    continue;
                }
                if stack.len() >= depth {
                    idx.skipped += 1;
                    continue;
                }
                match fs::read_dir(&path) {
                    Ok(sub) => stack.push(sub),
                    Err(_) => idx.skipped += 1,
                }
            } else if meta.is_file() {
                let name = fold(&raw);
                used += path.as_os_str().len() + name.capacity() + size_of::<Entry>();
                if idx.entries.len() == max || used > bytes {
                    idx.capped = true;
                    break;
                }
                idx.used_bytes = used;
                idx.entries.push(Entry::new(path, name, &meta));
            } else {
                idx.skipped += 1;
            }
        }
        idx.entries
            .sort_unstable_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));
        if idx.offline() {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(idx)
    }
    /// Counts are skipped entries (one per pruned tree), never guessed file counts.
    pub fn coverage_status(&self, periodic: bool) -> String {
        let mut parts = vec![
            if self.capped {
                "Limited"
            } else if self.skipped > 0 {
                "Partial"
            } else {
                "Ready"
            }
            .to_owned(),
        ];
        for (count, reason) in [
            (self.restricted, "protected or excluded"),
            (self.unavailable, "offline or linked"),
            (
                self.skipped
                    .saturating_sub(self.restricted + self.unavailable),
                "unreadable or depth limit",
            ),
        ] {
            if count != 0 {
                parts.push(format!("{count} {reason}"));
            }
        }
        if periodic {
            parts.push("periodic".into());
        }
        parts.join(" · ")
    }
    pub fn offline(&self) -> bool {
        if folder(&self.root).is_err() {
            return true;
        }
        #[cfg(windows)]
        {
            !windows::identity(&self.root).is_ok_and(|id| id == self.identity)
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
    /// Compare exactly the fields written to the disposable sidecar.
    /// Coverage and eligibility are always recomputed.
    pub fn same_snapshot(&self, other: &Self) -> bool {
        self.root == other.root && self.entries == other.entries
    }
    pub fn storage_bytes(&self) -> usize {
        self.used_bytes
    }
    pub fn count(&self) -> usize {
        self.entries.len()
    }
    pub fn search(&self, q: &Query, limit: usize) -> Results<'_> {
        self.search_until(q, limit, || false).unwrap_or_default()
    }
    pub fn search_until(
        &self,
        q: &Query,
        limit: usize,
        cancelled: impl Fn() -> bool,
    ) -> Option<Results<'_>> {
        if cancelled() {
            return None;
        }
        let mut result = Results::default();
        if self.offline() {
            return Some(result);
        }
        // Reserve the header, brackets and control characters. Limit even a
        // page of very long Windows paths to one 4 MiB response.
        let mut remaining = 4_194_304usize - 1024;
        'groups: for &group in q.groups() {
            for e in &self.entries {
                if cancelled() {
                    return None;
                }
                if !q.in_group(group, &e.name, &e.path, &self.root) {
                    continue;
                }
                if !accessible(&e.path) {
                    result.unavailable += 1;
                    continue;
                }
                if !q.filters.is_empty() {
                    let mut metadata = None;
                    let include = q.filters.iter().try_fold(true, |ok, p| {
                        if ok {
                            p.matches(&e.path, &self.root, &mut metadata)
                        } else {
                            Some(false)
                        }
                    });
                    if include != Some(true) {
                        if include.is_none() {
                            result.unavailable += 1;
                        }
                        continue;
                    }
                }
                result.total += 1;
                if result.paths.len() < limit.min(MAX_RESULTS) && !result.message_limit {
                    let spans = e
                        .path
                        .file_name()
                        .map(display_name)
                        .map(|n| q.spans(&n))
                        .unwrap_or_default();
                    // Two decimal offsets up to 20 digits, brackets and commas.
                    let size = encoded_size(&e.path) + 3 + 44 * spans.len();
                    if size > remaining {
                        result.message_limit = true;
                        continue;
                    }
                    remaining -= size;
                    result.name_ranges.push(spans);
                    result.paths.push(&e.path);
                }
                if result.total > MAX_RESULTS {
                    result.lower_bound = true;
                    break 'groups;
                }
            }
        }
        Some(result)
    }
}

fn encoded_size(path: &Path) -> usize {
    3 + display_name(path.as_os_str())
        .bytes()
        .map(|b| match b {
            0..=31 => 6,
            b'\\' | b'"' => 2,
            _ => 1,
        })
        .sum::<usize>()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srch_5_cancels_even_without_matches() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("atlas-cancel-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::write(root.join("x"), b"")?;
        let idx = Index::scan(&root)?;
        fs::remove_dir_all(root)?;
        let q = Query::parse("abc").map_err(|_| io::Error::other("query"))?;
        assert!(idx.search_until(&q, 1, || true).is_none());
        assert_eq!(encoded_size(Path::new("a\\b\t")), 13);
        Ok(())
    }
    #[test]
    fn loc_6_overlap_width_and_spaces() -> io::Result<()> {
        for (query, original, want) in [
            ("ana", "banana", [1, 6]),
            ("\"a b\"", "a \t b", [0, 5]),
            ("fi", "ＦI", [0, 4]),
            ("ext:txt", "Budget.txt", [7, 10]),
        ] {
            let q = Query::parse(query).map_err(|_| io::Error::other("parse"))?;
            assert_eq!(q.spans(original), [want]);
        }
        Ok(())
    }
    #[test]
    fn srch_4_loc_6_seeded_query_smoke() {
        let mut seed = 42u32;
        let alphabet: Vec<char> = " \t辨预ก้ำ京😀\"-.e:x,tＦü".chars().collect();
        for i in 0..4096 {
            let mut s = String::new();
            for _ in 0..(i % 128) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if let Some(c) = alphabet.get((seed as usize) % alphabet.len()) {
                    s.push(*c);
                }
            }
            if let Ok(q) = Query::parse(&s) {
                let mut pos = 0;
                for [start, end] in q.spans(&s) {
                    assert!(pos <= start && start < end && s.get(start..end).is_some());
                    pos = end;
                }
            }
        }
    }
    #[test]
    fn srch_4_limits_and_literals() {
        assert!(Query::parse(&"a".repeat(MAX_CHARS)).is_ok());
        assert!(Query::parse(&"a ".repeat(MAX_TERMS)).is_ok());
        assert!(Query::parse("other:x").is_ok_and(|q| q.unknown_filter));
        assert!(Query::parse("\"-draft\"").is_ok_and(|q| q.matches("-draft")));
        assert!(Query::parse("rep -ext:pdf").is_ok_and(|q| !q.matches("report.pdf")));
        assert!(Query::parse("ext:").is_err());
    }
    #[test]
    fn idx_2_srch_7_limits_and_stale_files() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("atlas-alpha-limits-{}", std::process::id()));
        fs::create_dir(&root)?;
        fs::create_dir(root.join("nested"))?;
        for n in 0..=MAX_RESULTS {
            fs::write(root.join(format!("f{n:04}")), b"")?;
        }
        assert!(Index::bounded(&root, 1, MAX_STORAGE, MAX_DEPTH)?.capped);
        assert!(Index::bounded(&root, MAX_ENTRIES, 1, MAX_DEPTH)?.capped);
        assert_eq!(
            Index::bounded(&root, MAX_ENTRIES, MAX_STORAGE, 1)?.skipped,
            1
        );
        let idx = Index::scan(&root)?;
        let all = Query::parse("").map_err(|_| io::Error::other("query"))?;
        assert_eq!(idx.search(&all, MAX_RESULTS + 1).paths.len(), MAX_RESULTS);
        assert!(idx.search(&all, 1).lower_bound);
        fs::remove_file(root.join("f0000"))?;
        assert_eq!(idx.search(&all, 1).unavailable, 1);
        fs::remove_dir_all(root)
    }
}

#[test]
fn srch_3_chosen_folder_metadata_filters() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("atlas-srch3-{}", std::process::id()));
    let folder = dir.join("North ไทย 文件");
    fs::create_dir(&dir)?;
    fs::create_dir(&folder)?;
    fs::write(folder.join("Invoice.txt"), b"12345")?;
    fs::write(dir.join("Invoice.txt"), b"x")?;
    let idx = Index::scan(&dir)?;
    for (text, n) in [
        (
            r#"folder:"north ไทย" type:txt size:>=5 modified:>2000-02-29"#,
            1,
        ),
        ("folder:文件 size:<1kb", 1),
        ("-folder:文件", 1),
        ("size:5", 1),
        ("-size:>=2", 1),
        ("modified:<2000-01-01", 0),
        ("type:pdf", 0),
    ] {
        let q = Query::parse(text).map_err(|_| io::ErrorKind::InvalidInput)?;
        assert!(!q.unknown_filter);
        assert_eq!(idx.search(&q, 10).total, n, "{text}");
    }
    for invalid in [
        "folder:",
        "size:bad",
        "modified:2025-02-29",
        "modified:2-雪",
        "size:999999999999999999999tb",
        "type:",
    ] {
        assert!(Query::parse(invalid).is_err(), "{invalid}");
    }
    fs::remove_dir_all(dir)
}

#[cfg(windows)]
#[test]
fn idx_8_unpaired_utf16_filename() -> std::io::Result<()> {
    use std::os::windows::ffi::OsStringExt;
    let dir = std::env::temp_dir().join(format!("atlas-idx8-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join(std::ffi::OsString::from_wide(&[97, 0xd800, 98]));
    fs::File::create_new(&path)?;
    let idx = Index::scan(&dir)?;
    let q = Query::parse("a").map_err(|_| io::ErrorKind::InvalidInput)?;
    assert_eq!(idx.search(&q, 1).paths, [path.as_path()]);
    fs::remove_dir_all(dir)
}

#[cfg(all(windows, test))]
mod hybrid_tests;
