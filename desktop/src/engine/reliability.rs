//! Test the real editor, grant checks, scans and snapshots in synthetic profiles.
use super::*;
use crate::App;
use egui::{Context, Event};
use std::{fs, os::windows::fs::OpenOptionsExt};

struct Trial<'a> {
    r: Runner<'a>,
    a: App,
    requests: Receiver<Option<Action>>,
    cache: PathBuf,
    docs: PathBuf,
}
fn trial(tag: &str, run: impl FnOnce(&mut Trial<'_>) -> io::Result<()>) -> io::Result<()> {
    let top = std::env::temp_dir().join(format!("atlas-{tag}-{}", std::process::id()));
    trial_at(top, false, run)
}
fn trial_at(
    top: PathBuf,
    private: bool,
    run: impl FnOnce(&mut Trial<'_>) -> io::Result<()>,
) -> io::Result<()> {
    fs::create_dir(&top)?;
    let me = top.join("Users/Tester");
    let cache = me.join("AtlasAlpha-v1");
    if private {
        assert_eq!(
            std::env::var_os("LOCALAPPDATA").as_deref(),
            Some(me.as_os_str())
        );
        fs::create_dir_all(&me)?;
        assert_eq!(session::desktop_dir()?, cache);
    } else {
        fs::create_dir_all(&cache)?;
    }
    for n in atlas::locations::COMMON {
        fs::create_dir(me.join(n))?;
        fs::write(me.join(n).join(format!("alpha {n} ไทย 文.txt")), [])?;
    }
    let ctx = Context::default();
    ctx.enable_accesskit();
    let (client, requests, reply) = Client::isolated();
    let core = Core {
        ctx: ctx.clone(),
        reply: reply.into(),
        query: client.query.clone(),
        rev: client.revision.clone(),
        pending: client.pending.clone(),
        notified: client.notified.clone(),
    };
    let (tx, rx) = mpsc::sync_channel(2);
    let r = Runner {
        core: &core,
        cache: Some(cache.clone()),
        records: None,
        policy: None,
        info: Overview::default(),
        set: None,
        limit: false,
        paused: false,
        dirty: false,
        last: 0,
        scans: 0,
        next: Instant::now() + MINUTE,
        running: 0,
        tx,
        rx,
    };
    let mut t = Trial {
        r,
        a: App::from_client(&ctx, client),
        requests,
        cache,
        docs: me.join("Documents"),
    };
    t.r.restore();
    let policy = t.r.policy.as_ref().ok_or_else(denied)?;
    t.r.info.catalog = policy.catalog(atlas::locations::COMMON.map(|n| (n, me.join(n))), vec![]);
    t.r.announce();
    t.settle()?;
    run(&mut t)?;
    drop(t);
    fs::remove_dir_all(top)
}
impl Trial<'_> {
    fn settle(&mut self) -> io::Result<()> {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            for a in self.requests.try_iter() {
                match a {
                    None => self.r.core.notified.store(false, Ordering::Release),
                    Some(a) => self.r.command(a),
                }
            }
            self.r.update();
            typing::frame(&mut self.a, &self.r.core.ctx, vec![]);
            if self.r.running == 0
                && !self.r.set.as_ref().is_some_and(Set::busy)
                && !self.a.locations.changing
            {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::yield_now()
        }
    }
    fn type_alpha(&mut self) -> io::Result<()> {
        typing::frame(
            &mut self.a,
            &self.r.core.ctx,
            vec![Event::Text("alpha".into())],
        );
        self.settle()?;
        assert_eq!(self.a.q, "alpha");
        Ok(())
    }
    fn specific(&mut self) -> io::Result<Profile> {
        self.a
            .configure(Edit::Common(self.r.info.catalog.common.clone()));
        self.settle()?;
        assert!(self.a.client.send(Action::Folder(self.docs.clone())));
        self.settle()?;
        self.type_alpha()?;
        assert_eq!(self.a.page.hits.len(), 1);
        assert_eq!(self.r.info.profile.locations.len(), 6);
        Ok(self.r.info.profile.clone())
    }
    fn restart(&mut self) -> io::Result<()> {
        self.r.set = None;
        self.r.info = Overview::default();
        self.r.restore();
        self.settle()
    }
    fn two(&self) {
        assert_eq!(self.a.q, "alpha");
        let mut hits: Vec<_> = self.a.page.hits.iter().map(|h| h.path.clone()).collect();
        hits.sort();
        assert_eq!(
            hits,
            [
                self.docs.join("alpha Documents ไทย 文.txt"),
                self.docs.join("alpha second.txt")
            ]
        );
    }
}
#[test]
fn bg_3_sec_7_specific_interrupted_save() -> io::Result<()> {
    trial("save", |t| {
        let saved = t.specific()?;
        let original = fs::read(t.cache.join("locations.v1"))?;
        let names = fs::read(t.cache.join("names.v1"))?;
        let scope = fs::read(t.cache.join("scope.v1"))?;
        fs::write(t.docs.join("alpha second.txt"), [])?;
        for (step, (file, cut, backup, primary)) in [
            ("names.v1", names.len() / 2, true, true),
            ("names.v1", 0, true, true),
            ("names.v1", 3, true, true),
            ("names.v1", names.len() - 1, true, true),
            ("names.v1", names.len(), true, true),
            ("names.v1", 0, false, false),
            ("names.v1", names.len() / 2, false, false),
            ("", 0, false, false),
            ("scope.backup.v1", 0, false, false),
            ("scope.backup.v1", scope.len() / 2, false, false),
            ("scope.backup.v1", scope.len(), false, false),
            ("", 0, true, false),
            ("scope.v1", 0, true, false),
            ("scope.v1", scope.len() / 2, true, false),
            ("scope.v1", scope.len(), true, false),
            ("", 0, true, true),
        ]
        .into_iter()
        .enumerate()
        {
            if !primary {
                fs::remove_file(t.cache.join("scope.v1"))?;
            }
            if !backup {
                fs::remove_file(t.cache.join("scope.backup.v1"))?;
            }
            if file == "names.v1" && !backup {
                fs::remove_file(t.cache.join("names.v1"))?;
            }
            if !file.is_empty() {
                let bytes = if file == "names.v1" { &names } else { &scope };
                fs::write(
                    t.cache.join(format!("{file}.77.pending")),
                    bytes.get(..cut).ok_or_else(denied)?,
                )?;
            }
            t.restart()?;
            assert!(
                !t.r.info.recovery,
                "save step {step} wrongly required a reset"
            );
            t.two();
            assert_eq!(t.r.info.profile, saved);
            assert_eq!(fs::read(t.cache.join("locations.v1"))?, original);
            assert_eq!(session::load_locations(&t.cache)?, Some(saved.clone()));
            assert_eq!(session::recall_in(&t.cache)?, t.docs);
            println!("save step {step}: 2 hits, 6 saved grants, settings identical");
        }
        fs::write(t.cache.join("names.v1.77.pending"), b"unknown data")?;
        t.restart()?;
        assert!(t.r.info.recovery && t.r.set.is_none());
        Ok(())
    })
}
#[test]
fn bg_3_idx_2_locked_index() -> io::Result<()> {
    trial("locked", |t| {
        let saved = t.specific()?;
        let index = t.cache.join("names.v1");
        let before = fs::read(&index)?;
        // Isolate the periodic trigger. A native notification of the same
        // write may arrive after reconciliation under load. launch() installs
        // a fresh watcher after the edit, before the scan starts.
        let slot =
            t.r.set
                .as_mut()
                .and_then(|s| s.slots.first_mut())
                .ok_or_else(denied)?;
        slot.watcher = None;
        slot.due = None;
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&index)?;
        fs::write(t.docs.join("alpha second.txt"), [])?;
        // Advance the existing periodic reconciliation deadline, no F5.
        t.r.next = Instant::now();
        t.settle()?;
        t.two();
        assert!(t.r.info.error.contains("Index not saved"));
        let scans = t.r.scans;
        for _ in 0..3 {
            t.settle()?;
        }
        assert_eq!(t.r.scans, scans);
        let hit = t.a.page.hits.last().ok_or_else(denied)?.clone();
        t.r.command(Action::Open(hit, true, t.a.client.current()));
        assert!(matches!(t.a.client.rx.try_recv(), Ok(News::Copy(_, _))));
        drop(lock);
        assert_eq!(before, fs::read(&index)?);
        t.r.next = Instant::now();
        t.settle()?;
        assert_ne!(before, fs::read(&index)?);
        assert!(t.r.info.error.is_empty());
        t.restart()?;
        t.two();
        assert_eq!(t.r.info.profile, saved);
        // A reader allowing reads but denying rename also blocks publication.
        let reader = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&index)?;
        fs::write(t.docs.join("alpha third.txt"), [])?;
        t.r.next = Instant::now();
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 3);
        assert!(t.r.info.error.contains("Index not saved"));
        drop(reader);
        t.r.next = Instant::now();
        t.settle()?;
        assert!(t.r.info.error.is_empty());
        t.restart()?;
        assert_eq!(t.a.page.hits.len(), 3);
        fs::write(t.cache.join("locations.v1"), b"broken")?;
        t.r.next = Instant::now();
        t.settle()?;
        assert!(t.r.set.is_none() && t.a.page.hits.is_empty());
        Ok(())
    })
}
#[test]
fn ui_5_sec_7_exclude_in_session() -> io::Result<()> {
    trial("exclude", |t| {
        t.type_alpha()?;
        assert_eq!(t.a.page.hits.len(), 6);
        let stale =
            t.a.page
                .hits
                .iter()
                .find(|h| h.name.contains("Videos"))
                .ok_or_else(denied)?
                .clone();
        let path = stale.path.parent().ok_or_else(denied)?.to_owned();
        t.a.configure(Edit::Exclude(path.clone()));
        assert!(t.a.page.hits.is_empty());
        t.settle()?;
        assert_eq!(t.a.q, "alpha");
        assert_eq!(t.a.page.hits.len(), 5);
        assert_eq!(t.r.info.session.len(), 5);
        assert!(t.a.page.hits.iter().all(|h| h.path != stale.path));
        assert!(!t.r.set.as_ref().is_some_and(|s| s.authorize(&stale)));
        for copy in [false, true] {
            t.r.command(Action::Open(stale.clone(), copy, t.a.client.current()));
            assert!(
                matches!(t.a.client.rx.try_recv(),Ok(News::State(s)) if s.contains("Stale or inaccessible"))
            );
        }
        let p = session::load_locations(&t.cache)?.ok_or_else(denied)?;
        assert!(p.locations.is_empty() && p.specific.is_none());
        assert_eq!(p.excluded, std::slice::from_ref(&path));
        t.a.configure(Edit::Common(t.r.info.catalog.common.clone()));
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 5);
        assert!(t.r.info.session.is_empty());
        let p = session::load_locations(&t.cache)?.ok_or_else(denied)?;
        assert_eq!(p.locations.len(), 5);
        assert_eq!(p.excluded, [path]);
        let catalog = t.r.info.catalog.clone();
        t.restart()?;
        t.r.info.catalog = catalog;
        t.r.begin(true);
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 5);
        assert!(t.a.page.hits.iter().all(|h| h.path != stale.path));
        Ok(())
    })
}

#[test]
fn scope_guard_restore_temporary_locations() -> io::Result<()> {
    trial("restore-temp", |t| {
        t.type_alpha()?;
        let expected =
            t.a.page
                .hits
                .iter()
                .map(|h| h.path.clone())
                .collect::<Vec<_>>();
        assert_eq!(expected.len(), 6);
        let path = t.docs.clone();
        let (tx, rx) = mpsc::channel();
        t.a.picker = Some(rx);
        t.a.locations.pick = Some(true);
        tx.send(Ok(None)).map_err(|_| denied())?;
        t.settle()?;
        assert!(t.a.picker.is_none() && t.a.locations.pick.is_none());
        assert_eq!(t.a.page.hits.len(), 6);
        assert!(!t.r.info.saved && session::load_locations(&t.cache)?.is_none());
        t.a.configure(Edit::Exclude(path.clone()));
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 5);
        assert!(t.a.page.hits.iter().all(|h| !h.path.starts_with(&path)));
        t.a.configure(Edit::Restore(path));
        t.settle()?;
        assert_eq!(t.a.q, "alpha");
        assert_eq!(
            t.a.page
                .hits
                .iter()
                .map(|h| h.path.clone())
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(session::load_locations(&t.cache)?, Some(Profile::default()));
        t.restart()?;
        assert!(t.a.page.hits.is_empty() && t.r.info.session.is_empty());
        Ok(())
    })
}

// Isolate LOCALAPPDATA in a single child test. The parent and parallel tests
// never mutate their process environment or open real desktop settings.
#[test]
fn scope_guard_cleanup() -> io::Result<()> {
    const PARENT: &str = "ATLAS_TEST_CLEANUP_PARENT";
    let top = |id: u32| std::env::temp_dir().join(format!("atlas-cleanup-{id}"));
    let Some(id) = std::env::var(PARENT)
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
    else {
        let id = std::process::id();
        let child = std::process::Command::new(std::env::current_exe()?)
            .arg("scope_guard_cleanup")
            .env(PARENT, id.to_string())
            .env("LOCALAPPDATA", top(id).join("Users/Tester"))
            .output()?;
        let stdout = String::from_utf8_lossy(&child.stdout);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "{stdout}"
        );
        return Ok(());
    };
    for recover in [false, true] {
        trial_at(top(id), true, |t| {
            t.type_alpha()?;
            t.a.configure(Edit::Exclude(t.docs.clone()));
            t.settle()?;
            assert_eq!(t.r.info.session.len(), 5);
            if recover {
                fs::write(t.cache.join("locations.v1"), b"ATL")?;
                t.r.restore();
                t.settle()?;
                assert!(t.r.info.recovery);
            }
            assert!(t.a.client.send(Action::Forget(t.r.info.root())));
            t.settle()?;
            assert!(t.r.info.session.is_empty() && t.r.info.temporary.is_empty());
            assert!(!t.r.info.fresh && !t.r.info.saved && !t.r.info.recovery);
            assert!(session::load_locations(&t.cache)?.is_none());
            t.restart()?;
            assert!(!t.r.info.fresh && t.r.info.session.is_empty());
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn scope_guard_stale_exclusion_blocks_actions_and_delivery() -> io::Result<()> {
    trial("moved-private", |t| {
        t.specific()?;
        let old = t.docs.join("Private");
        let new = t.docs.join("Moved");
        fs::create_dir(&old)?;
        fs::write(old.join("alpha hidden.txt"), [])?;
        t.a.configure(Edit::Exclude(old.clone()));
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 1);
        let hit = t.a.page.hits.first().ok_or_else(denied)?.clone();
        assert!(t.r.set.as_ref().is_some_and(|s| s.authorize(&hit)));
        fs::rename(&old, &new)?;
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        assert!(!set.authorize(&hit));
        assert!(set.invalidate());
        assert!(set.slots.iter().all(|s| s.snapshot.is_none()));
        t.r.begin(false);
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 1);
        assert_eq!(t.a.page.hits.first().map(|h| &h.path), Some(&hit.path));
        t.restart()?;
        assert_eq!(t.a.page.hits.len(), 1);
        assert_eq!(t.a.page.hits.first().map(|h| &h.path), Some(&hit.path));
        Ok(())
    })
}

#[test]
fn scope_guard_restore_does_not_renew_expired_or_disabled_roots() -> io::Result<()> {
    trial("expired-temp", |t| {
        t.type_alpha()?;
        t.a.configure(Edit::Exclude(t.docs.clone()));
        t.settle()?;
        fs::rename(&t.docs, t.docs.with_file_name("OldDocuments"))?;
        fs::create_dir(&t.docs)?;
        fs::write(t.docs.join("alpha replacement.txt"), [])?;
        t.a.configure(Edit::Restore(t.docs.clone()));
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 5);
        assert!(t.a.page.hits.iter().all(|h| !h.path.starts_with(&t.docs)));
        Ok(())
    })?;
    trial("disabled-temp", |t| {
        t.type_alpha()?;
        t.a.configure(Edit::Common(t.r.info.catalog.common.clone()));
        t.settle()?;
        let other =
            t.r.info
                .profile
                .locations
                .iter()
                .find(|g| g.path != t.docs)
                .ok_or_else(denied)?
                .clone();
        t.a.configure(Edit::Toggle(other.clone()));
        t.settle()?;
        t.a.configure(Edit::Exclude(t.docs.clone()));
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 4);
        t.a.configure(Edit::Restore(t.docs.clone()));
        t.settle()?;
        assert_eq!(t.a.q, "alpha");
        assert_eq!(t.a.page.hits.len(), 5);
        assert!(
            t.a.page
                .hits
                .iter()
                .all(|h| !h.path.starts_with(&other.path))
        );
        Ok(())
    })
}

#[test]
fn saved_hints_are_checked_before_catchup() -> io::Result<()> {
    trial("checkhint", |t| {
        t.a.configure(Edit::Add(t.docs.clone()));
        t.settle()?;
        t.type_alpha()?;
        let path = t.cache.join("index-00.v2");
        assert!(path.is_file());
        let settings = fs::read(t.cache.join("locations.v1"))?;
        let image = atlas::file_identity(&path)?;
        t.r.set = None;
        t.r.restore();
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        assert!(set.busy());
        let p = set.page("alpha", || false).ok_or_else(denied)?;
        assert_eq!(p.hits.len(), 1);
        assert!(p.status.contains("Partial"));
        assert!(set.authorize(&p.hits[0]));
        assert_eq!(fs::read(t.cache.join("previous-settings.v1"))?, settings);
        t.settle()?;
        assert_eq!(image, atlas::file_identity(&path)?);
        t.r.set = None;
        let old = t.docs.join("alpha Documents ไทย 文.txt");
        fs::rename(&old, t.docs.join("alpha new.txt"))?;
        fs::write(t.docs.join("alpha added.txt"), [])?;
        t.r.restore();
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        assert!(!set.authorize(&p.hits[0]));
        assert!(
            set.page("alpha", || false)
                .ok_or_else(denied)?
                .hits
                .is_empty()
        );
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 2);
        fs::write(&path, b"invalid")?;
        t.restart()?;
        assert_eq!(t.a.page.hits.len(), 2);
        assert!(!t.r.info.recovery);
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)?;
        t.restart()?;
        assert_eq!(t.a.page.hits.len(), 2);
        drop(lock);
        assert_eq!(fs::read(t.cache.join("locations.v1"))?, settings);
        assert!(!t.r.info.fresh);
        Ok(())
    })
}

#[test]
fn uneven_locations_lend_unused_capacity_without_breaking_caps() -> io::Result<()> {
    trial("lend", |t| {
        let policy = t.r.policy.as_ref().ok_or_else(denied)?;
        let mut p = Profile {
            mode: Mode::Everywhere,
            ..Profile::default()
        };
        for n in 0..6 {
            let dir = t.docs.join(format!("share{n}"));
            fs::create_dir(&dir)?;
            p.add(policy.grant(&dir, "Folder")?)?;
            for i in 0..if n == 0 { 47 } else { 1 } {
                fs::write(dir.join(format!("{i}.txt")), [])?;
            }
        }
        for limit in [52, 42] {
            let mut set = Set::new(policy.plan(&p, &Default::default()));
            set.queue(0..6);
            let mut calls = [0; 6];
            while let Some(n) = set.todo.pop_front() {
                calls[n] += 1;
                let (max, bytes) = set.allocation(n, limit);
                let idx = set.plan.scan_budget(n, max, bytes, |_| true)?;
                let cost = (idx.count(), idx.storage_bytes());
                set.slots[n].reserved = cost;
                set.slots[n].snapshot = Some(idx);
                assert!(set.slots.iter().map(|s| s.reserved.0).sum::<usize>() <= limit);
                assert!(
                    set.slots.iter().map(|s| s.reserved.1).sum::<usize>() <= atlas::MAX_STORAGE
                );
                if !set.busy() {
                    set.expand(limit);
                }
            }
            assert_eq!(calls, [2, 1, 1, 1, 1, 1]);
            let first = set.slots[0].snapshot.as_ref().ok_or_else(denied)?;
            assert_eq!(first.count(), limit - 5);
            assert_eq!(first.capped, limit < 52);
        }
        Ok(())
    })
}

#[test]
fn health_does_not_walk_and_gaps_repair_once() -> io::Result<()> {
    trial("healthgap", |t| {
        t.a.configure(Edit::Add(t.docs.clone()));
        t.settle()?;
        let scans = t.r.scans;
        for _ in 0..30 {
            t.r.next = Instant::now();
            t.settle()?;
        }
        assert_eq!(t.r.scans, scans);
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        set.wall -= Duration::from_secs(60);
        t.settle()?;
        assert_eq!(t.r.scans, scans + 1);
        t.settle()?;
        assert_eq!(t.r.scans, scans + 1);
        t.r.command(Action::Refresh);
        t.settle()?;
        assert_eq!(t.r.scans, scans + 2);
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        let s = &mut set.slots[0];
        let now = Instant::now();
        for _ in 0..3 {
            s.observe(Err(io::ErrorKind::InvalidData.into()), now);
        }
        assert!(s.watcher.is_none());
        assert!(set.poll(now).is_empty());
        assert_eq!(set.poll(now + COALESCE), [0]);
        set.slots[0].due = Some(now);
        t.settle()?;
        assert_eq!(t.r.scans, scans + 3);
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        assert!(set.slots[0].watcher.is_some());
        let s = &mut set.slots[0];
        let burst = (0..1025)
            .map(|_| atlas::Change {
                path: t.docs.join("single"),
                kind: atlas::ChangeKind::Modify,
            })
            .collect();
        s.observe(Ok(burst), now);
        assert!(s.batch.is_empty() && s.watcher.is_none());
        Ok(())
    })
}
#[test]
fn live_change_during_scan_then_rename_delete_no_full_walk() -> io::Result<()> {
    trial("raceedit", |t| {
        let here = t.docs.join("alpha gap.txt");
        let there = t.docs.join("alpha renamed.txt");
        assert!(
            t.a.client
                .send(Action::Configure(Edit::Add(t.docs.clone())))
        );
        t.r.command(
            t.requests
                .recv()
                .map_err(|_| denied())?
                .ok_or_else(denied)?,
        );
        t.r.launch();
        fs::write(&here, [])?;
        t.settle()?;
        t.type_alpha()?;
        let scans = t.r.scans;
        for op in 0..3 {
            if op == 1 {
                fs::rename(&here, &there)?
            }
            if op == 2 {
                fs::remove_file(&there)?
            }
            let end = Instant::now() + Duration::from_secs(8);
            loop {
                t.settle()?;
                let ok = match op {
                    0 => t.a.page.hits.iter().any(|h| h.path == here),
                    1 => {
                        t.a.page.hits.iter().any(|h| h.path == there)
                            && !t.a.page.hits.iter().any(|h| h.path == here)
                    }
                    _ => t.a.page.hits.len() == 1,
                };
                if ok {
                    break;
                }
                if Instant::now() > end {
                    return Err(io::ErrorKind::TimedOut.into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let set = t.r.set.as_ref().ok_or_else(denied)?;
            assert!(t.a.page.hits.iter().all(|h| set.authorize(h)));
            assert_eq!(t.r.scans, scans);
        }
        Ok(())
    })
}

#[test]
fn four_saved_modes_revalidate_permissions_and_root_replacement() -> io::Result<()> {
    trial("cache-modes", |t| {
        let policy = t.r.policy.as_ref().ok_or_else(denied)?;
        let catalog = policy.catalog([], [t.docs.clone()]);
        let mut drive = catalog.drives.first().ok_or_else(denied)?.clone();
        drive.enabled = true;
        let folder = policy.grant(&t.docs, "Folder")?;
        let item = t.docs.join("alpha Documents ไทย 文.txt");
        for mode in [Mode::Everywhere, Mode::Custom, Mode::Specific, Mode::Pc] {
            let p = Profile {
                mode,
                specific: Some(folder.clone()),
                locations: vec![if mode == Mode::Pc {
                    drive.clone()
                } else {
                    folder.clone()
                }],
                ..Profile::default()
            };
            session::save_locations(&t.cache, &p)?;
            let h = session::Hints::bind(&t.cache, &p)?;
            let plan = policy.plan(&p, &catalog);
            let idx = plan.scan(0, 100, |_| true)?;
            h.store(&plan, 0, &idx)?;
            let mut set = Set::new(plan);
            set.warm(h, 100);
            let page = set.page("alpha", || false).ok_or_else(denied)?;
            assert_eq!(page.hits.len(), 1);
            let hit = &page.hits[0];
            assert!(set.authorize(hit));
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&item)?;
            assert!(!set.authorize(hit));
            assert!(
                set.page("alpha", || false)
                    .ok_or_else(denied)?
                    .hits
                    .is_empty()
            );
            drop(lock);
            let old = t.docs.with_file_name("removed");
            fs::rename(&t.docs, &old)?;
            fs::create_dir(&t.docs)?;
            fs::write(&item, [])?;
            assert!(policy.plan(&p, &catalog).roots.is_empty());
            assert!(set.invalidate());
            assert!(!set.authorize(hit));
            fs::remove_file(&item)?;
            fs::remove_dir(&t.docs)?;
            fs::rename(old, &t.docs)?;
            assert_eq!(policy.plan(&p, &catalog).roots.len(), 1);
        }
        Ok(())
    })
}
#[test]
fn offline_move_into_exclusion_never_revives_or_persists_session_hits() -> io::Result<()> {
    trial("hidden-offline", |t| {
        t.type_alpha()?;
        assert!(
            fs::read_dir(&t.cache)?
                .all(|e| e.is_ok_and(|f| !f.file_name().to_string_lossy().starts_with("index-")))
        );
        let work = t.docs.join("Work");
        let hidden = t.docs.join("Private");
        fs::create_dir(&work)?;
        fs::create_dir(&hidden)?;
        fs::write(work.join("alpha classified.txt"), [])?;
        t.a.configure(Edit::Add(t.docs.clone()));
        t.settle()?;
        t.a.configure(Edit::Exclude(hidden.clone()));
        t.settle()?;
        let hit =
            t.a.page
                .hits
                .iter()
                .find(|h| h.path.starts_with(&work))
                .ok_or_else(denied)?
                .clone();
        t.r.set = None;
        fs::rename(&work, hidden.join("Work"))?;
        t.r.restore();
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        assert!(!set.authorize(&hit));
        let warm = set.page("alpha", || false).ok_or_else(denied)?;
        assert_eq!(warm.hits.len(), 1);
        t.settle()?;
        assert_eq!(t.a.page.hits.len(), 1);
        assert!(!t.a.page.hits[0].path.starts_with(&hidden));
        Ok(())
    })
}

#[test]
fn disabled_child_stays_closed_when_moved_within_saved_parent() -> io::Result<()> {
    trial("closed-move", |t| {
        let child = t.docs.join("Disabled");
        fs::create_dir(&child)?;
        fs::write(child.join("secret.txt"), [])?;
        let policy = t.r.policy.as_ref().ok_or_else(denied)?;
        let mut p = Profile {
            mode: Mode::Everywhere,
            ..Profile::default()
        };
        p.add(policy.grant(&t.docs, "Folder")?)?;
        let mut closed = policy.grant(&child, "Folder")?;
        closed.enabled = false;
        p.add(closed)?;
        let active = policy.plan(&p, &Default::default());
        assert_eq!(active.scan(0, 100, |_| true)?.count(), 1);
        fs::rename(&child, t.docs.join("Renamed"))?;
        fs::create_dir(&child)?;
        fs::write(child.join("other.txt"), [])?;
        assert!(!active.valid(0));
        let plan = policy.plan(&p, &Default::default());
        if !plan.roots.is_empty() {
            assert_eq!(plan.scan(0, 100, |_| true)?.count(), 1);
        } else {
            assert!(!plan.blocked.is_empty());
        }
        Ok(())
    })
}
#[test]
fn case_change_during_shutdown_cannot_publish_an_old_spelling() -> io::Result<()> {
    trial("spelling", |t| {
        let old = t.docs.join("resume.txt");
        let now = t.docs.join("RESUME.txt");
        fs::write(&old, [])?;
        t.a.configure(Edit::Add(t.docs.clone()));
        t.settle()?;
        let hit =
            t.r.set
                .as_mut()
                .ok_or_else(denied)?
                .page("resume", || false)
                .ok_or_else(denied)?
                .hits[0]
                .clone();
        t.r.set = None;
        fs::rename(old, &now)?;
        t.r.restore();
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        assert!(!set.authorize(&hit));
        assert!(
            set.page("resume", || false)
                .ok_or_else(denied)?
                .hits
                .is_empty()
        );
        t.settle()?;
        let page =
            t.r.set
                .as_mut()
                .ok_or_else(denied)?
                .page("resume", || false)
                .ok_or_else(denied)?;
        assert_eq!(page.hits[0].path, now);
        assert_eq!(page.hits[0].path.file_name(), now.file_name());
        Ok(())
    })
}

#[test]
fn lost_batch_keeps_live_rows_until_verified_replacement() -> io::Result<()> {
    trial("continuity", |t| {
        t.specific()?;
        let hit = t.a.selected_hit().ok_or_else(denied)?.clone();
        let added = t.docs.join("alpha later.txt");
        fs::write(&added, [])?;
        let scans = t.r.scans;
        let set = t.r.set.as_mut().ok_or_else(denied)?;
        let now = Instant::now();
        let slot = &mut set.slots[0];
        slot.observe(Err(io::ErrorKind::InvalidData.into()), now);
        slot.due = Some(now);
        t.r.update();
        assert_eq!(t.r.scans, scans + 1);
        let set = t.r.set.as_ref().ok_or_else(denied)?;
        assert!(set.authorize(&hit));
        typing::frame(&mut t.a, &t.r.core.ctx, vec![]);
        assert_eq!(t.a.selected_hit().map(|v| &v.id), Some(&hit.id));
        assert!(t.a.page.status.contains("Partial"));
        // Type while the replacement is outstanding. No update or action
        // may turn the prior selection into the replacement at the same path.
        typing::frame(&mut t.a, &t.r.core.ctx, vec![Event::Text(" ".into())]);
        t.settle()?;
        assert_eq!(t.a.q, "alpha ");
        assert_eq!(t.a.selected_hit().map(|v| &v.id), Some(&hit.id));
        let slot = &mut t.r.set.as_mut().ok_or_else(denied)?.slots[0];
        slot.observe(Err(io::ErrorKind::InvalidData.into()), Instant::now());
        slot.due = Some(Instant::now());
        t.r.update();
        let set = t.r.set.as_ref().ok_or_else(denied)?;
        fs::rename(&hit.path, t.docs.join("moved.txt"))?;
        fs::write(&hit.path, b"different")?;
        assert!(!set.authorize(&hit));
        // A subsequent write can also complete after the last nonblocking
        // read. Require safe delivery throughout, then verify convergence.
        let until = Instant::now() + Duration::from_secs(8);
        loop {
            t.settle()?;
            assert!(t.a.page.hits.iter().all(|h| h.id != hit.id));
            assert_ne!(t.a.selected_hit().map(|h| &h.path), Some(&added));
            if t.a.page.hits.len() == 2 {
                break;
            }
            if Instant::now() >= until {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(t.a.page.hits.len(), 2);
        assert!(t.a.page.hits.iter().all(|r| r.id != hit.id));
        let current =
            t.a.page
                .hits
                .iter()
                .find(|h| h.path == added)
                .ok_or_else(denied)?
                .clone();
        fs::remove_file(&added)?;
        assert!(!t.r.set.as_ref().ok_or_else(denied)?.authorize(&current));
        Ok(())
    })
}

#[test]
fn revocation_supersedes_inflight_repair() -> io::Result<()> {
    trial("revokecatchup", |t| {
        t.specific()?;
        let hit = t.a.selected_hit().ok_or_else(denied)?.clone();
        let slot = &mut t.r.set.as_mut().ok_or_else(denied)?.slots[0];
        slot.observe(Err(io::ErrorKind::InvalidData.into()), Instant::now());
        slot.due = Some(Instant::now());
        t.r.update();
        assert_eq!(t.r.running, 1);
        assert!(t.a.client.send(Action::Forget(t.docs.clone())));
        t.settle()?;
        assert!(t.r.set.is_none());
        assert!(t.a.page.hits.is_empty());
        assert!(
            !t.a.client
                .rx
                .try_iter()
                .any(|n| matches!(n,News::Copy(_,v) if v==copy_path(&hit)))
        );
        Ok(())
    })
}

#[test]
fn replay_survives_many_bounded_slices() -> io::Result<()> {
    trial("slices", |t| {
        t.specific()?;
        let s = t.r.set.as_mut().ok_or_else(denied)?;
        let initial = s.slots[0].snapshot.as_ref().ok_or_else(denied)?.count();
        let now = Instant::now();
        for i in 0..128 {
            let path = t.docs.join(format!("new-{i}.txt"));
            fs::write(&path, [])?;
            s.slots[0].batch.push(atlas::Change {
                path,
                kind: atlas::ChangeKind::Add,
            });
        }
        // A virtual budget, independent of filesystem speed. The first slice
        // expires immediately. Later slices permit a handful of paths each.
        let mut prior = initial;
        for tick in 0..100 {
            let mut credit = if tick == 0 { 0 } else { 20 };
            let result = s.patch(0, 1000, now, || {
                credit -= 1;
                credit >= 0
            });
            if let Err(e) = result {
                assert_eq!(e.kind(), io::ErrorKind::Interrupted);
            }
            let current = s.slots[0].snapshot.as_ref().ok_or_else(denied)?.count();
            assert!(current >= prior);
            assert_eq!(current + s.slots[0].batch.len(), initial + 128);
            if tick == 0 {
                assert_eq!(current, initial)
            }
            prior = current;
            if s.slots[0].batch.is_empty() {
                break;
            }
        }
        assert_eq!(prior, initial + 128);
        assert_eq!(s.slots[0].reserved.0, prior);
        Ok(())
    })
}

#[test]
fn interrupted_busy_location_returns_capacity_to_quiet_peer() -> io::Result<()> {
    trial("reservations", |t| {
        let policy = t.r.policy.as_ref().ok_or_else(denied)?;
        let mut p = Profile {
            mode: Mode::Everywhere,
            ..Profile::default()
        };
        for label in ["busy", "quiet"] {
            let d = t.docs.join(label);
            fs::create_dir(&d)?;
            p.add(policy.grant(&d, "Folder")?)?;
            fs::write(d.join("initial"), [])?;
        }
        let mut s = Set::new(policy.plan(&p, &Default::default()));
        for i in 0..2 {
            let idx = s.plan.scan_budget(i, 4, 8192, |_| true)?;
            s.slots[i].reserved = (idx.count(), idx.storage_bytes());
            s.slots[i].snapshot = Some(idx);
            s.slots[i].watcher = Some(Watcher::start(&s.plan.roots[i].path)?);
        }
        let now = Instant::now();
        for i in 1..=3 {
            // Inject failed replay after reserving all available capacity.
            s.slots[0].reserved = s.budget(0, 5);
            s.slots[0].defer(now);
            let path = s.plan.roots[1].path.join(format!("quiet-{i}"));
            fs::write(&path, [])?;
            s.slots[1].batch.push(atlas::Change {
                path,
                kind: atlas::ChangeKind::Add,
            });
            s.patch(1, 5, now, || true)?;
            let quiet = s.slots[1].snapshot.as_ref().ok_or_else(denied)?;
            assert_eq!(quiet.count(), 1 + i);
            assert!(!quiet.capped);
            for slot in &s.slots {
                let idx = slot.snapshot.as_ref().ok_or_else(denied)?;
                assert_eq!(slot.reserved, (idx.count(), idx.storage_bytes()));
            }
        }
        assert_eq!(s.budget(usize::MAX, 5).0, 0);
        let path = s.plan.roots[1].path.join("over");
        fs::write(&path, [])?;
        s.slots[1].batch.push(atlas::Change {
            path,
            kind: atlas::ChangeKind::Add,
        });
        s.patch(1, 5, now, || true)?;
        assert!(s.slots[1].snapshot.as_ref().ok_or_else(denied)?.capped);
        assert_eq!(s.slots[1].reserved.0, 4);
        let path = s.plan.roots[0].path.join("initial");
        fs::remove_file(&path)?;
        s.slots[0].watcher = Some(Watcher::start(&s.plan.roots[0].path)?);
        s.slots[0].catchup = None;
        s.slots[0].batch.push(atlas::Change {
            path,
            kind: atlas::ChangeKind::Remove,
        });
        s.patch(0, 5, now, || true)?;
        s.expand(5);
        assert_eq!(s.todo.pop_front(), Some(1));
        assert_eq!(s.allocation(1, 5).0, 5);
        Ok(())
    })
}

#[test]
fn catchup_actions_revalidate_exact_targets() -> io::Result<()> {
    trial("live-target", |t| {
        t.specific()?;
        let first = t.a.selected_hit().ok_or_else(denied)?.clone();
        let exercise = |t: &mut Trial<'_>, hit: &Hit, live: bool| {
            let _ = t.a.client.rx.try_iter().count();
            let rev = t.a.client.current();
            for copy in [true, false] {
                t.r.command(Action::Open(hit.clone(), copy, rev))
            }
            let copies =
                t.a.client
                    .rx
                    .try_iter()
                    .filter_map(|v| match v {
                        News::Copy(_, p) => Some(p),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
            let shown = REVEALED.take();
            if live {
                assert_eq!(copies, [copy_path(hit)]);
                assert_eq!(shown, Some(hit.path.clone()));
            } else {
                assert!(copies.is_empty());
                assert_eq!(shown, None);
            }
        };
        let slot = &mut t.r.set.as_mut().ok_or_else(denied)?.slots[0];
        slot.batch = arriving(&t.docs, 0, 16)?;
        slot.slicing = true;
        exercise(t, &first, true);
        let slot = &mut t.r.set.as_mut().ok_or_else(denied)?.slots[0];
        slot.defer(Instant::now());
        exercise(t, &first, true);
        // Hold the old identity at a different spelling to rule out file ID reuse.
        fs::rename(&first.path, t.docs.join("retired"))?;
        exercise(t, &first, false);
        fs::write(&first.path, b"replacement")?;
        exercise(t, &first, false);
        let secret = t.docs.join("confidential");
        fs::create_dir(&secret)?;
        let child = secret.join("alpha inside");
        fs::write(&child, [])?;
        t.r.command(Action::Refresh);
        t.settle()?;
        let hidden =
            t.a.page
                .hits
                .iter()
                .find(|v| v.path == child)
                .ok_or_else(denied)?
                .clone();
        let replacement =
            t.a.page
                .hits
                .iter()
                .find(|h| h.path == first.path)
                .ok_or_else(denied)?
                .clone();
        let slot = &mut t.r.set.as_mut().ok_or_else(denied)?.slots[0];
        slot.batch = arriving(&t.docs, 16, 16)?;
        slot.slicing = true;
        fs::remove_file(&replacement.path)?;
        exercise(t, &replacement, false);
        fs::write(&replacement.path, b"returned")?;
        t.a.configure(Edit::Exclude(secret));
        t.settle()?;
        let slot = &mut t.r.set.as_mut().ok_or_else(denied)?.slots[0];
        slot.batch = arriving(&t.docs, 32, 16)?;
        slot.slicing = true;
        slot.defer(Instant::now());
        exercise(t, &hidden, false);
        let remaining = t.a.page.hits.first().ok_or_else(denied)?.clone();
        t.r.command(Action::Forget(t.docs.clone()));
        exercise(t, &remaining, false);
        Ok(())
    })
}
#[test]
fn stale_scan_cannot_charge_replacement_or_revive_paused_work() -> io::Result<()> {
    trial("scan-owner", |t| {
        t.specific()?;
        t.r.command(Action::Refresh);
        t.r.launch();
        assert_eq!(t.r.running, 1);
        t.r.command(Action::Pause(true));
        let s = t.r.set.as_ref().ok_or_else(denied)?;
        let before = s.slots[0].reserved;
        let idx = s.slots[0].snapshot.as_ref().ok_or_else(denied)?;
        assert_eq!(before, (idx.count(), idx.storage_bytes()));
        assert!(!s.slots[0].active);
        t.settle()?;
        let s = t.r.set.as_ref().ok_or_else(denied)?;
        assert_eq!(s.waiting, 0);
        assert_eq!(s.slots[0].reserved, before);
        // Simulate a current failed scan, separate from the cancelled generation.
        t.r.paused = false;
        let s = t.r.set.as_mut().ok_or_else(denied)?;
        s.slots[0].active = true;
        s.slots[0].reserved = (100, 65536);
        s.waiting = 1;
        t.r.running = 1;
        t.r.tx
            .send(Done {
                index: 0,
                stop: s.stop.clone(),
                result: Err(denied()),
            })
            .map_err(|_| denied())?;
        t.r.update();
        let s = t.r.set.as_ref().ok_or_else(denied)?;
        assert_eq!(s.slots[0].reserved, (0, 0));
        assert!(!s.slots[0].active);
        assert!(!s.busy());
        Ok(())
    })
}

// The production continuation decides whether a whole transaction fits.
// Give successful test slices a fixed cost, independent of filesystem speed.
impl Set {
    fn patch(
        &mut self,
        n: usize,
        limit: usize,
        now: Instant,
        keep: impl FnMut() -> bool,
    ) -> io::Result<bool> {
        self.apply_slice(n, limit, now, keep, || COALESCE / 4)
    }
}

fn arriving(root: &Path, start: usize, count: usize) -> io::Result<Vec<atlas::Change>> {
    (start..start + count)
        .map(|i| {
            let path = root.join(format!("new-{i}.txt"));
            fs::write(&path, [])?;
            Ok(atlas::Change {
                path,
                kind: atlas::ChangeKind::Add,
            })
        })
        .collect()
}

#[test]
fn one_interruption_recovers_while_files_keep_arriving() -> io::Result<()> {
    for per in [10, 40, 120] {
        trial("steady", |t| {
            t.specific()?;
            let s = t.r.set.as_mut().ok_or_else(denied)?;
            let initial = s.slots[0].reserved.0;
            // At 120 per turn even 60, 90, 135 and three full slices
            // cover the 840 arrivals including the interrupted transaction.
            for turn in 0..15 {
                let now = Instant::now();
                s.slots[0].observe(Ok(arriving(&t.docs, turn * per, per)?), now);
                assert!(!s.slots[0].missed);
                let result = s.patch(0, 100_000, now, || turn != 5);
                if turn == 5 {
                    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
                    assert_eq!(s.slots[0].batch.len(), per);
                } else {
                    assert!(result?);
                }
                let slot = &s.slots[0];
                let idx = slot.snapshot.as_ref().ok_or_else(denied)?;
                assert_eq!(slot.reserved, (idx.count(), idx.storage_bytes()));
                assert_eq!(idx.count() + slot.batch.len(), initial + (turn + 1) * per);
                if !(5..11).contains(&turn) {
                    assert!(slot.batch.is_empty(), "turn {turn}, rate {per}");
                    assert!(!slot.slicing);
                }
            }
            let truth = s
                .plan
                .scan_budget(0, 100_000, atlas::MAX_STORAGE, |_| true)?;
            assert!(s.slots[0].snapshot.as_ref().unwrap().same_snapshot(&truth));
            Ok(())
        })?;
    }
    Ok(())
}

fn paired_roots(t: &mut Trial<'_>) -> io::Result<()> {
    let quiet = t.docs.with_file_name("quiet");
    fs::create_dir(&quiet)?;
    t.a.configure(Edit::TestRoots(vec![t.docs.clone(), quiet.clone()]));
    t.settle()?;
    t.type_alpha()?;
    let s = t.r.set.as_ref().ok_or_else(denied)?;
    assert_eq!(s.slots.len(), 2);
    assert_eq!(s.plan.roots[0].path, t.docs);
    assert_eq!(s.plan.roots[1].path, quiet);
    Ok(())
}
#[test]
fn repeated_interruptions_keep_prefix_and_yield_to_peer() -> io::Result<()> {
    trial("pressure", |t| {
        paired_roots(t)?;
        let s = t.r.set.as_mut().ok_or_else(denied)?;
        let quiet = s.plan.roots[1].path.clone();
        let base = s.slots[0].reserved;
        let peer = s.slots[1].reserved.0;
        let now = Instant::now();
        // Retry the same uncommitted prefix. Cancel in mid-batch,
        // then exhaust two more turns while the other root progresses.
        for i in 0..3 {
            s.slots[0].observe(Ok(arriving(&t.docs, 32 * i, 32)?), now);
            s.slots[1].observe(Ok(arriving(&quiet, i, 1)?), now);
            let mut credit = 3;
            let err = s
                .patch(0, 100_000, now, || {
                    credit -= 1;
                    credit >= 0
                })
                .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::Interrupted);
            assert_eq!(s.slots[0].reserved, base);
            assert_eq!(s.slots[0].batch.len(), 32 * (i + 1));
            assert!(s.checking());
            assert!(s.patch(1, 100_000, now, || true)?);
            assert_eq!(s.slots[1].reserved.0, peer + i + 1);
        }
        // A nearly exhausted turn should not double straight back to
        // the failing size. Fast turns can reclaim the remaining capacity.
        assert_eq!(s.slots[0].quantum, 4);
        assert!(s.apply_slice(0, 100_000, now, || true, || COALESCE * 9 / 10)?);
        assert!(s.slots[0].quantum < 8);
        assert!(s.slots[0].batch[0].path.ends_with("new-4.txt"));
        // Allow the same six recovery turns after the second expiry.
        for step in 3..18 {
            s.slots[0].observe(Ok(arriving(&t.docs, 32 * step, 32)?), now);
            let expire = step == 11;
            let res = s.patch(0, 100_000, now, || !expire);
            if expire {
                assert_eq!(res.unwrap_err().kind(), io::ErrorKind::Interrupted);
            } else {
                assert!(res?);
            }
            let slot = &s.slots[0];
            assert_eq!(slot.reserved.0 + slot.batch.len(), base.0 + 32 * (step + 1));
            if step == 10 || step == 17 {
                assert!(slot.batch.is_empty());
            }
        }
        assert!(!s.checking());
        Ok(())
    })
}

#[test]
fn overload_reports_partial_and_repairs_without_blocking_quiet_root() -> io::Result<()> {
    trial("overload", |t| {
        paired_roots(t)?;
        let scans = t.r.scans;
        let s = t.r.set.as_mut().ok_or_else(denied)?;
        let peer = s.slots[1].reserved.0;
        let quiet = s.plan.roots[1].path.clone();
        let now = Instant::now();
        // Drive intake directly. Overflow the accumulated queue with
        // individually legal bursts while the first slice is stalled.
        s.slots[0].watcher = None;
        s.slots[0].observe(Ok(arriving(&t.docs, 0, 600)?), now);
        assert_eq!(
            s.patch(0, 100_000, now, || false).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(s.slots[0].batch.len(), 600);
        s.slots[0].observe(Ok(arriving(&t.docs, 600, 600)?), now);
        assert!(s.slots[0].missed && s.slots[0].batch.is_empty());
        s.slots[1].observe(Ok(arriving(&quiet, 0, 1)?), now);
        s.slots[1].due = Some(now);
        t.r.update();
        let s = t.r.set.as_ref().ok_or_else(denied)?;
        assert_eq!(t.r.scans, scans + 1);
        assert_eq!(s.slots[1].reserved.0, peer + 1);
        assert!(s.checking());
        typing::frame(&mut t.a, &t.r.core.ctx, vec![]);
        assert!(t.a.page.status.contains("Partial"));
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            t.settle()?;
            let s = t.r.set.as_ref().ok_or_else(denied)?;
            if !s.checking() && s.slots[0].batch.is_empty() {
                let slot = &s.slots[0];
                assert!(slot.watcher.is_some() && !slot.missed);
                for i in [0, 1] {
                    let truth = s
                        .plan
                        .scan_budget(i, 100_000, atlas::MAX_STORAGE, |_| true)?;
                    let idx = s.slots[i].snapshot.as_ref().ok_or_else(denied)?;
                    assert!(idx.same_snapshot(&truth));
                    assert_eq!(s.slots[i].reserved, (idx.count(), idx.storage_bytes()));
                }
                assert_eq!(t.r.scans, scans + 1);
                return Ok(());
            }
            if Instant::now() >= end {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    })
}
