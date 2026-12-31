//! Confirmed recovery is separate from removal. Retain even recognizable
//! fragments. Never take a path from a damaged setting or follow a link.
use super::*;
use std::collections::BTreeMap;
const BASES: [&str; 4] = ["scope.v1", "scope.backup.v1", "names.v1", LOCATIONS];
fn base(name: &str) -> Option<&'static str> {
    BASES.into_iter().find(|b| {
        name == *b
            || name
                .strip_prefix(b)
                .and_then(|s| s.strip_prefix('.'))
                .and_then(|s| s.strip_suffix(".pending"))
                .is_some_and(|pid| pid.parse::<u32>().is_ok_and(|n| n.to_string() == pid))
    })
}

/// Only an empty private directory qualifies at discovery. Before the
/// first edit, users may already have set their theme or hotkey. Recheck
/// those preferences and deny any unrecognized, retained or pending data.
pub fn pristine(dir: &Path, recheck: bool) -> bool {
    folder(dir).and_then(fs::read_dir).is_ok_and(|mut entries| {
        entries.all(|e| {
            recheck
                && e.is_ok_and(|entry| match entry.file_name().to_str() {
                    Some("appearance.v1") => preference(dir).is_ok(),
                    Some("shortcut.v1") => {
                        shortcut(dir).is_ok_and(|k| k == 0 || (k.is_ascii_uppercase() && k != b'C'))
                    }
                    _ => false,
                })
        })
    })
}

#[derive(PartialEq, Eq, Clone)]
pub struct Records {
    dir: String,
    files: BTreeMap<String, windows::Stamp>,
}
impl Records {
    pub fn inspect(dir: &Path) -> io::Result<Self> {
        Self::inspect_inner(dir, false)
    }
    /// Only names may be replaced. The initial save can add the two
    /// compatibility scopes, but cannot alter existing grants or drafts.
    pub fn after_snapshot(&self, dir: &Path) -> io::Result<Self> {
        let current = Self::inspect(dir)?;
        if self.dir != current.dir
            || self
                .files
                .iter()
                .any(|(name, s)| name != "names.v1" && current.files.get(name) != Some(s))
            || current.files.keys().any(|name| {
                !self.files.contains_key(name)
                    && !matches!(name.as_str(), "names.v1" | "scope.v1" | "scope.backup.v1")
            })
        {
            return Err(invalid());
        }
        Ok(current)
    }
    pub fn check_live(&self, dir: &Path) -> io::Result<()> {
        if *self != Self::inspect_inner(dir, true)? {
            return Err(invalid());
        }
        Ok(())
    }
    fn inspect_inner(dir: &Path, live: bool) -> io::Result<Self> {
        folder(dir)?;
        let mut files = BTreeMap::new();
        for e in fs::read_dir(dir)? {
            let e = e?;
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if base(&lower).is_none() {
                if BASES
                    .iter()
                    .any(|b| lower.starts_with(b) && lower.ends_with(".pending"))
                {
                    return Err(invalid());
                }
                continue;
            }
            if lower != name || files.len() >= 1024 {
                return Err(invalid());
            }
            let stamp = match windows::open(&e.path(), false) {
                Ok(f) => windows::stamp(&f)?,
                Err(e1) if live && name == "names.v1" && e1.raw_os_error() == Some(32) => {
                    windows::cache_stamp(&e.path())?
                }
                Err(e1) => return Err(e1),
            };
            files.insert(name, stamp);
        }
        Ok(Self {
            dir: windows::identity(dir)?,
            files,
        })
    }
    /// Only a validated modern profile may explain a torn preference write.
    /// Pin and retain drafts by identity so they cannot block subsequent saves
    /// (including reuse of the same process id) or be removed by name.
    pub fn resume(&mut self, dir: &Path) -> io::Result<Option<Profile>> {
        if dir.file_name().is_none_or(|s| s != "AtlasAlpha-v1") {
            return Err(invalid());
        }
        let result = load(dir)?;
        self.check(dir)?;
        let drafts: Vec<_> = self
            .files
            .keys()
            .filter(|n| n.ends_with(".pending"))
            .cloned()
            .collect();
        if drafts.is_empty() {
            return Ok(result);
        }
        let _parent = windows::pin(dir, true)?;
        for name in drafts {
            let file = windows::pin(&dir.join(&name), false)?;
            if self.files.get(&name) != Some(&windows::stamp(&file)?) {
                return Err(invalid());
            }
            self.check(dir)?;
            let tag = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| invalid())?
                .as_nanos();
            windows::retain(&file, dir, &format!("retained-{tag}-{name}"))?;
            self.files.remove(&name);
            self.check(dir)?;
        }
        Ok(result)
    }
    pub fn check(&self, dir: &Path) -> io::Result<()> {
        if self != &Self::inspect(dir)? {
            return Err(invalid());
        }
        Ok(())
    }
    /// Desktop Forget leaves a path-free opt-out before removing the last
    /// grant. A crash during cleanup cannot turn absence into permission.
    /// Never overwrite or follow an existing entry. Uninstall is unchanged.
    pub fn forget_search(&self, dir: &Path) -> io::Result<()> {
        if desktop_dir()? != dir {
            return Err(invalid());
        }
        let _pin = windows::pin(dir, true)?;
        self.check(dir)?;
        let marker = dir.join("manual-only");
        let _guard = match windows::pending(&marker) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let file = windows::pin(&marker, false)?;
                windows::stamp(&file)?;
                if file.metadata()?.len() != 0 {
                    return Err(invalid());
                }
                file
            }
            Err(e) => return Err(e),
        };
        self.check(dir)?;
        purge(dir)
    }
    pub fn recover(&self, dir: &Path) -> io::Result<()> {
        if desktop_dir()? != dir {
            return Err(invalid());
        }
        hints::retire(dir, false)?;
        self.retain(dir)
    }
    fn retain(&self, dir: &Path) -> io::Result<()> {
        if self.files.is_empty()
            || self.files.len() >= 1024
            || dir.file_name().is_none_or(|s| s != "AtlasAlpha-v1")
        {
            return Err(invalid());
        }
        let _parent = windows::pin(dir, true)?;
        self.check(dir)?;
        let mut pinned = Vec::new();
        for (name, expected) in &self.files {
            let path = dir.join(name);
            let file = windows::pin(&path, false)?;
            if windows::stamp(&file)? != *expected {
                return Err(invalid());
            }
            // Accept only empty, zero-filled or recognizable Atlas fragments.
            // Unknown nonempty data, links and oversized files block recovery.
            recognizable(&file, base(name).ok_or_else(invalid)?)?;
            pinned.push((name, file));
        }
        self.check(dir)?;
        if load_locations(dir).is_ok() {
            return Err(invalid());
        }
        // Use a reserved guard name distinct from interrupted preference
        // writes. Process IDs cannot be zero. A retry retains the old guard.
        let marker = "locations.v1.0.pending".to_string();
        let guard = if let Some(i) = pinned.iter().position(|(name, _)| **name == marker) {
            pinned.remove(i).1
        } else {
            windows::pending(&dir.join(&marker))?
        };
        let tag = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| invalid())?
            .as_nanos();
        pinned.sort_by_key(|(name, _)| match name.as_str() {
            "scope.v1" => 0,
            "scope.backup.v1" => 1,
            "locations.v1" => 3,
            _ => 2,
        });
        for (name, file) in pinned {
            if windows::identity(&folder(dir)?)? != self.dir {
                return Err(invalid());
            }
            windows::retain(&file, dir, &format!("retained-{tag}-{name}"))?;
        }
        let left = Self::inspect(dir)?;
        if left.dir != self.dir
            || left.files.len() != 1
            || left.files.get(&marker) != Some(&windows::stamp(&guard)?)
        {
            return Err(invalid());
        }
        windows::retain(&guard, dir, &format!("retained-{tag}-guard"))?;
        if !Self::inspect(dir)?.files.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }
}

fn recognizable(mut f: &File, kind: &str) -> io::Result<()> {
    let len = f.metadata()?.len();
    let max = match kind {
        LOCATIONS => MAX_PREF,
        "names.v1" => MAX_IMAGE,
        _ => MAX_SCOPE,
    };
    if len > max {
        return Err(invalid());
    }
    let magic: &[u8] = if kind == LOCATIONS {
        b"ATLAS-LOCATIONS-1\n"
    } else {
        b"ATLAS1\n"
    };
    let mut head = vec![0; magic.len().min(len as usize)];
    f.read_exact(&mut head)?;
    if magic.starts_with(&head) {
        return Ok(());
    }
    if head.iter().any(|&v| v != 0) {
        return Err(invalid());
    }
    let mut buf = [0; 8192];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        if buf.iter().take(n).any(|&v| v != 0) {
            return Err(invalid());
        }
    }
}

const MAX_IMAGE: u64 = 256 * 1024 * 1024;
fn image(path: &Path) -> io::Result<(PathBuf, String)> {
    use std::io::BufRead;
    let f = windows::open(path, false)?;
    let len = f.metadata()?.len();
    if !(17..=MAX_IMAGE).contains(&len) {
        return Err(invalid());
    }
    let mut reader = BufReader::new(f);
    let mut header = String::new();
    let mut prefix = (&mut reader).take(MAX_SCOPE + 1);
    for _ in 0..4 {
        if prefix.read_line(&mut header)? == 0 || !header.ends_with('\n') {
            return Err(invalid());
        }
    }
    let scope = parse_setting(header.strip_suffix('\n').ok_or_else(invalid)?)?;
    let mut sum = checksum(INITIAL, header.as_bytes());
    let mut remaining = len
        .checked_sub(17 + header.len() as u64)
        .ok_or_else(invalid)?;
    let mut buf = [0; 16384];
    while remaining > 0 {
        let part = buf
            .get_mut(..remaining.min(16384) as usize)
            .ok_or_else(invalid)?;
        reader.read_exact(part)?;
        sum = checksum(sum, part);
        remaining -= part.len() as u64;
    }
    let mut digest = [0; 17];
    reader.read_exact(&mut digest)?;
    if digest != format!("{sum:016x}\n").as_bytes() {
        return Err(invalid());
    }
    Ok(scope)
}

// remember_in publishes names, backup, then primary. Only the checked
// locations preference can authorize an interrupted first publication.
// A committed but inconsistent record, ambiguous combination, foreign
// draft or reset marker remains a recovery case.
fn compatible(dir: &Path, records: &Records, grant: &Grant) -> io::Result<()> {
    let has = |n: &str| records.files.contains_key(n);
    let names = has("names.v1");
    let backup = has("scope.backup.v1");
    let primary = has("scope.v1");
    if (primary && !backup) || (backup && !names) {
        return Err(invalid());
    }
    let expected = (&grant.path, &grant.id);
    for n in BASES.into_iter().filter(|n| *n != LOCATIONS && has(n)) {
        let path = dir.join(n);
        let (p, id) = if n == "names.v1" {
            image(&path)?
        } else {
            setting(&path)?
        };
        if (&p, &id) != expected {
            return Err(invalid());
        }
    }
    let mut draft = false;
    for name in records.files.keys().filter(|n| n.ends_with(".pending")) {
        let kind = base(name).ok_or_else(invalid)?;
        if kind == LOCATIONS {
            preference_draft(dir, name)?;
            continue;
        }
        if draft
            || match kind {
                "names.v1" => false,
                "scope.backup.v1" => !names || backup,
                "scope.v1" => !backup || primary,
                _ => true,
            }
        {
            return Err(invalid());
        }
        draft = true;
        let scope = scope_text(&grant.path, &grant.id)?;
        let (prefix, max) = if kind == "names.v1" {
            (format!("{scope}\n"), MAX_IMAGE)
        } else {
            let len = scope.len() as u64;
            (scope, len)
        };
        let mut file = windows::open(&dir.join(name), false)?;
        let len = file.metadata()?.len();
        if len > max {
            return Err(invalid());
        }
        let mut buf = vec![0; prefix.len().min(len as usize)];
        file.read_exact(&mut buf)?;
        if !prefix.as_bytes().starts_with(&buf) {
            return Err(invalid());
        }
    }
    Ok(())
}
fn preference_draft(dir: &Path, name: &str) -> io::Result<()> {
    if name == "locations.v1.0.pending" {
        return Err(invalid());
    }
    recognizable(&windows::open(&dir.join(name), false)?, LOCATIONS)
}
pub(super) fn load(dir: &Path) -> io::Result<Option<Profile>> {
    let records = Records::inspect(dir)?;
    let modern = records.files.contains_key(LOCATIONS);
    let saved = modern
        .then(|| read_locations(&dir.join(LOCATIONS)))
        .transpose()?;
    if let Some(p) = &saved
        && p.mode == Mode::Specific
        && p.excluded.is_empty()
        && let Some(g) = &p.specific
    {
        compatible(dir, &records, g)?;
        records.check(dir)?;
        return Ok(saved);
    }
    for name in records.files.keys().filter(|n| n.ends_with(".pending")) {
        // A draft carries no authority. Only a committed preference can
        // explain one. Preserve all recognized drafts, refuse unknown data.
        if modern && base(name) == Some(LOCATIONS) {
            preference_draft(dir, name)?;
        } else {
            return Err(invalid());
        }
    }
    let legacy = if BASES
        .iter()
        .any(|&s| s != LOCATIONS && records.files.contains_key(s))
    {
        let scope = setting(&dir.join("scope.v1"))?;
        if scope != setting(&dir.join("scope.backup.v1"))? || scope != image(&dir.join("names.v1"))?
        {
            return Err(invalid());
        }
        Some(scope)
    } else {
        None
    };
    let result = if modern {
        saved
    } else {
        legacy.map(|(path, id)| Profile {
            mode: Mode::Specific,
            specific: Some(Grant {
                path,
                id,
                origin: "Folder".into(),
                enabled: true,
            }),
            ..Profile::default()
        })
    };
    records.check(dir)?;
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sec_7_bg_3_recover_only_the_confirmed_records() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("atlas-recovery-{}", std::process::id()));
        fs::create_dir(&root)?;
        let dir = root.join("AtlasAlpha-v1");
        fs::create_dir(&dir)?;
        let doc = root.join("原本.txt");
        fs::write(&doc, "original")?;
        let record = dir.join(LOCATIONS);
        let unknown = dir.join("private.txt");
        fs::write(&unknown, "keep")?;
        set_preference(&dir, 2)?;
        set_shortcut(&dir, b'Q')?;
        fs::write(&record, [])?;
        let old = Records::inspect(&dir)?;
        fs::rename(&record, dir.join("prior"))?;
        fs::write(&record, [0; 200])?;
        assert!(old.retain(&dir).is_err());
        let alias = dir.join("names.v1");
        fs::hard_link(&doc, &alias)?;
        assert!(Records::inspect(&dir).is_err());
        fs::remove_file(&alias)?;
        fs::write(&alias, "personal")?;
        assert!(Records::inspect(&dir)?.retain(&dir).is_err());
        assert_eq!(fs::read(&record)?.len(), 200);
        fs::remove_file(&alias)?;
        for bad in [
            "locations.v1.77.pending",
            "names.v1.3.pending",
            "scope.v1",
            "scope.backup.v1",
            "names.v1",
        ] {
            fs::write(dir.join(bad), b"ATL")?;
        }
        for _ in 0..2 {
            let current = Records::inspect(&dir)?;
            assert!(load_locations(&dir).is_err());
            current.retain(&dir)?;
            assert!(load_locations(&dir)?.is_none() && recall_in(&dir).is_err());
            assert!(current.retain(&dir).is_err());
            let p = Profile::default();
            save_locations(&dir, &p)?;
            assert_eq!(load_locations(&dir)?, Some(p));
            fs::write(dir.join("locations.v1.0.pending"), [])?;
        }
        assert_eq!(fs::read(unknown)?, b"keep");
        assert_eq!(fs::read(doc)?, b"original");
        assert_eq!(preference(&dir)?, 2);
        assert_eq!(shortcut(&dir)?, b'Q');
        assert!(
            fs::read_dir(&dir)?.flatten().any(|e| e
                .file_name()
                .to_string_lossy()
                .starts_with("retained-")
                && fs::read(e.path()).is_ok_and(|b| b == [0; 200]))
        );
        fs::remove_dir_all(root)
    }
}
