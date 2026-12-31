//! Capture on-disk state at real commit boundaries. Replay from a separate
//! synthetic directory, so restart and retention cannot affect the writer.
use super::*;
use std::cell::RefCell;
type Cut = (String, Vec<(std::ffi::OsString, Vec<u8>)>);
thread_local! {
    static CUTS: RefCell<Option<Vec<Cut>>> = const {RefCell::new(None)};
}

pub(super) fn capture(dir: &Path, name: &str, phase: &str) {
    CUTS.with_borrow_mut(|cuts| {
        if let Some(v) = cuts {
            let image = fs::read_dir(dir).and_then(|entries| {
                entries
                    .map(|e| {
                        let e = e?;
                        Ok((e.file_name(), fs::read(e.path())?))
                    })
                    .collect::<io::Result<Vec<_>>>()
            });
            if let Ok(image) = image {
                v.push((format!("{name} {phase}"), image));
            }
        }
    });
}
#[test]
fn scope_guard_folder_change_cuts() -> io::Result<()> {
    use crate::locations::Policy;
    let top = std::env::temp_dir().join(format!("atlas-cuts-{}", std::process::id()));
    let users = top.join("Users");
    let me = users.join("Tester");
    let dir = me.join("AtlasAlpha-v1");
    fs::create_dir_all(&dir)?;
    let policy = Policy::new(dir.clone(), users, me.clone(), vec![])?;
    let mut common = Profile::default();
    for name in COMMON {
        fs::create_dir(me.join(name))?;
        common.add(policy.grant(&me.join(name), name)?)?;
    }
    let path = me.join("Documents");
    let specific = Profile {
        specific: Some(policy.grant(&path, "Folder")?),
        mode: Mode::Specific,
        ..common.clone()
    };
    let idx = Index::scan(&path)?;
    set_preference(&dir, 2)?;
    save_locations(&dir, &common)?;
    CUTS.set(Some(vec![]));
    save_locations(&dir, &specific)?;
    remember_in(&path, &idx, &dir)?;
    save_locations(&dir, &common)?;
    let cuts = CUTS.take().ok_or_else(invalid)?;
    assert_eq!(cuts.len(), 18);
    let mut failures = vec![];
    for (i, (phase, image)) in cuts.iter().enumerate() {
        let restart = top.join(i.to_string()).join("AtlasAlpha-v1");
        fs::create_dir_all(&restart)?;
        for (name, bytes) in image {
            fs::write(restart.join(name), bytes)?;
        }
        let expected = if (2..17).contains(&i) {
            &specific
        } else {
            &common
        };
        for _ in 0..2 {
            if !Records::inspect(&restart)?
                .resume(&restart)
                .is_ok_and(|p| p.as_ref() == Some(expected))
                || preference(&restart)? != 2
            {
                failures.push(phase.clone());
                break;
            }
        }
    }
    fs::remove_dir_all(top)?;
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}

#[test]
fn scope_guard_torn_location_drafts() -> io::Result<()> {
    let top = std::env::temp_dir().join(format!("atlas-drafts-{}", std::process::id()));
    let dir = top.join("AtlasAlpha-v1");
    fs::create_dir_all(&dir)?;
    let saved = Profile::default();
    let next = Profile {
        mode: Mode::Custom,
        ..Profile::default()
    };
    let bytes = encode_locations(&next)?;
    let draft = dir.join("locations.v1.999.pending");
    fs::write(&draft, [])?;
    assert!(load_locations(&dir).is_err());
    save_locations(&dir, &saved)?;
    for end in 0..=bytes.len() {
        fs::write(&draft, &bytes.as_bytes()[..end])?;
        assert_eq!(Records::inspect(&dir)?.resume(&dir)?, Some(saved.clone()));
        assert!(!draft.exists());
        assert_eq!(load_locations(&dir)?, Some(saved.clone()));
    }
    fs::write(&draft, "unknown")?;
    assert!(Records::inspect(&dir)?.resume(&dir).is_err());
    assert_eq!(fs::read(draft)?, b"unknown");
    fs::remove_dir_all(top)
}

#[test]
fn scope_guard_upgrade_requires_explicit_binding() -> io::Result<()> {
    use crate::locations::{Catalog, Policy};
    let top = std::env::temp_dir().join(format!("atlas-upgrade-{}", std::process::id()));
    let users = top.join("Users");
    let me = users.join("Tester");
    let root = me.join("Work");
    let old = root.join("Original");
    let cache = me.join("AtlasAlpha-v1");
    fs::create_dir_all(&cache)?;
    fs::create_dir_all(&old)?;
    let policy = Policy::new(cache.clone(), users, me, vec![])?;
    let mut profile = Profile::default();
    profile.add(policy.grant(&root, "Folder")?)?;
    let settings = encode_locations(&profile)?;
    let (base, _) = settings.rsplit_once('\n').ok_or_else(invalid)?;
    let body = format!("{base}\nX\t{}", old.display());
    let legacy = format!("{body}\n{:016x}", checksum(INITIAL, body.as_bytes()));
    let path = cache.join(LOCATIONS);
    fs::write(&path, &legacy)?;
    let mut loaded = Records::inspect(&cache)?
        .resume(&cache)?
        .ok_or_else(invalid)?;
    assert_eq!(loaded.excluded, std::slice::from_ref(&old));
    assert!(loaded.exclusion_ids.is_empty());
    assert!(policy.plan(&loaded, &Catalog::default()).roots.is_empty());
    assert_eq!(fs::read_to_string(&path)?, legacy);
    let grant = policy.grant(&old, "Folder")?;
    loaded.exclusion_ids.insert(grant.path, grant.id);
    save_locations(&cache, &loaded)?;
    assert!(recall_in(&cache).is_err());
    assert!(
        fs::read_to_string(&path)?
            .lines()
            .any(|line| line.starts_with("X\t") && line.split('\t').count() == 3)
    );
    let confirmed = load_locations(&cache)?.ok_or_else(invalid)?;
    assert_eq!(confirmed, loaded);
    assert_eq!(policy.plan(&confirmed, &Catalog::default()).roots.len(), 1);
    fs::remove_dir_all(top)
}

#[test]
fn sidecar_cuts_keep_v1_readable_and_never_restore_permissions() -> io::Result<()> {
    use crate::locations::Policy;
    let top = std::env::temp_dir().join(format!("atlas-v2-cuts-{}", std::process::id()));
    fs::create_dir(&top)?;
    let users = top.join("Users");
    let me = users.join("Tester");
    let dir = me.join("AtlasAlpha-v1");
    let docs = me.join("Documents");
    fs::create_dir_all(&dir)?;
    fs::create_dir_all(&docs)?;
    fs::write(docs.join("item.txt"), [])?;
    let policy = Policy::new(dir.clone(), users, me, vec![])?;
    let mut saved = Profile {
        mode: Mode::Everywhere,
        ..Profile::default()
    };
    saved.add(policy.grant(&docs, "Folder")?)?;
    let bytes = encode_locations(&saved)?;
    fs::write(dir.join(LOCATIONS), &bytes)?;
    let plan = policy.plan(&saved, &Default::default());
    let idx = plan.scan(0, 50, |_| true)?;
    CUTS.set(Some(Vec::new()));
    let h = Hints::bind(&dir, &saved)?;
    h.store(&plan, 0, &idx)?;
    let stages = CUTS.take().ok_or_else(invalid)?;
    assert_eq!(stages.len(), 6);
    for (i, (_, files)) in stages.into_iter().enumerate() {
        let replay = top.join(i.to_string()).join("AtlasAlpha-v1");
        fs::create_dir_all(&replay)?;
        for (name, data) in files {
            fs::write(replay.join(name), data)?
        }
        assert_eq!(
            Records::inspect(&replay)?.resume(&replay)?,
            Some(saved.clone())
        );
        // Replaying a copy also changes the location record's generation.
        let read = Hints::bind(&replay, &saved);
        // A draft created by the same PID must never be clobbered. Simulate
        // a restart under a different PID by retaining its old draft name.
        if read.is_err()
            || replay
                .join(format!("index-00.v2.{}.pending", std::process::id()))
                .exists()
        {
            for e in fs::read_dir(&replay)? {
                let e = e?;
                let name = e.file_name();
                if let Some(base) = name
                    .to_str()
                    .and_then(|v| v.strip_suffix(&format!(".{}.pending", std::process::id())))
                {
                    fs::rename(e.path(), replay.join(format!("{base}.0.pending")))?;
                }
            }
        }
        let new = Hints::bind(&replay, &saved)?;
        assert!(new.load(&plan, 0, 50, 10000).is_err());
        new.store(&plan, 0, &idx)?;
        assert_eq!(new.load(&plan, 0, 50, 10000)?.count(), 1);
        // The previous build still sees precisely the original settings.
        assert_eq!(read_locations(&replay.join(LOCATIONS))?, saved);
        assert_eq!(
            fs::read_to_string(replay.join("previous-settings.v1"))?,
            bytes
        );
        save_locations(&replay, &Profile::default())?;
        assert!(new.load(&plan, 0, 50, 10000).is_err());
        assert_eq!(load_locations(&replay)?, Some(Profile::default()));
        assert!(!replay.join("index-00.v2").exists());
        purge(&replay)?;
        assert!(!replay.join("previous-settings.v1").exists());
        assert!(load_locations(&replay)?.is_none());
    }
    fs::remove_dir_all(top)
}
