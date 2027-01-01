use super::*;
use std::fs;

#[test]
fn ui_5_srch_5_refusal_keeps_active_search() -> io::Result<()> {
    for count in [2, 6] {
        let top =
            std::env::temp_dir().join(format!("atlas-refusal-{count}-{}", std::process::id()));
        let me = top.join("Users/Tester");
        let cache = me.join("AtlasAlpha-v1");
        fs::create_dir_all(&cache)?;
        let other = top.join("Users/Other");
        fs::create_dir_all(&other)?;
        let policy = Policy::new(cache.clone(), top.join("Users"), me.clone(), vec![])?;
        let mut expected = vec![];
        let mut profile = Profile::default();
        for name in atlas::locations::COMMON.into_iter().take(count) {
            let dir = me.join(name);
            fs::create_dir_all(&dir)?;
            let hit = dir.join(format!("alpha {name} เอกสาร 文.txt"));
            fs::File::create_new(&hit)?;
            expected.push(hit);
            profile.add(policy.grant(&dir, "Folder")?)?;
        }
        expected.sort();
        session::save_locations(&cache, &profile)?;
        let (client, commands, reply) = Client::isolated();
        let core = Core {
            ctx: egui::Context::default(),
            reply: reply.into(),
            query: client.query.clone(),
            rev: client.revision.clone(),
            pending: client.pending.clone(),
            notified: client.notified.clone(),
        };
        let (tx, rx) = mpsc::sync_channel(2);
        let mut runner = Runner {
            core: &core,
            records: Some(session::Records::inspect(&cache)?),
            cache: Some(cache.clone()),
            policy: Some(policy.clone()),
            info: Overview {
                profile: profile.clone(),
                saved: true,
                ..Default::default()
            },
            set: None,
            limit: false,
            paused: false,
            dirty: true,
            last: 0,
            scans: 0,
            next: Instant::now() + MINUTE,
            running: 0,
            tx,
            rx,
        };
        let mut set = Set::new(policy.plan(&profile, &Catalog::default()));
        for (i, s) in set.slots.iter_mut().enumerate() {
            s.snapshot = Some(set.plan.scan(i, 100, |_| true)?);
            s.status = "Ready".into();
        }
        let token = set.stop.clone();
        runner.set = Some(set);
        let send = |r: &mut Runner<'_>, a| {
            assert!(client.send(a));
            r.command(commands.try_iter().flatten().next().ok_or_else(denied)?);
            r.update();
            Ok::<(), io::Error>(())
        };
        let page = || {
            client
                .rx
                .try_iter()
                .filter_map(|n| match n {
                    News::View(v, p) if v == client.current() => Some(p),
                    News::Scope(p) => {
                        assert!(!p.as_os_str().is_empty());
                        None
                    }
                    _ => None,
                })
                .last()
                .ok_or_else(denied)
        };
        let paths = |p: Page| {
            let mut v: Vec<_> = p.hits.into_iter().map(|h| h.path).collect();
            v.sort();
            v
        };
        client.search("alpha");
        runner.update();
        assert_eq!(paths(page()?), expected);
        // Keep one outstanding completion and a live watch across rejection.
        let live = runner.set.as_mut().ok_or_else(denied)?;
        live.waiting = 1;
        live.slots.first_mut().ok_or_else(denied)?.watcher =
            Some(Watcher::start(&me.join("Desktop"))?);
        send(
            &mut runner,
            Action::Configure(Edit::Exclude(top.join("missing"))),
        )?;
        assert_eq!(paths(page()?), expected);
        assert!(runner.info.scanning);
        let live = runner.set.as_mut().ok_or_else(denied)?;
        assert_eq!(live.waiting, 1);
        assert!(live.slots.first().is_some_and(|s| s.watcher.is_some()));
        live.waiting = 0;
        for bad in [
            top.join("missing"),
            me.clone(),
            PathBuf::from(r"\\invalid\never\share"),
            other,
        ] {
            for a in [
                Action::Configure(Edit::Add(bad.clone())),
                Action::Configure(Edit::Exclude(bad.clone())),
                Action::Folder(bad.clone()),
            ] {
                send(&mut runner, a)?;
                assert!(!token.load(Ordering::Acquire), "committed scan cancelled");
                assert_eq!(paths(page()?), expected);
                assert_eq!(runner.info.coverage.len(), count);
                assert_eq!(session::load_locations(&cache)?, Some(profile.clone()));
            }
        }
        runner.paused = true;
        send(
            &mut runner,
            Action::Configure(Edit::Exclude(top.join("absent"))),
        )?;
        assert!(runner.paused);
        assert_eq!(paths(page()?), expected);
        client.search("Documents");
        runner.update();
        let one = page()?;
        assert_eq!(one.hits.len(), 1);
        let hit = one.hits.first().ok_or_else(denied)?.clone();
        assert_eq!(hit.path, me.join("Documents/alpha Documents เอกสาร 文.txt"));
        send(
            &mut runner,
            Action::Open(hit.clone(), true, client.current()),
        )?;
        assert!(
            client
                .rx
                .try_iter()
                .any(|n| matches!(n, News::Copy(_,p) if Path::new(&p)==hit.path))
        );
        // A copy queued behind a fetch is invalid once a new query wins.
        assert!(client.send(Action::Open(hit.clone(), true, client.current())));
        client.search("unrelated");
        runner.update();
        let queued = commands.try_iter().flatten().next().ok_or_else(denied)?;
        runner.command(queued);
        assert!(!client.rx.try_iter().any(|n| matches!(n, News::Copy(..))));
        client.search("Documents");
        runner.update();
        assert_eq!(page()?.hits.len(), 1);
        fs::rename(me.join("Documents"), me.join("gone"))?;
        send(&mut runner, Action::Folder(top.join("bad")))?;
        assert!(page()?.hits.is_empty());
        assert!(!runner.set.as_ref().is_some_and(|s| s.authorize(&hit)));
        // A valid edit whose commit is uncertain must stop serving the old scope.
        use std::os::windows::fs::OpenOptionsExt;
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(cache.join("locations.v1"))?;
        assert!(runner.unchanged());
        send(
            &mut runner,
            Action::Configure(Edit::Exclude(me.join("Desktop"))),
        )?;
        assert!(runner.set.is_none() && runner.records.is_none());
        assert!(runner.info.error.contains("Unable to save"));
        drop(lock);
        send(&mut runner, Action::Refresh)?;
        assert!(runner.set.is_none());
        drop(runner);
        fs::remove_dir_all(top)?;
    }
    Ok(())
}
