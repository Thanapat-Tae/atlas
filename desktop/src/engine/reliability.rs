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
    fs::create_dir(&top)?;
    let me = top.join("Users/Tester");
    let cache = me.join("AtlasAlpha-v1");
    fs::create_dir_all(&cache)?;
    for n in atlas::locations::COMMON {
        fs::create_dir(me.join(n))?;
        fs::write(me.join(n).join(format!("alpha {n} ไทย 文.txt")), [])?;
    }
    let ctx = Context::default();
    ctx.enable_accesskit();
    let (client, requests, reply) = Client::isolated();
    let core = Core {
        ctx: ctx.clone(),
        reply,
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
