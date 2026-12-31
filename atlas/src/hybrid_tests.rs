use super::*;
use std::error::Error as TestError;
type Outcome = Result<(), Box<dyn TestError>>;
fn fixture(name: &str) -> io::Result<PathBuf> {
    let root = std::env::temp_dir().join(format!("atlas-{name}-{}", std::process::id()));
    fs::create_dir(&root)?;
    Ok(root)
}
fn collect(
    roots: &[PathBuf],
    excluded: &[PathBuf],
    text: &str,
) -> Result<Vec<PathBuf>, Box<dyn TestError>> {
    use locations::*;
    let users = roots
        .first()
        .and_then(|r| r.parent())
        .ok_or("missing")?
        .join("Users");
    let me = users.join("Tester");
    let policy = Policy::new(me.join("AtlasAlpha-v1"), users, me, vec![])?;
    let mut profile = Profile::default();
    for r in roots {
        profile.add(policy.grant(r, "Folder")?)?;
    }
    for x in excluded {
        profile.exclude(x)?;
    }
    let plan = policy.plan(&profile, &Catalog::default());
    let indexes = (0..plan.roots.len())
        .map(|n| plan.scan(n, usize::MAX, |_| true))
        .collect::<io::Result<Vec<_>>>()?;
    let q = Query::parse(text).map_err(|_| "query")?;
    Ok(
        search(&indexes.iter().collect::<Vec<_>>(), &q, 200, || false)
            .ok_or("cancelled")?
            .paths
            .into_iter()
            .map(Path::to_owned)
            .collect(),
    )
}
#[test]
fn folder_words_follow_the_planned_scope_once() -> Outcome {
    let root = fixture("ungranted")?;
    let parent = root.join("Library");
    let child = parent.join("Acme");
    let blocked = child.join("Internal");
    fs::create_dir_all(&blocked)?;
    let file = child.join("contract.docx");
    fs::write(&file, [])?;
    fs::write(blocked.join("contract.txt"), [])?;
    // collect builds the synthetic Users directory beside the first root.
    let roots = [parent, child];
    assert_eq!(
        collect(&roots, &[blocked], "library contract acme")?,
        [file]
    );
    assert!(collect(&roots, &[], "ungranted contract")?.is_empty());
    fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn srch_6_global_before_truncation() -> Outcome {
    let root = fixture("rank")?;
    let a = root.join("First");
    let b = root.join("Last");
    fs::create_dir(&a)?;
    fs::create_dir(&b)?;
    for n in 0..550 {
        fs::File::create_new(a.join(format!("a{n}-report.txt")))?;
    }
    let best = b.join("report.txt");
    fs::File::create_new(&best)?;
    let hits = collect(&[a, b], &[], "report")?;
    fs::remove_dir_all(&root)?;
    assert_eq!(hits.len(), 200);
    assert_eq!(hits.first(), Some(&best));
    Ok(())
}

#[test]
fn scope_guard_exclusion_follows_identity_and_protects_original() -> Outcome {
    use locations::*;
    let top = fixture("exclude-identity")?;
    let users = top.join("Users");
    let me = users.join("Tester");
    let dir = me.join("AtlasAlpha-v1");
    let root = me.join("Projects");
    let second = me.join("Work");
    let private = root.join("Private");
    let moved = second.join("Renamed");
    fs::create_dir_all(&private)?;
    fs::create_dir_all(&second)?;
    fs::create_dir_all(&dir)?;
    fs::write(private.join("hidden.txt"), [])?;
    fs::write(second.join("allowed.txt"), [])?;
    let policy = Policy::new(dir.clone(), users, me, vec![])?;
    let mut p = Profile::default();
    for r in [&root, &second, &private] {
        p.add(policy.grant(r, "Folder")?)?;
    }
    p.exclude(&private)?;
    session::save_locations(&dir, &p)?;
    let before = policy.plan(&p, &Catalog::default());
    fs::rename(&private, &moved)?;
    fs::create_dir(&private)?;
    fs::write(private.join("replacement.txt"), [])?;
    let saved = session::load_locations(&dir)?.ok_or("missing")?;
    let plan = policy.plan(&saved, &Catalog::default());
    assert_eq!(plan.roots.len(), 2);
    let indexes = (0..2)
        .map(|i| plan.scan(i, usize::MAX, |_| true))
        .collect::<io::Result<Vec<_>>>()?;
    assert_eq!(indexes.iter().map(Index::count).sum::<usize>(), 1);
    assert!(
        indexes
            .iter()
            .any(|idx| idx.has_path(&second.join("allowed.txt")))
    );
    assert!(!before.valid(0));
    fs::remove_dir_all(&moved)?;
    assert!(!plan.valid(1));
    let lost = policy.plan(&saved, &Catalog::default());
    assert!(lost.roots.is_empty() && !lost.blocked.is_empty());
    fs::remove_dir_all(top)?;
    Ok(())
}
#[test]
fn idx_7_srch_8_overlaps_excluded_hard_link() -> Outcome {
    let root = fixture("dedup")?;
    let child = root.join("เอกสาร");
    let excluded = root.join("私有");
    fs::create_dir(&child)?;
    fs::create_dir(&excluded)?;
    let one = child.join("合同.txt");
    let two = root.join("合同.txt");
    fs::File::create_new(&one)?;
    fs::hard_link(&one, &two)?;
    fs::hard_link(&one, excluded.join("合同.txt"))?;
    let hits = collect(
        &[root.clone(), child, excluded.clone()],
        &[excluded],
        "合同",
    )?;
    fs::remove_dir_all(root)?;
    assert_eq!(hits.len(), 2);
    assert!(hits.contains(&one) && hits.contains(&two));
    Ok(())
}

#[test]
fn idx_2_7_9_10_srch_8_synthetic_drive_policy_and_limits() -> Outcome {
    use locations::*;
    let root = fixture("drive")?;
    let users = root.join("Users");
    let me = users.join("Tester");
    let docs = me.join("Documents");
    let cache = me.join("AppData").join("Local").join("AtlasAlpha-v1");
    let system = root.join("Windows");
    let denied = root.join("Do not enter");
    for d in [
        &cache,
        &system,
        &docs,
        &users.join("Other"),
        &root.join("ProgramData"),
        &root.join("Cache"),
        &denied,
    ] {
        fs::create_dir_all(d)?;
        fs::File::create_new(d.join("report.txt"))?;
    }
    let p = Policy::new(
        cache.clone(),
        users.clone(),
        me.clone(),
        vec![system.clone()],
    )?;
    assert!(
        p.grant(&me, "Folder").is_err()
            && p.grant(&cache, "Folder").is_err()
            && p.grant(&users.join("Other"), "Folder").is_err()
    );
    let catalog = p.catalog(
        [
            ("Documents", docs.clone()),
            ("Desktop", me.join("missing")),
            ("Pictures", docs.clone()),
            ("Downloads", users.join("Other")),
        ],
        [root.clone()],
    );
    assert_eq!(catalog.common.len(), 1);
    let mut state = Profile::default();
    assert!(p.plan(&state, &catalog).roots.is_empty());
    let mut disk = catalog.drives.first().ok_or("drive")?.clone();
    state.add(disk.clone())?;
    state.mode = Mode::Pc;
    assert!(p.plan(&state, &catalog).roots.is_empty());
    disk.enabled = true;
    state.add(disk.clone())?;
    state.exclude(&denied)?;
    let plan = p.plan(&state, &catalog);
    let snapshot = plan.scan(0, 100, |_| true)?;
    assert_eq!(snapshot.count(), 1);
    assert!(plan.contains(0, &snapshot, &docs.join("report.txt")));
    assert!(!plan.contains(0, &snapshot, &denied.join("report.txt")));
    assert!(plan.scan(0, 0, |_| true)?.capped);
    assert!(plan.scan(0, 100, |_| false).is_err());
    disk.id.push('0');
    state.locations = vec![disk];
    assert!(p.plan(&state, &catalog).roots.is_empty());
    state.mode = Mode::Everywhere;
    state.add(catalog.common.first().ok_or("no common")?.clone())?;
    assert!(p.plan(&state, &Catalog::default()).roots.is_empty());
    let authorized = p.plan(&state, &catalog);
    let idx = authorized.scan(0, 100, |_| true)?;
    fs::rename(&docs, me.join("old"))?;
    fs::create_dir(&docs)?;
    assert!(!authorized.valid(0));
    assert!(!authorized.contains(0, &idx, &docs.join("report.txt")));
    fs::remove_dir_all(root)?;
    Ok(())
}
#[test]
fn idx_2_bg_2_mode_coverage_and_aggregate_budget() -> Outcome {
    use locations::*;
    let root = fixture("bounds")?;
    let users = root.join("Users");
    let me = users.join("me");
    let p = Policy::new(me.join("AtlasAlpha-v1"), users, me.clone(), vec![])?;
    let mut state = Profile::default();
    for i in 0..MAX_LOCATIONS {
        let d = me.join(format!("Folder{i}"));
        fs::create_dir_all(&d)?;
        fs::File::create_new(d.join("source"))?;
        state.add(p.grant(&d, "Folder")?)?;
    }
    assert!(
        state
            .add(Grant {
                path: root.clone(),
                origin: "Folder".into(),
                id: "new".into(),
                enabled: true
            })
            .is_err()
    );
    let plan = p.plan(&state, &Catalog::default());
    let mut count = 0;
    for i in 0..plan.roots.len() {
        count += plan.scan(i, 7, |_| true)?.count();
    }
    assert_eq!(count, 7);
    state.mode = Mode::Specific;
    assert_eq!(state.selected().count(), 0);
    state.mode = Mode::Custom;
    assert_eq!(state.selected().count(), MAX_LOCATIONS);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn idx_10_this_pc_project_names_and_partial_coverage() -> Outcome {
    use locations::*;
    let root = fixture("drive-context")?;
    let users = root.join("Users");
    let me = users.join("Tester");
    let projects = root.join("Projects");
    let mut expected = Vec::new();
    for folder in [
        "Boot",
        "Cache",
        "Caches",
        "Recovery",
        "Windows",
        "AppData",
        "ProgramData",
        "PerfLogs",
        "Work",
    ] {
        let dir = projects.join(folder);
        fs::create_dir_all(&dir)?;
        let file = dir.join("invoice.txt");
        fs::File::create_new(&file)?;
        expected.push(file);
    }
    let relocated = projects.join("Managed");
    let cache = me.join("AppData/Local/AtlasAlpha-v1");
    let blocked = [
        root.join("Windows"),
        root.join("BOOT"),
        root.join("Recovery"),
        me.join("AppData"),
        users.join("Other"),
        relocated.clone(),
        projects.join("Work/AtlasAlpha-v1"),
    ];
    for dir in &blocked {
        fs::create_dir_all(dir)?;
        fs::File::create_new(dir.join("invoice.txt"))?;
    }
    let policy = Policy::new(cache, users, me, vec![relocated])?;
    let catalog = policy.catalog([], [root.clone()]);
    let mut drive = catalog.drives.first().ok_or("drive")?.clone();
    drive.enabled = true;
    let mut state = Profile {
        mode: Mode::Pc,
        ..Profile::default()
    };
    state.add(drive)?;
    let plan = policy.plan(&state, &catalog);
    let index = plan.scan(0, 100, |_| true)?;
    let query = Query::parse("invoice").map_err(|_| "query")?;
    let mut hits = search(&[&index], &query, 100, || false)
        .ok_or("cancelled")?
        .paths;
    hits.sort();
    expected.sort();
    let allowed = hits.iter().all(|file| plan.contains(0, &index, file));
    let exact = hits == expected;
    fs::remove_dir_all(root)?;
    assert_eq!((hits.len(), index.skipped), (9, blocked.len()));
    assert!(allowed && exact);
    assert_eq!(
        index.coverage_status(true),
        "Partial · 7 protected or excluded · periodic"
    );
    Ok(())
}
