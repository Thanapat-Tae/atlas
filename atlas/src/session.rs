//! Private desktop records. Disposable snapshots never confer access.
mod hints;
use super::{Index, folder, windows};
pub use hints::Hints;
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

#[cfg(test)]
mod damage {
    use super::*;
    #[test]
    fn bg_3_sec_7_torn_state_never_authorizes() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("atlas-torn-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let root = dir.join("Docs");
        fs::create_dir(&root)?;
        let cache = dir.join("AtlasAlpha-v1");
        fs::create_dir(&cache)?;
        remember_in(&root, &Index::scan(&root)?, &cache)?;
        assert!(load_locations(&cache)?.is_some());
        for name in [
            "scope.v1",
            "scope.backup.v1",
            "names.v1",
            "names.v1.22.pending",
            "locations.v1",
        ] {
            let path = cache.join(name);
            let prior = fs::read(&path).ok();
            fs::write(&path, [])?;
            assert!(load_locations(&cache).is_err(), "accepted {name}");
            if let Some(bytes) = prior {
                fs::write(path, bytes)?
            } else {
                fs::remove_file(path)?
            }
        }
        fs::remove_dir_all(dir)
    }
}
const MAX_SCOPE: u64 = 132_000;
const INITIAL: u64 = 0xcbf29ce484222325;

fn checksum(mut sum: u64, bytes: &[u8]) -> u64 {
    // FNV-1a detects torn writes. It is not an authorization mechanism.
    for b in bytes {
        sum = (sum ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    sum
}
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn directory() -> io::Result<PathBuf> {
    let dir = folder(Path::new(
        &std::env::var_os("ATLAS_STATE").ok_or_else(invalid)?,
    ))?;
    if dir.file_name().and_then(|s| s.to_str()) != Some("AtlasAlpha-v1") {
        return Err(invalid());
    }
    Ok(dir)
}
fn regular(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && !super::skip(&m) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(invalid()),
    }
}
fn setting(path: &Path) -> io::Result<(PathBuf, String)> {
    regular(path)?;
    let mut text = String::new();
    File::open(path)?
        .take(MAX_SCOPE + 1)
        .read_to_string(&mut text)?;
    parse_setting(&text)
}
fn parse_setting(text: &str) -> io::Result<(PathBuf, String)> {
    if text.len() as u64 > MAX_SCOPE {
        return Err(invalid());
    }
    let (body, digest) = text.rsplit_once('\n').ok_or_else(invalid)?;
    if format!("{:016x}", checksum(INITIAL, body.as_bytes())) != digest {
        return Err(invalid());
    }
    let (id, name) = body
        .strip_prefix("ATLAS1\n")
        .and_then(|s| s.split_once('\n'))
        .ok_or_else(invalid)?;
    let path = PathBuf::from(name);
    if !path.is_absolute() || name.contains(['\r', '\n', '"']) {
        return Err(invalid());
    }
    Ok((path, id.to_owned()))
}
pub fn recall() -> io::Result<PathBuf> {
    recall_in(&directory()?)
}
pub fn recall_in(dir: &Path) -> io::Result<PathBuf> {
    let (root, expected) =
        setting(&dir.join("scope.v1")).or_else(|_| setting(&dir.join("scope.backup.v1")))?;
    let root = folder(&root)?;
    if windows::identity(&root)? != expected {
        return Err(invalid());
    }
    Ok(root)
}
fn atomic(
    dir: &Path,
    name: &str,
    write: impl FnOnce(&mut BufWriter<File>) -> io::Result<()>,
) -> io::Result<()> {
    let target = dir.join(name);
    regular(&target)?;
    let temp = dir.join(format!("{name}.{}.pending", std::process::id()));
    let mut file = BufWriter::new(File::create_new(&temp)?);
    #[cfg(test)]
    cuts::capture(dir, name, "created");
    let result = write(&mut file)
        .and_then(|()| file.flush())
        .and_then(|()| file.get_ref().sync_all());
    drop(file);
    #[cfg(test)]
    cuts::capture(dir, name, "written");
    let result = result.and_then(|()| fs::rename(&temp, target));
    #[cfg(test)]
    cuts::capture(dir, name, "published");
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn snapshot(
    index: &Index,
    scope: &str,
    mut sink: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut digest = INITIAL;
    let header = format!("{scope}\n{}\n", index.count());
    for line in std::iter::once(header.as_bytes()).chain(
        index
            .entries
            .iter()
            .map(|e| e.path.as_os_str().as_encoded_bytes()),
    ) {
        digest = checksum(checksum(digest, line), b"\n");
        sink(line)?;
        sink(b"\n")?;
    }
    sink(format!("{digest:016x}\n").as_bytes())
}

// Compare incrementally. A corrupt length or path can never cause an allocation.
fn identical(path: &Path, index: &Index, scope: &str) -> io::Result<bool> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut buf = [0; 8192];
    snapshot(index, scope, |bytes| {
        for part in bytes.chunks(buf.len()) {
            let target = buf.get_mut(..part.len()).ok_or_else(invalid)?;
            reader.read_exact(target)?;
            if target != part {
                return Err(invalid());
            }
        }
        Ok(())
    })?;
    Ok(reader.read(&mut buf)? == 0)
}

fn scope_text(root: &Path, id: &str) -> io::Result<String> {
    let name = root.to_str().ok_or_else(invalid)?;
    if name.contains(['\r', '\n', '"']) {
        return Err(invalid());
    }
    let body = format!("ATLAS1\n{id}\n{name}");
    let scope = format!("{body}\n{:016x}", checksum(INITIAL, body.as_bytes()));
    if scope.len() as u64 > MAX_SCOPE {
        return Err(invalid());
    }
    Ok(scope)
}
pub fn remember(root: &Path, index: &Index) -> io::Result<()> {
    remember_in(root, index, &directory()?)
}
pub fn remember_in(root: &Path, index: &Index, dir: &Path) -> io::Result<()> {
    let root = folder(root)?;
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    if lower(dir).starts_with(lower(&root)) || lower(&root).starts_with(lower(dir)) {
        return Err(invalid());
    }
    let id = windows::identity(&root)?;
    if index.identity != id || index.root != root {
        return Err(invalid());
    }
    let scope = scope_text(&root, &id)?;
    let image = dir.join("names.v1");
    regular(&image)?;
    let existing = identical(&image, index, &scope).unwrap_or(false);
    if !existing {
        atomic(dir, "names.v1", |out| {
            snapshot(index, &scope, |bytes| out.write_all(bytes))
        })?;
    }
    for file in ["scope.backup.v1", "scope.v1"] {
        if !setting(&dir.join(file)).is_ok_and(|v| v.0 == root && v.1 == id) {
            atomic(dir, file, |out| out.write_all(scope.as_bytes()))?;
        }
    }
    Ok(())
}

pub fn desktop_dir() -> io::Result<PathBuf> {
    let parent = folder(Path::new(
        &std::env::var_os("LOCALAPPDATA").ok_or_else(invalid)?,
    ))?;
    let dir = parent.join("AtlasAlpha-v1");
    windows::private_dir(&dir)?;
    folder(&dir)
}
pub fn overlaps(root: &Path, dir: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(dir).starts_with(lower(root)) || lower(root).starts_with(lower(dir))
}
// A separate setting keeps old profiles and the index format unchanged.
pub fn shortcut(dir: &Path) -> io::Result<u8> {
    let path = dir.join("shortcut.v1");
    regular(&path)?;
    let mut file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        other => other?,
    };
    let mut byte = [0];
    file.read_exact(&mut byte)?;
    if file.metadata()?.len() != 1 {
        return Err(invalid());
    }
    Ok(byte[0])
}
pub fn set_shortcut(dir: &Path, key: u8) -> io::Result<()> {
    if key != 0 && (!key.is_ascii_uppercase() || key == b'C') {
        return Err(invalid());
    }
    atomic(dir, "shortcut.v1", |file| file.write_all(&[key]))
}
pub fn preference(dir: &Path) -> io::Result<u8> {
    let path = dir.join("appearance.v1");
    regular(&path)?;
    let mut bytes = [0u8; 2];
    if File::open(path)?.read(&mut bytes)? != 1 || bytes[0] > 2 {
        return Err(invalid());
    }
    Ok(bytes[0])
}
pub fn set_preference(dir: &Path, mode: u8) -> io::Result<()> {
    if mode > 2 {
        return Err(invalid());
    }
    atomic(dir, "appearance.v1", |file| file.write_all(&[mode]))
}
// No recursion and no path is obtained from a stored scope. Validate every
// candidate before removing any file. Unknown files and preferences stay.
fn owned_index(path: &Path, name: &str) -> io::Result<bool> {
    if !["scope.v1", "scope.backup.v1", "names.v1", LOCATIONS]
        .iter()
        .any(|base| {
            name == *base
                || name
                    .strip_prefix(base)
                    .and_then(|s| s.strip_prefix('.'))
                    .and_then(|s| s.strip_suffix(".pending"))
                    .is_some_and(|s| s.parse::<u32>().is_ok())
        })
    {
        return Ok(false);
    }
    regular(path)?;
    if name.starts_with(LOCATIONS) {
        // Preserve unknown files. A recognizable header also permits recovery
        // of a torn Atlas preference after explicit removal confirmation.
        let mut header = [0; 18];
        File::open(path)?.read_exact(&mut header)?;
        if &header != b"ATLAS-LOCATIONS-1\n" {
            return Err(invalid());
        }
    } else if name.starts_with("names.") {
        let mut page = BufReader::new(File::open(path)?.take(MAX_SCOPE + 1));
        let mut header = String::new();
        use std::io::BufRead;
        for _ in 0..4 {
            if page.read_line(&mut header)? == 0 || !header.ends_with('\n') {
                return Err(invalid());
            }
        }
        parse_setting(header.strip_suffix('\n').ok_or_else(invalid)?)?;
    } else {
        setting(path)?;
    }
    Ok(true)
}
fn purge(dir: &Path) -> io::Result<()> {
    hints::retire(dir, true)?;
    purge_records(dir, true)
}
fn purge_records(dir: &Path, all: bool) -> io::Result<()> {
    let dir = folder(dir)?;
    let mut approved = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let e = entry?;
        if let Some(s) = e.file_name().to_str()
            && (all || !s.starts_with(LOCATIONS))
            && owned_index(&e.path(), s)?
        {
            if approved.len() == 1024 {
                return Err(invalid());
            }
            approved.push(e.path());
        }
    }
    // Reverse the publication order. Until the new preference commits, every
    // intermediate cache must be resumable under the old Specific grant.
    approved.sort_by_key(|p| match p.file_name().and_then(|n| n.to_str()) {
        Some("scope.v1") => 0,
        Some("scope.backup.v1") => 1,
        Some("names.v1") => 2,
        Some(LOCATIONS) => 4,
        _ => 3,
    });
    for path in approved {
        folder(&dir)?;
        regular(&path)?;
        fs::remove_file(&path)?;
        #[cfg(test)]
        cuts::capture(
            &dir,
            &path.file_name().unwrap_or_default().to_string_lossy(),
            "retired",
        );
    }
    Ok(())
}
pub fn forget(dir: &Path) -> io::Result<()> {
    if desktop_dir()? != dir {
        return Err(invalid());
    }
    purge(dir)
}
#[cfg(test)]
mod removal_tests {
    use super::*;
    #[test]
    fn sec_7_removal_preflight_and_data_choices() -> io::Result<()> {
        let temp = std::env::temp_dir().join(format!("atlas-remove-{}", std::process::id()));
        fs::create_dir(&temp)?;
        let chosen = temp.join("Search");
        let data = temp.join("AtlasAlpha-v1");
        fs::create_dir(&chosen)?;
        fs::create_dir(&data)?;
        let doc = chosen.join("Keep.txt");
        fs::write(&doc, b"untouched")?;
        remember_in(&chosen, &Index::scan(&chosen)?, &data)?;
        set_preference(&data, 2)?;
        set_shortcut(&data, b'J')?;
        fs::write(data.join("private.txt"), b"unrelated")?;
        assert!(data.join("names.v1").is_file());
        let unknown = data.join("names.v1.2.pending");
        fs::write(&unknown, b"unrelated")?;
        assert!(purge(&data).is_err());
        assert!(data.join("names.v1").is_file() && unknown.is_file());
        fs::remove_file(unknown)?;
        purge(&data)?;
        assert!(data.join("private.txt").exists() && !data.join("names.v1").exists());
        assert!(!data.join("scope.v1").exists() && !data.join("scope.backup.v1").exists());
        assert_eq!(preference(&data)?, 2);
        assert_eq!(shortcut(&data)?, b'J');
        assert_eq!(fs::read(doc)?, b"untouched");
        fs::remove_dir_all(temp)
    }
}

#[cfg(test)]
mod hybrid_state {
    use super::*;
    #[test]
    fn sec_7_forget_includes_location_preferences() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("atlas-forget-grants-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let path = dir.join("locations.v1");
        let body = "ATLAS-LOCATIONS-1\n0";
        fs::write(
            &path,
            format!("{body}\n{:016x}", checksum(INITIAL, body.as_bytes())),
        )?;
        set_preference(&dir, 2)?;
        set_shortcut(&dir, b'K')?;
        purge(&dir)?;
        let kept = path.exists();
        assert_eq!(preference(&dir)?, 2);
        assert_eq!(shortcut(&dir)?, b'K');
        fs::remove_dir_all(dir)?;
        assert!(!kept);
        Ok(())
    }
}
// SEC-7 / BG-3. Separate preferences, never interpreted as an index or
// permission. A corrupt record is authoritative failure, not a first run.
use crate::locations::{COMMON, Grant, MAX_LOCATIONS, Mode, Profile};
const LOCATIONS: &str = "locations.v1";
const MAX_PREF: u64 = 1024 * 1024;
fn encode_locations(profile: &Profile) -> io::Result<String> {
    let mut body = format!("ATLAS-LOCATIONS-1\n{}", profile.mode as u8);
    for (tag, g) in profile
        .specific
        .iter()
        .map(|g| ("S", g))
        .chain(profile.locations.iter().map(|g| ("L", g)))
    {
        body.push_str(&format!(
            "\n{tag}\t{}\t{}\t{}\t{}",
            u8::from(g.enabled),
            g.origin,
            g.id,
            g.path.to_str().ok_or_else(invalid)?
        ));
    }
    for p in &profile.excluded {
        // RC7 rejects the three-field form. Keep the same atomic location
        // record so it cannot fall through to a broader legacy grant.
        let id = profile.exclusion_ids.get(p).map_or("-", String::as_str);
        body.push_str(&format!("\nX\t{id}\t{}", p.to_str().ok_or_else(invalid)?));
    }
    let text = format!("{body}\n{:016x}", checksum(INITIAL, body.as_bytes()));
    if decode_locations(&text)? != *profile {
        return Err(invalid());
    }
    Ok(text)
}
fn decode_locations(text: &str) -> io::Result<Profile> {
    if text.len() as u64 > MAX_PREF {
        return Err(invalid());
    }
    let (body, digest) = text.rsplit_once('\n').ok_or_else(invalid)?;
    if digest != format!("{:016x}", checksum(INITIAL, body.as_bytes())) {
        return Err(invalid());
    }
    let mut lines = body
        .strip_prefix("ATLAS-LOCATIONS-1\n")
        .ok_or_else(invalid)?
        .split('\n');
    let mode = match lines.next() {
        Some("0") => Mode::Everywhere,
        Some("1") => Mode::Specific,
        Some("2") => Mode::Custom,
        Some("3") => Mode::Pc,
        _ => return Err(invalid()),
    };
    let mut profile = Profile {
        mode,
        ..Profile::default()
    };
    let path = |s: &str| -> io::Result<PathBuf> {
        let p = PathBuf::from(s);
        if !p.is_absolute()
            || s.len() > 132000
            || s.contains(['\0', '\r', '\t', '"'])
            || p.components().any(|c| c == std::path::Component::ParentDir)
        {
            return Err(invalid());
        }
        Ok(p)
    };
    for line in lines {
        let fields: Vec<_> = line.split('\t').take(6).collect();
        let valid_id = |id: &str| {
            id.len() == 25
                && id.as_bytes().get(8) == Some(&b'-')
                && id.bytes().filter(u8::is_ascii_hexdigit).count() == 24
        };
        match fields.as_slice() {
            ["X", p] if profile.excluded.len() < MAX_LOCATIONS => profile.excluded.push(path(p)?),
            ["X", id, p]
                if profile.excluded.len() < MAX_LOCATIONS && (*id == "-" || valid_id(id)) =>
            {
                let p = path(p)?;
                if profile
                    .excluded
                    .iter()
                    .any(|old| crate::locations::same(old, &p))
                {
                    return Err(invalid());
                }
                if *id != "-" {
                    profile.exclusion_ids.insert(p.clone(), id.to_string());
                }
                profile.excluded.push(p);
            }
            [tag, enabled, origin, id, p]
                if matches!(*enabled, "0" | "1")
                    && (COMMON.contains(origin) || matches!(*origin, "Folder" | "Drive"))
                    && valid_id(id) =>
            {
                let g = Grant {
                    path: path(p)?,
                    id: id.to_string(),
                    origin: origin.to_string(),
                    enabled: *enabled == "1",
                };
                match *tag {
                    "S" if profile.specific.is_none() && g.custom() && g.enabled => {
                        profile.specific = Some(g)
                    }
                    "L" if profile.locations.len() < MAX_LOCATIONS
                        && !profile.locations.iter().any(|old| {
                            old.id == g.id || crate::locations::same(&old.path, &g.path)
                        }) =>
                    {
                        profile.locations.push(g)
                    }
                    _ => return Err(invalid()),
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok(profile)
}
fn read_locations(path: &Path) -> io::Result<Profile> {
    regular(path)?;
    let mut text = String::new();
    File::open(path)?
        .take(MAX_PREF + 1)
        .read_to_string(&mut text)?;
    decode_locations(&text)
}
#[cfg(test)]
mod cuts;
mod recovery;
pub use recovery::{Records, pristine};
pub fn load_locations(dir: &Path) -> io::Result<Option<Profile>> {
    recovery::load(dir)
}
pub fn save_locations(dir: &Path, profile: &Profile) -> io::Result<()> {
    folder(dir)?;
    let image = encode_locations(profile)?;
    let target = dir.join(LOCATIONS);
    if target.try_exists()? {
        read_locations(&target)?;
    }
    // Retire the superseded RC1 authorization before publishing a narrower
    // scope. RC1 can only restore a compatible, single unfiltered selection.
    let keep = profile.mode == Mode::Specific
        && profile.excluded.is_empty()
        && profile
            .specific
            .as_ref()
            .is_some_and(|g| recall_in(dir).is_ok_and(|p| p == g.path));
    if !keep {
        purge_records(dir, false)?;
    }
    hints::retire(dir, false)?;
    atomic(dir, LOCATIONS, |out| out.write_all(image.as_bytes()))
}
#[cfg(test)]
mod restore_tests {
    use super::*;
    #[test]
    fn bg_3_sec_7_legacy_rollback_interruption_and_empty_restart() -> io::Result<()> {
        let tmp = std::env::temp_dir().join(format!("atlas-state-{}", std::process::id()));
        fs::create_dir(&tmp)?;
        let dir = tmp.join("AtlasAlpha-v1");
        let source = tmp.join("เอกสาร");
        fs::create_dir(&dir)?;
        fs::create_dir(&source)?;
        fs::File::create_new(source.join("文.txt"))?;
        assert!(load_locations(&dir)?.is_none());
        remember_in(&source, &Index::scan(&source)?, &dir)?;
        let old = load_locations(&dir)?.ok_or_else(invalid)?;
        assert_eq!(old.mode, Mode::Specific);
        save_locations(&dir, &old)?;
        assert_eq!(recall_in(&dir)?, source);
        let staged = dir.join("locations.v1.517.pending");
        fs::write(&staged, encode_locations(&Profile::default())?)?;
        assert_eq!(load_locations(&dir)?, Some(old.clone()));
        let target = dir.join(LOCATIONS);
        fs::write(&target, "ATLAS-LOCATIONS-1\npartial")?;
        assert!(load_locations(&dir).is_err());
        fs::write(&target, encode_locations(&old)?)?;
        save_locations(&dir, &Profile::default())?;
        assert!(recall_in(&dir).is_err());
        assert_eq!(load_locations(&dir)?, Some(Profile::default()));
        purge(&dir)?;
        assert!(load_locations(&dir)?.is_none() && !staged.exists());
        assert!(source.join("文.txt").is_file());
        fs::remove_dir_all(tmp)
    }
    #[test]
    fn bg_3_location_records_bounded_and_malformed() {
        assert_eq!(
            encode_locations(&Profile::default()).ok().as_deref(),
            Some("ATLAS-LOCATIONS-1\n0\nb1410967f58a1609")
        );
        let mut v = Profile::default();
        for _ in 0..=MAX_LOCATIONS {
            v.excluded.push(PathBuf::from(r"C:\Synthetic"));
        }
        assert!(encode_locations(&v).is_err());
        assert!(decode_locations(&"a".repeat(MAX_PREF as usize + 1)).is_err());
        for record in [
            "9",
            "0\nL\t1\tDrive",
            "1\nX\t..",
            "0\nS\t1\tFolder\t123\tC:\\test",
            "1\nX\t\\\\server\\x\\..\\test",
        ] {
            let body = format!("ATLAS-LOCATIONS-1\n{record}");
            assert!(
                decode_locations(&format!(
                    "{body}\n{:016x}",
                    checksum(INITIAL, body.as_bytes())
                ))
                .is_err()
            );
        }
        let mut seed = 42u32;
        for n in 0..4096 {
            let mut body = String::from("ATLAS-LOCATIONS-1\n0\n");
            for _ in 0..(n % 65) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                if let Some(ch) = "01SX\tL:\rC\\\nก文".chars().nth((seed % 13) as usize) {
                    body.push(ch);
                }
            }
            let _ = decode_locations(&format!(
                "{body}\n{:016x}",
                checksum(INITIAL, body.as_bytes())
            ));
        }
    }
}
