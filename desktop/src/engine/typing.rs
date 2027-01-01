//! Synthetic profile, real editor and worker, no shell actions or host discovery.
use super::*;
use crate::App;
use egui::{Context, Event};
use std::fs;

pub(super) fn frame(app: &mut App, ctx: &Context, events: Vec<Event>) {
    let input = egui::RawInput {
        screen_rect: Some(crate::rect(0., 0., 980., 640.)),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        app.receive(ctx);
        app.keys(ctx);
        app.present(ui, crate::Palette::new(false, false), false);
    });
    // This frame has no renderer.
    out.textures_delta.clear();
}

#[test]
fn ui_5_bg_3_first_character_session() -> io::Result<()> {
    for theme in [false, true] {
        let top = std::env::temp_dir().join(format!("atlas-type-{theme}-{}", std::process::id()));
        fs::create_dir(&top)?;
        let me = top.join("Users/Tester");
        let cache = me.join("AtlasAlpha-v1");
        fs::create_dir_all(&cache)?;
        let docs = me.join("Documents");
        fs::create_dir(&docs)?;
        let expected = docs.join("zebra เอกสาร 合同.txt");
        fs::write(&expected, [])?;
        let ctx = Context::default();
        ctx.enable_accesskit();
        let (client, commands, reply) = Client::isolated();
        let core = Core {
            ctx: ctx.clone(),
            reply: reply.into(),
            query: client.query.clone(),
            rev: client.revision.clone(),
            pending: client.pending.clone(),
            notified: client.notified.clone(),
        };
        let (tx, rx) = mpsc::sync_channel(2);
        let mut runner = Runner {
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
        let mut app = App::from_client(&ctx, client);
        runner.restore();
        let policy = runner.policy.as_ref().ok_or_else(denied)?;
        runner.info.catalog = policy.catalog([("Documents", docs)], vec![]);
        runner.announce();
        let pump = |app: &mut App, runner: &mut Runner<'_>| {
            for a in commands.try_iter() {
                match a {
                    Some(Action::Open(..) | Action::Folder(_) | Action::Configure(_)) => {
                        panic!("unrequested file or location action")
                    }
                    Some(a) => runner.command(a),
                    None => core.notified.store(false, Ordering::Release),
                }
            }
            runner.update();
            frame(app, &ctx, vec![]);
        };
        frame(&mut app, &ctx, vec![]);
        pump(&mut app, &mut runner);
        assert_eq!(runner.scans, 0);
        if theme {
            runner.command(Action::Preference(2));
        }
        frame(&mut app, &ctx, vec![Event::Text("z".into())]);
        assert_eq!(app.q, "z");
        pump(&mut app, &mut runner);
        assert_eq!(runner.scans, 1, "typing must start a session search");
        let end = Instant::now() + Duration::from_secs(10);
        while app.page.hits.is_empty() && Instant::now() < end {
            pump(&mut app, &mut runner);
            std::thread::yield_now();
        }
        assert_eq!(app.page.hits.len(), 1);
        assert_eq!(app.page.hits.first().ok_or_else(denied)?.path, expected);
        frame(&mut app, &ctx, vec![Event::Text("eb".into())]);
        pump(&mut app, &mut runner);
        assert_eq!(runner.scans, 1);
        assert_eq!(app.page.hits.first().ok_or_else(denied)?.path, expected);
        assert!(!runner.info.saved);
        if theme {
            assert_eq!(session::preference(&cache)?, 2);
            assert_eq!(fs::read_dir(&cache)?.count(), 1);
        } else {
            assert!(fs::read_dir(&cache)?.next().is_none());
        }
        assert!(runner.info.profile.locations.is_empty());
        let roots = runner.info.catalog.common.clone();
        app.configure(Edit::Common(roots.clone()));
        let command = commands.try_iter().flatten().next().ok_or_else(denied)?;
        assert!(matches!(command, Action::Configure(Edit::Common(_))));
        runner.command(command);
        assert!(runner.info.saved && runner.info.session.is_empty());
        let saved = session::load_locations(&cache)?.ok_or_else(denied)?;
        assert_eq!(saved.locations, roots);
        assert_eq!(app.q, "zeb");
        drop(runner);
        fs::remove_dir_all(top)?;
    }
    Ok(())
}
