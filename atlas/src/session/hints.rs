//! Disposable, non-authoritative snapshots. A hit still goes through
//! checked_hit on delivery and the worker's exact grant and ID checks.
use super::*;
use crate::{
    Entry, MAX_DEPTH, MAX_ENTRIES, MAX_STORAGE, fold,
    locations::{MAX_LOCATIONS, Plan},
};
use std::io::BufRead;

const PRIOR: &str = "previous-settings.v1";
const MAX_IMAGE: usize = MAX_STORAGE;
fn slot(n: usize) -> String {
    format!("index-{n:02}.v2")
}

// A setting rewritten even with identical text gets a different file stamp.
// There is no write-back to the old preferences and no automatic rollback.
#[derive(Clone)]
pub struct Hints {
    dir: PathBuf,
    generation: windows::Stamp,
    settings: u64,
}
impl Hints {
    pub fn bind(dir: &Path, profile: &Profile) -> io::Result<Self> {
        if dir.file_name().is_none_or(|p| p != "AtlasAlpha-v1") {
            return Err(invalid());
        }
        folder(dir)?;
        let p = dir.join(LOCATIONS);
        let file = windows::open(&p, false)?;
        let generation = windows::stamp(&file)?;
        if file.metadata()?.len() > MAX_PREF || read_locations(&p)? != *profile {
            return Err(invalid());
        }
        let mut image = Vec::new();
        file.take(MAX_PREF + 1).read_to_end(&mut image)?;
        if image.len() as u64 > MAX_PREF
            || decode_locations(std::str::from_utf8(&image).map_err(|_| invalid())?)? != *profile
        {
            return Err(invalid());
        }
        let h = Self {
            dir: dir.to_owned(),
            generation,
            settings: checksum(INITIAL, &image),
        };
        h.current()?;
        let backup = dir.join(PRIOR);
        if !backup.try_exists()? {
            atomic(dir, PRIOR, |out| out.write_all(&image))?;
        }
        h.current()?;
        Ok(h)
    }
    fn current(&self) -> io::Result<()> {
        folder(&self.dir)?;
        if windows::cache_stamp(&self.dir.join(LOCATIONS))? != self.generation {
            return Err(invalid());
        }
        Ok(())
    }
    fn key(&self, plan: &Plan, n: usize) -> io::Result<String> {
        self.current()?;
        let g = plan.roots.get(n).ok_or_else(invalid)?;
        if n >= MAX_LOCATIONS || !plan.valid(n) {
            return Err(invalid());
        }
        Ok(format!(
            "Atlas2\t{:016x}\t{}\t{}\t{:016x}\n",
            self.settings,
            self.generation.key(),
            g.id,
            checksum(INITIAL, g.path.as_os_str().as_encoded_bytes())
        ))
    }
    pub fn store(&self, plan: &Plan, n: usize, idx: &Index) -> io::Result<()> {
        let key = self.key(plan, n)?;
        let g = &plan.roots[n];
        if idx.identity != g.id || idx.root != g.path || idx.count() > MAX_ENTRIES {
            return Err(invalid());
        }
        atomic(&self.dir, &slot(n), |out| {
            let mut sum = INITIAL;
            let mut left = MAX_IMAGE - 8;
            let mut feed = |bytes: &[u8]| -> io::Result<()> {
                left = left.checked_sub(bytes.len()).ok_or_else(invalid)?;
                sum = checksum(sum, bytes);
                out.write_all(bytes)
            };
            feed(key.as_bytes())?;
            feed(&(idx.count() as u32).to_le_bytes())?;
            for e in &idx.entries {
                let rel = e
                    .path
                    .strip_prefix(&g.path)
                    .ok()
                    .and_then(Path::to_str)
                    .ok_or_else(invalid)?;
                let len = u32::try_from(rel.len()).map_err(|_| invalid())?;
                feed(&len.to_le_bytes())?;
                feed(rel.as_bytes())?;
                feed(&e.size.to_le_bytes())?;
                feed(&e.written.to_le_bytes())?;
            }
            out.write_all(&sum.to_le_bytes())?;
            self.current()
        })
    }
    pub fn load(&self, plan: &Plan, n: usize, max: usize, bytes: usize) -> io::Result<Index> {
        let key = self.key(plan, n)?;
        let g = &plan.roots[n];
        let file = windows::open(&self.dir.join(slot(n)), false)?;
        let stamp = windows::stamp(&file)?;
        if file.metadata()?.len() > MAX_IMAGE as u64 {
            return Err(invalid());
        }
        let mut input = BufReader::with_capacity(65536, (&file).take(MAX_IMAGE as u64 + 1));
        let mut sum = INITIAL;
        let mut feed = |b: &mut [u8]| -> io::Result<()> {
            input.read_exact(b)?;
            sum = checksum(sum, b);
            Ok(())
        };
        let mut header = vec![0; key.len()];
        feed(&mut header)?;
        if header != key.as_bytes() {
            return Err(invalid());
        }
        let mut word = [0; 4];
        feed(&mut word)?;
        let count = u32::from_le_bytes(word) as usize;
        if count > max.min(MAX_ENTRIES) {
            return Err(invalid());
        }
        let mut idx = Index {
            root: g.path.clone(),
            identity: g.id.clone(),
            entries: Vec::new(),
            used_bytes: 0,
            skipped: 0,
            restricted: 0,
            unavailable: 0,
            unavailable_dirs: Default::default(),
            capped: false,
        };
        let mut free = bytes.min(MAX_STORAGE);
        let mut buf = Vec::new();
        let mut prefix = PathBuf::new();
        let mut plain = false;
        for _ in 0..count {
            feed(&mut word)?;
            let len = u32::from_le_bytes(word) as usize;
            if len == 0 || len > 131072 {
                return Err(invalid());
            }
            buf.resize(len, 0);
            feed(&mut buf)?;
            let rel = std::str::from_utf8(&buf).map_err(|_| invalid())?;
            // Reject dot segments, streams, absolute/device paths, aliases
            // introduced by Win32 trimming and non-canonical separators.
            if rel.contains(['/', ':', '\0'])
                || rel
                    .split('\\')
                    .any(|p| p.is_empty() || p.ends_with(['.', ' ']))
                || rel.split('\\').count() > MAX_DEPTH
            {
                return Err(invalid());
            }
            let path = g.path.join(rel);
            let parent = path.parent().ok_or_else(invalid)?;
            if parent.as_os_str() != prefix.as_os_str() {
                prefix = parent.to_owned();
                plain = plan.plain_children(g, parent);
            }
            if path
                .file_name()
                .is_none_or(|v| v.eq_ignore_ascii_case("AtlasAlpha-v1"))
                || (!plain && !plan.allows(g, &path))
            {
                return Err(invalid());
            }
            let name = fold(rel.rsplit('\\').next().ok_or_else(invalid)?);
            free = free
                .checked_sub(path.as_os_str().len() + name.capacity() + size_of::<Entry>())
                .ok_or_else(invalid)?;
            if idx
                .entries
                .last()
                .is_some_and(|p| (&p.name, &p.path) >= (&name, &path))
            {
                return Err(invalid());
            }
            let mut u = [0; 8];
            feed(&mut u)?;
            let size = u64::from_le_bytes(u);
            feed(&mut u)?;
            idx.used_bytes += path.as_os_str().len() + name.capacity() + size_of::<Entry>();
            idx.entries.push(Entry {
                path,
                name,
                size,
                written: u64::from_le_bytes(u),
            });
        }
        let mut footer = [0; 8];
        input.read_exact(&mut footer)?;
        if u64::from_le_bytes(footer) != sum
            || !input.fill_buf()?.is_empty()
            || windows::stamp(&file)? != stamp
            || self.key(plan, n)? != key
        {
            return Err(invalid());
        }
        Ok(idx)
    }
}

// Retire only reserved, single-link, ordinary cache files. A malformed
// image is disposable. Never interpret a name from its contents.
pub(super) fn retire(dir: &Path, include_backup: bool) -> io::Result<()> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let e = entry?;
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let base = name
            .strip_suffix(".pending")
            .and_then(|s| s.rsplit_once('.'))
            .filter(|(_, p)| p.parse::<u32>().is_ok_and(|v| v.to_string() == *p))
            .map_or(name.as_str(), |(n, _)| n);
        if (include_backup && base == PRIOR)
            || (base.starts_with("index-") && (0..MAX_LOCATIONS).any(|n| slot(n) == base))
        {
            if files.len() >= 1024 {
                return Err(invalid());
            }
            let path = e.path();
            files.push((windows::cache_stamp(&path)?, path));
        }
    }
    for (stamp, path) in files {
        folder(dir)?;
        if windows::cache_stamp(&path)? != stamp {
            return Err(invalid());
        }
        fs::remove_file(path)?;
    }
    Ok(())
}
