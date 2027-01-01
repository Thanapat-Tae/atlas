use super::*;
use crate::ChangeKind::*;

fn fixture(name: &str) -> io::Result<(PathBuf, Plan)> {
    let root = std::env::temp_dir().join(format!("atlas-events-{name}-{}", std::process::id()));
    fs::create_dir(&root)?;
    let users = root.with_file_name("Users");
    let me = users.join("Tester");
    let policy = Policy::new(me.join("AtlasAlpha-v1"), users, me, vec![])?;
    let mut profile = Profile::default();
    profile.add(policy.grant(&root, "Folder")?)?;
    let excluded = root.join("Excluded");
    fs::create_dir(&excluded)?;
    profile.exclude(&excluded)?;
    let plan = policy.plan(&profile, &Catalog::default());
    Ok((plan.roots[0].path.clone(), plan))
}

#[test]
fn real_notifications_rearm_and_apply_to_current_snapshot() -> io::Result<()> {
    let (root, plan) = fixture("live")?;
    let mut watcher = Watcher::start(&root)?;
    let mut idx = plan.scan(0, 100, |_| true)?;
    assert!(plan.changes(0, &mut watcher, 0)?.is_empty());
    let path = root.join("synthetic.txt");
    fs::File::create_new(&path)?;
    let batch = plan.changes(0, &mut watcher, 2500)?;
    assert!(
        batch
            .iter()
            .any(|item| item.path == path && item.kind == Add)
    );
    assert!(plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)?);
    assert!(idx.has_path(&path));
    drop(watcher);
    fs::remove_dir_all(root)
}

#[test]
fn duplicate_subtree_moves_and_case_changes_match_a_fresh_walk() -> io::Result<()> {
    let (root, plan) = fixture("moves")?;
    let old = root.join("Acme");
    let new = root.join("acme");
    fs::create_dir(&old)?;
    fs::File::create_new(old.join("contract.docx"))?;
    let mut idx = plan.scan(0, 100, |_| true)?;
    fs::rename(&old, &new)?;
    let batch = [
        Change {
            path: old,
            kind: Remove,
        },
        Change {
            path: new.clone(),
            kind: Add,
        },
        Change {
            path: new.clone(),
            kind: Add,
        },
        Change {
            path: new.join("contract.docx"),
            kind: Modify,
        },
    ];
    assert!(plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)?);
    assert_eq!(idx.count(), 1);
    assert!(idx.has_path(&new.join("contract.docx")));
    let other = root.join("Excluded").join("acme");
    fs::rename(&new, &other)?;
    let batch = [
        Change {
            path: new,
            kind: Remove,
        },
        Change {
            path: other,
            kind: Add,
        },
    ];
    assert!(plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)?);
    assert_eq!(idx.count(), 0);
    fs::remove_dir_all(root)
}

#[test]
fn one_file_modify_no_sibling_walk_and_storage_and_cancel_guards() -> io::Result<()> {
    let (root, plan) = fixture("bounded")?;
    let dir = root.join("parent");
    fs::create_dir(&dir)?;
    for i in 0..80 {
        fs::File::create_new(dir.join(format!("unchanged-{i}.txt")))?;
    }
    let file = dir.join("chosen.txt");
    fs::File::create_new(&file)?;
    let mut idx = plan.scan(0, 100, |_| true)?;
    let before = idx.storage_bytes();
    let batch = [
        Change {
            path: dir.clone(),
            kind: Modify,
        },
        Change {
            path: file.clone(),
            kind: Modify,
        },
        Change {
            path: file.clone(),
            kind: Modify,
        },
    ];
    fs::File::options().write(true).open(&file)?.set_len(2048)?;
    let mut polls = 0;
    assert!(plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || {
        polls += 1;
        polls < 10
    })?);
    assert!(polls <= 5);
    assert_eq!(idx.count(), 81);
    assert_eq!(idx.storage_bytes(), before);
    let query = crate::Query::parse("chosen size:>1kb").map_err(|_| io::Error::other("query"))?;
    assert_eq!(idx.search(&query, 10).total, 1);
    let late = dir.join("late.txt");
    fs::File::create_new(&late)?;
    let batch = [Change {
        path: late.clone(),
        kind: Add,
    }];
    assert!(plan.update(0, &mut idx, &batch, 100, before, || true)?);
    assert!(idx.capped);
    assert!(!idx.has_path(&late));
    assert_eq!(idx.storage_bytes(), before);
    assert!(
        plan.update(
            0,
            &mut idx,
            &vec![batch[0].clone(); 1025],
            100,
            MAX_STORAGE,
            || true
        )
        .is_err()
    );
    assert!(
        plan.update(
            0,
            &mut idx,
            &[Change {
                path: root.join(r"..\other"),
                kind: Add
            }],
            100,
            MAX_STORAGE,
            || true
        )
        .is_err()
    );
    let mut polls = 0;
    assert_eq!(
        plan.update(
            0,
            &mut idx,
            &[Change {
                path: dir,
                kind: Add
            }],
            100,
            MAX_STORAGE,
            || {
                polls += 1;
                polls < 12
            }
        )
        .err()
        .map(|e| e.kind()),
        Some(io::ErrorKind::Interrupted)
    );
    fs::remove_dir_all(root)
}

#[test]
fn invalid_exclusion_stops_updates_and_private_events_stay_out_of_queue() -> io::Result<()> {
    let (root, plan) = fixture("private")?;
    let mut idx = plan.scan(0, 100, |_| true)?;
    let excluded = root.join("Excluded");
    let private = root.join("AtlasAlpha-v1");
    fs::create_dir(&private)?;
    let mut watcher = Watcher::start(&root)?;
    fs::File::create_new(excluded.join("skip.txt"))?;
    fs::File::create_new(private.join("skip.txt"))?;
    let visible = root.join("visible.txt");
    fs::File::create_new(&visible)?;
    let mut seen = false;
    for _ in 0..6 {
        let batch = plan.changes(0, &mut watcher, 500)?;
        assert!(batch.iter().all(|change| change.path == visible));
        if !batch.is_empty() {
            seen = true;
            break;
        }
    }
    assert!(seen);
    let displaced = root.join("moved");
    fs::rename(&excluded, &displaced)?;
    assert!(plan.changes(0, &mut watcher, 1000).is_err());
    assert!(
        plan.update(
            0,
            &mut idx,
            &[Change {
                path: displaced,
                kind: Add
            }],
            100,
            MAX_STORAGE,
            || true
        )
        .is_err()
    );
    drop(watcher);
    fs::remove_dir_all(root)
}

#[test]
fn watch_stays_armed_across_metadata_changes_and_cross_root_moves() -> io::Result<()> {
    let (left, a) = fixture("left")?;
    let (right, b) = fixture("right")?;
    let from = left.join("from");
    let to = right.join("to");
    fs::create_dir(&from)?;
    let old_file = from.join("résumé.txt");
    fs::File::create_new(&old_file)?;
    let mut source = Watcher::start(&left)?;
    let mut dest = Watcher::start(&right)?;
    assert!(a.changes(0, &mut dest, 0).is_err());
    let mut first = a.scan(0, 100, |_| true)?;
    let mut second = b.scan(0, 100, |_| true)?;
    fs::File::options()
        .write(true)
        .open(&old_file)?
        .set_len(192)?;
    let mut batches = Vec::new();
    for _ in 0..5 {
        batches.extend(a.changes(0, &mut source, 500)?);
        if batches
            .iter()
            .any(|event| event.path == old_file && event.kind == Modify)
        {
            break;
        }
    }
    assert!(
        batches
            .iter()
            .any(|event| event.path == old_file && event.kind == Modify)
    );
    assert!(a.update(0, &mut first, &batches, 100, MAX_STORAGE, || true)?);
    fs::rename(&from, &to)?;
    for _ in 0..5 {
        let batch = a.changes(0, &mut source, 500)?;
        a.update(0, &mut first, &batch, 100, MAX_STORAGE, || true)?;
        if first.count() == 0 {
            break;
        }
    }
    for _ in 0..5 {
        let batch = b.changes(0, &mut dest, 500)?;
        b.update(0, &mut second, &batch, 100, MAX_STORAGE, || true)?;
        if second.count() == 1 {
            break;
        }
    }
    assert_eq!(first.count(), 0);
    assert_eq!(second.count(), 1);
    assert!(second.has_path(&to.join("résumé.txt")));
    drop((source, dest));
    fs::remove_dir_all(left)?;
    fs::remove_dir_all(right)
}

#[test]
fn cli_watch_ignores_write_bursts_and_reports_rename() -> io::Result<()> {
    let (root, _) = fixture("cli")?;
    let file = root.join("synthetic.txt");
    fs::File::create_new(&file)?;
    let mut watcher = Watcher::start_cli(&root)?;
    fs::File::options().write(true).open(&file)?.set_len(2048)?;
    assert!(!watcher.wait(100)?);
    fs::rename(&file, root.join("changed.txt"))?;
    assert!(watcher.wait(2500)?);
    drop(watcher);
    fs::remove_dir_all(root)
}

#[test]
fn burst_duplicates_replacements_and_aliases() -> io::Result<()> {
    let (root, plan) = fixture("burst")?;
    let mut batch = Vec::new();
    let mut idx = plan.scan(0, 100, |_| true)?;
    for n in 0..36 {
        let path = root.join(format!("item-{n}.txt"));
        fs::File::create_new(&path)?;
        for kind in [Add, Modify, Remove, Add, Modify] {
            batch.push(Change {
                path: path.clone(),
                kind,
            });
        }
    }
    assert!(plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)?);
    let snapshot = plan.scan(0, 100, |_| true)?;
    assert!(
        snapshot
            .entries
            .iter()
            .map(|e| &e.path)
            .eq(idx.entries.iter().map(|e| &e.path))
    );
    let mut removals = Vec::new();
    for entry in &snapshot.entries[..20] {
        fs::remove_file(&entry.path)?;
        removals.push(Change {
            path: entry.path.clone(),
            kind: Remove,
        });
    }
    assert!(plan.update(0, &mut idx, &removals, 100, MAX_STORAGE, || true)?);
    assert_eq!(idx.count(), 16);
    assert_eq!(
        idx.storage_bytes(),
        idx.entries.iter().map(cost).sum::<usize>()
    );
    let unsafe_path = root.join(r"EXCLUD~1\inside.txt");
    assert!(
        plan.update(
            0,
            &mut idx,
            &[Change {
                path: unsafe_path,
                kind: Add
            }],
            100,
            MAX_STORAGE,
            || true
        )
        .is_err()
    );
    fs::remove_dir_all(root)
}

#[test]
fn exhausted_budget_keeps_the_published_snapshot_intact() -> io::Result<()> {
    let (root, plan) = fixture("transaction")?;
    let file = root.join("kept.txt");
    fs::write(&file, b"x")?;
    let mut idx = plan.scan(0, 100, |_| true)?;
    let batch = [
        Change {
            path: file.clone(),
            kind: Modify,
        },
        Change {
            path: root.join("later"),
            kind: Add,
        },
    ];
    let mut steps = 0;
    let err = plan
        .update(0, &mut idx, &batch, 100, MAX_STORAGE, || {
            steps += 1;
            steps == 1
        })
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::Interrupted);
    assert!(idx.has_path(&file));
    assert_eq!(idx.count(), 1);
    fs::remove_dir_all(root)
}

#[test]
fn exact_tilde_spelling_is_required_for_live_writes() -> io::Result<()> {
    let (root, plan) = fixture("literal")?;
    let file = root.join("log~1.txt");
    fs::write(&file, b"x")?;
    let mut idx = plan.scan(0, 100, |_| true)?;
    let batch = [Change {
        path: file.clone(),
        kind: Modify,
    }];
    fs::write(&file, b"longer")?;
    assert!(plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)?);
    assert!(idx.has_path(&file));
    fs::remove_file(file)?;
    assert!(
        plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)
            .is_err()
    );
    fs::remove_dir_all(root)
}

#[test]
fn directory_return_restores_only_eligible_descendants() -> io::Result<()> {
    let (root, plan) = fixture("directoryreturn")?;
    let d = root.join("Shared");
    let e = root.join("Excluded");
    let child = d.join("offline");
    fs::create_dir_all(&child)?;
    let allowed = d.join("returned.txt");
    let hidden = child.join("hidden.txt");
    fs::write(&allowed, [])?;
    fs::write(&hidden, [])?;
    fs::write(e.join("excluded.txt"), [])?;
    // Local generated files only. FILE_ATTRIBUTE_OFFLINE is a marker here,
    // not a placeholder managed by a sync client.
    let attr = |arg: &str, path: &Path| -> io::Result<()> {
        use std::os::windows::process::CommandExt;
        if !std::process::Command::new("attrib.exe")
            .creation_flags(0x08000000)
            .arg(arg)
            .arg(path)
            .status()?
            .success()
        {
            return Err(denied());
        }
        Ok(())
    };
    let mut idx = plan.scan(0, 100, |_| true)?;
    assert_eq!(idx.count(), 2);
    let batch = [
        Change {
            path: d.clone(),
            kind: Modify,
        },
        Change {
            path: e,
            kind: Modify,
        },
    ];
    attr("+O", &child)?;
    attr("+O", &d)?;
    assert!(plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)?);
    assert_eq!(idx.count(), 0);
    let mut cold = plan.scan(0, 100, |_| true)?;
    attr("-O", &d)?;
    for snap in [&mut idx, &mut cold] {
        assert!(plan.update(0, snap, &batch, 100, MAX_STORAGE, || true)?);
        assert!(snap.has_path(&allowed));
        assert_eq!(snap.count(), 1);
        assert_eq!(snap.unavailable, 1);
    }
    attr("-O", &child)?;
    assert!(plan.update(
        0,
        &mut idx,
        &[Change {
            path: child,
            kind: Modify
        }],
        100,
        MAX_STORAGE,
        || true
    )?);
    assert_eq!(idx.count(), 2);
    assert_eq!(idx.unavailable, 0);
    assert_eq!(
        idx.storage_bytes(),
        idx.entries.iter().map(cost).sum::<usize>()
    );
    assert_eq!(idx.skipped, plan.scan(0, 100, |_| true)?.skipped);
    let moved = root.with_file_name(format!("atlas-replaced-{}", std::process::id()));
    fs::rename(&root, &moved)?;
    fs::create_dir_all(&d)?;
    fs::write(&allowed, [])?;
    assert!(
        plan.update(0, &mut idx, &batch, 100, MAX_STORAGE, || true)
            .is_err()
    );
    assert!(!plan.contains(0, &idx, &allowed));
    fs::remove_dir_all(moved)?;
    fs::remove_dir_all(root)
}
