//! No host window, clipboard access or profile access. Feed egui real input events.
use super::*;
use engine::Hit;
mod continuous;
fn hit() -> Hit {
    let name = format!("{} – รายงาน résumé.xlsx", "Long name ".repeat(18));
    Hit {
        path: PathBuf::from(r"C:\Example").join(&name),
        name,
        id: "record".into(),
        size: 12,
        spans: vec![[0, 4]],
        modified: None,
    }
}
fn frame(app: &mut App, ctx: &Context, scale: f32, theme: Theme, events: Vec<Event>) -> FullOutput {
    let mut input = RawInput {
        screen_rect: Some(rect(0., 0., 660., 520.)),
        system_theme: Some(theme),
        events,
        ..Default::default()
    };
    if let Some(view) = input.viewports.get_mut(&ViewportId::ROOT) {
        view.native_pixels_per_point = Some(scale);
    }
    let mut out = ctx.run_ui(input, |ui| {
        app.receive(ctx);
        app.keys(ctx);
        let p = Palette::new(ui.visuals().dark_mode, false);
        app.top_bar(ui, p, 660.);
        app.results(ui, rect(20., 168., 620., 280.), p);
    });
    // Headless test has no renderer. Discard pending atlas updates explicitly.
    out.textures_delta.clear();
    out
}
#[test]
fn loc_6_system_scale_and_ime() {
    for scale in [1., 1.5, 2.] {
        let ctx = Context::default();
        let (client, _requests, _reply) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        app.theme(&ctx, 0);
        app.page.hits.push(hit());
        let out = frame(&mut app, &ctx, scale, Theme::Light, vec![]);
        assert_eq!(out.pixels_per_point, scale);
        assert!(!out.shapes.is_empty());
        assert!(!ctx.global_style().visuals.dark_mode);
        frame(
            &mut app,
            &ctx,
            scale,
            Theme::Dark,
            vec![Event::Ime(ImeEvent::Preedit {
                text: "に".into(),
                active_range_chars: None,
            })],
        );
        assert!(ctx.global_style().visuals.dark_mode);
        frame(
            &mut app,
            &ctx,
            scale,
            Theme::Dark,
            vec![Event::Ime(ImeEvent::Commit("日本".into()))],
        );
        assert_eq!(app.q, "日本");
        app.theme(&ctx, 1);
        frame(&mut app, &ctx, scale, Theme::Dark, vec![]);
        assert!(!ctx.global_style().visuals.dark_mode);
    }
}
#[test]
fn srch_5_latest_query_and_copy_payload() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    let (client, requests, reply) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    app.q = "before".into();
    app.search();
    let old = app.client.current();
    for n in 0..50 {
        app.q = n.to_string();
        app.search();
    }
    let now = app.client.current();
    let page = Page {
        hits: vec![hit()],
        status: "current".into(),
        ..Default::default()
    };
    reply.send(News::View(now, page))?;
    reply.send(News::View(old, Page::default()))?;
    app.receive(&ctx);
    assert_eq!(app.status, "current");
    assert_eq!(app.q, "49");
    while requests.try_recv().is_ok() {}
    let event = Event::Key {
        key: Key::C,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL | Modifiers::SHIFT,
    };
    frame(&mut app, &ctx, 1., Theme::Light, vec![event]);
    let Some(Action::Open(row, true, _)) = requests.try_recv()? else {
        return Err("copy action missing".into());
    };
    assert_eq!(engine::copy_path(&row), hit().path.display().to_string());
    Ok(())
}
#[test]
fn loc_6_contrast() {
    fn luminance(c: Color32) -> f32 {
        let linear = |v: u8| {
            let v = f32::from(v) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }
    fn ratio(a: Color32, b: Color32) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
    for dark in [false, true] {
        let p = Palette::new(dark, false);
        for bg in [p.panel, p.bg, p.selected] {
            for fg in [p.ink, p.muted, p.error] {
                assert!(ratio(fg, bg) >= 4.5);
            }
            assert!(ratio(p.focus, bg) >= 4.5);
            assert!(ratio(p.blue, bg) >= 3.);
        }
        assert!(ratio(p.edge, p.panel) >= 3.);
        assert!(ratio(p.on_blue, p.blue) >= 4.5);
        assert!(ratio(p.mark, p.match_ink) >= 4.5);
        assert!(ratio(p.ready, p.bg) >= 3.);
        assert!(ratio(p.focus, p.selected) >= 3.);
        for file in ["a.pdf", "b.doc", "c.ppt", "d.xlsx", "e.jpg", "f.zip", "g"] {
            let (_, _, tint) = draw::file_type(std::path::Path::new(file));
            assert!(ratio(Color32::WHITE, tint) >= 4.5);
        }
    }
}
#[test]
fn r1_srch_2_enter_tracks_selection_across_navigation_and_refresh()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    let (client, requests, replies) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    let item = |name: &str| Hit {
        name: name.into(),
        path: PathBuf::from(name),
        id: name.into(),
        ..hit()
    };
    app.page.hits = ["Annual", "Board", "Forecast", "Draft", "Notes"]
        .map(item)
        .to_vec();
    let tick = |app: &mut App, key: Option<Key>| {
        let events = key
            .into_iter()
            .flat_map(|key| {
                [true, false].map(|pressed| Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                })
            })
            .collect();
        frame(app, &ctx, 1., Theme::Light, events);
        frame(app, &ctx, 1., Theme::Light, vec![]);
    };
    tick(&mut app, None);
    for key in [Key::ArrowDown, Key::ArrowDown] {
        tick(&mut app, Some(key));
    }
    assert_eq!(app.selected, Some(2));
    let mut refreshed = app.page.clone();
    refreshed.hits.insert(0, item("A"));
    replies.send(News::View(app.client.current(), refreshed))?;
    tick(&mut app, None);
    assert_eq!(app.selected, Some(3));
    tick(&mut app, Some(Key::Enter));
    let Some(Action::Open(target, false, _)) = requests.try_recv()? else {
        return Err("missing reveal".into());
    };
    assert_eq!(target.name, "Forecast");
    assert!(requests.try_recv().is_err());
    Ok(())
}

fn fixture_hit(name: &str) -> Hit {
    Hit {
        path: PathBuf::from("Work").join(name),
        name: name.rsplit('\\').next().unwrap_or_default().into(),
        id: name.into(),
        ..hit()
    }
}
fn pointer_click(app: &mut App, ctx: &Context, row: f32) {
    let pos = pos2(115., 173. + (row + 0.5) * ROW);
    frame(app, ctx, 1., Theme::Light, vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            1.,
            Theme::Light,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }],
        );
    }
}

#[test]
fn s1_only_same_file_double_click_reveals() -> Result<(), Box<dyn std::error::Error>> {
    let mut failures = Vec::new();
    for case in [
        "steady",
        "insert",
        "unchanged",
        "replacement",
        "deleted",
        "same-name",
        "missing",
        "query",
        "scope",
        "alias",
        "ambiguous",
    ] {
        let ctx = Context::default();
        let (client, requests, replies) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        let name = if case == "same-name" {
            r"East\Legal\Contract.docx"
        } else {
            "Forecast"
        };
        app.page.hits = ["Annual", "Board", name, "Draft"].map(fixture_hit).to_vec();
        if case == "missing" {
            app.page.hits.get_mut(2).ok_or("fixture")?.id.clear();
        }
        let idle = |app: &mut App| {
            frame(app, &ctx, 1., Theme::Light, vec![]);
        };
        idle(&mut app);
        pointer_click(&mut app, &ctx, 2.);
        assert_eq!(app.selected, Some(2));
        assert!(requests.try_recv().is_err());
        let mut view = app.page.clone();
        match case {
            "insert" => view.hits.insert(0, fixture_hit("A")),
            "deleted" => {
                view.hits.remove(2);
            }
            "replacement" => view.hits.get_mut(2).ok_or("fixture")?.id = "new".into(),
            "same-name" => {
                *view.hits.get_mut(2).ok_or("fixture")? = fixture_hit(r"West\Legal\Contract.docx")
            }
            "alias" => {
                view.hits.get_mut(2).ok_or("fixture")?.path = PathBuf::from(r"Work\Other\Forecast")
            }
            "ambiguous" => view.hits.push(Hit {
                id: "other".into(),
                ..fixture_hit(name)
            }),
            "query" => {
                app.q = "new".into();
                app.search();
            }
            "scope" => replies.send(News::Scope("Other".into()))?,
            _ => {}
        }
        replies.send(News::View(app.client.current(), view))?;
        idle(&mut app);
        idle(&mut app);
        pointer_click(&mut app, &ctx, 2.);
        for _ in 0..24 {
            idle(&mut app);
        }
        let opened: Vec<_> = requests
            .try_iter()
            .filter_map(|a| match a {
                Some(Action::Open(h, copy, _)) => Some((h.path, h.id, copy)),
                _ => None,
            })
            .collect();
        println!("{case} first={name} opened={opened:?}");
        let expected = if matches!(case, "steady" | "unchanged") {
            vec![(fixture_hit(name).path, name.to_owned(), false)]
        } else {
            vec![]
        };
        if opened != expected {
            failures.push(case);
        }
        if case == "insert" {
            pointer_click(&mut app, &ctx, 2.);
            pointer_click(&mut app, &ctx, 2.);
            let Some(Some(Action::Open(target, false, _))) = requests.try_iter().next() else {
                return Err("fresh double click missing".into());
            };
            assert_eq!(target.path, fixture_hit("Board").path);
            assert!(requests.try_recv().is_err());
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}

#[test]
fn s2_missing_result_blocks_actions_until_reselection() -> Result<(), Box<dyn std::error::Error>> {
    for case in [
        "removed",
        "replaced",
        "empty",
        "ambiguous rename",
        "missing id",
        "lost alias",
        "scope reset",
    ] {
        let ctx = Context::default();
        let (client, requests, replies) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        let mut initial = Page {
            hits: ["Annual", "Board", "Forecast", "Draft"]
                .map(fixture_hit)
                .to_vec(),
            ..Page::default()
        };
        if case == "missing id" {
            initial.hits.get_mut(2).ok_or("fixture")?.id.clear();
        }
        if case == "lost alias" {
            initial.hits.get_mut(1).ok_or("fixture")?.id = "Forecast".into();
        }
        let tick = |app: &mut App, key: Option<Key>| {
            let events = key
                .into_iter()
                .flat_map(|key| {
                    [true, false].map(|pressed| Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    })
                })
                .collect();
            frame(app, &ctx, 1., Theme::Light, events);
            frame(app, &ctx, 1., Theme::Light, vec![]);
        };
        app.page = initial.clone();
        tick(&mut app, None);
        pointer_click(&mut app, &ctx, 2.);
        let mut view = initial.clone();
        view.hits.remove(2);
        match case {
            "replaced" => view.hits.insert(
                2,
                Hit {
                    id: "new".into(),
                    ..fixture_hit("Forecast")
                },
            ),
            "empty" => view.hits.clear(),
            "ambiguous rename" => {
                for name in ["West", "East"] {
                    view.hits.push(Hit {
                        id: "Forecast".into(),
                        ..fixture_hit(name)
                    });
                }
            }
            _ => {}
        }
        if case == "scope reset" {
            replies.send(News::Scope(app.root.clone()))?;
        }
        for page in [view, Page::default(), initial.clone()] {
            replies.send(News::View(app.client.current(), page))?;
            tick(&mut app, Some(Key::Enter));
            tick(&mut app, Some(Key::Enter));
            assert_eq!(app.selected, None);
            app.open(false);
            app.open(true);
            let actions: Vec<_> = requests
                .try_iter()
                .filter_map(|a| match a {
                    Some(Action::Open(h, copy, _)) => Some((h.name, copy)),
                    _ => None,
                })
                .collect();
            assert!(actions.is_empty(), "{case} unexpected actions {actions:?}");
        }
        if case == "empty" {
            pointer_click(&mut app, &ctx, 1.);
        } else {
            tick(&mut app, Some(Key::ArrowDown));
        }
        tick(&mut app, Some(Key::Enter));
        let Some(Action::Open(hit, false, _)) = requests.try_recv()? else {
            return Err("reselection missing".into());
        };
        assert_eq!(
            hit.path,
            fixture_hit(if case == "empty" { "Board" } else { "Annual" }).path
        );
        assert!(requests.try_recv().is_err());
    }
    Ok(())
}

fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}
fn setup() -> (
    App,
    Context,
    Receiver<Option<Action>>,
    std::sync::mpsc::SyncSender<News>,
) {
    let ctx = Context::default();
    let (client, requests, replies) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    app.root = PathBuf::from("Work");
    app.location = "Work".into();
    app.page.hits = ["Annual", "Board", "Forecast", "Draft"]
        .map(fixture_hit)
        .to_vec();
    frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    (app, ctx, requests, replies)
}
#[test]
fn ui_1_r4_pending_keeps_only_inert_valid_rows() -> Result<(), Box<dyn std::error::Error>> {
    let (mut app, ctx, requests, replies) = setup();
    app.q = "fin".into();
    app.search();
    assert_eq!(app.page.hits.len(), 4);
    assert!(app.selected_hit().is_none());
    let old = app.client.current();
    app.q = "fin rep".into();
    app.search();
    replies.send(News::View(old, Page::default()))?;
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![
            press(Key::ArrowDown, Modifiers::NONE),
            press(Key::Enter, Modifiers::NONE),
        ],
    );
    for _ in 0..2 {
        pointer_click(&mut app, &ctx, 1.);
    }
    app.open(true);
    assert_eq!(app.page.hits.len(), 4);
    assert!(requests.try_iter().flatten().next().is_none());
    app.q = "content:secret".into();
    app.search();
    assert!(app.page.hits.is_empty());
    Ok(())
}
#[test]
fn ui_1_r5_reject_preserves_folder_editor() -> Result<(), Box<dyn std::error::Error>> {
    let (mut app, ctx, _requests, replies) = setup();
    app.location = "Rejected".into();
    app.choose("Rejected".into());
    replies.send(News::Scope(PathBuf::new()))?;
    replies.send(News::State("CACHE_INSIDE_SCOPE".into()))?;
    app.receive(&ctx);
    assert_eq!(app.location, "Rejected");
    assert!(app.selected_hit().is_none());
    Ok(())
}
#[test]
fn ui_1_r7_tab_from_folder_reaches_picker_then_rescan() {
    let (mut app, ctx, _requests, _replies) = setup();
    let mut tick = |event| {
        frame(&mut app, &ctx, 1., Theme::Light, vec![event]);
        frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    };
    tick(press(Key::L, Modifiers::CTRL));
    assert!(ctx.memory(|m| m.has_focus(Id::unique("scope"))));
    tick(press(Key::Tab, Modifiers::NONE));
    assert!(ctx.memory(|m| m.has_focus(Id::unique("Choose folder"))));
    tick(press(Key::Tab, Modifiers::NONE));
    assert!(ctx.memory(|m| m.has_focus(Id::unique("Rescan"))));
    tick(press(Key::Tab, Modifiers::NONE));
    assert!(ctx.memory(|m| m.has_focus(Id::unique("Settings"))));
    tick(press(Key::Tab, Modifiers::NONE));
    assert!(ctx.memory(|m| m.has_focus(Id::unique("search"))));
    tick(press(Key::Tab, Modifiers::SHIFT));
    assert!(ctx.memory(|m| m.has_focus(Id::unique("Settings"))));
}
#[test]
fn ui_2_s3_batch_arrows_keep_order_and_enter() -> Result<(), Box<dyn std::error::Error>> {
    let (mut app, ctx, requests, _replies) = setup();
    let events = [
        Key::ArrowUp,
        Key::ArrowDown,
        Key::ArrowDown,
        Key::ArrowDown,
        Key::ArrowUp,
        Key::Enter,
    ]
    .map(|k| press(k, Modifiers::NONE));
    frame(&mut app, &ctx, 1., Theme::Light, events.into());
    assert_eq!(app.selected, Some(2));
    let Some(Action::Open(target, false, _)) = requests.try_recv()? else {
        return Err("missing open".into());
    };
    assert_eq!(target.name, "Forecast");
    assert!(requests.try_recv().is_err());
    Ok(())
}
#[test]
fn ui_2_s4_rename_moves_row_focus_only() -> Result<(), Box<dyn std::error::Error>> {
    let (mut app, ctx, _requests, replies) = setup();
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![press(Key::ArrowDown, Modifiers::NONE)],
    );
    let old = ctx.memory(|m| m.focused()).ok_or("no old focus")?;
    let mut renamed = app.page.clone();
    let item = renamed.hits.get_mut(1).ok_or("fixture")?;
    item.path = "Work/ZZ".into();
    item.name = "ZZ".into();
    renamed.hits.swap(1, 3);
    replies.send(News::View(0, renamed))?;
    for _ in 0..3 {
        frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    }
    let new = ctx.memory(|m| m.focused()).ok_or("no renamed focus")?;
    assert_ne!(old, new);
    assert_eq!(app.selected, Some(3));
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![press(Key::F, Modifiers::CTRL)],
    );
    let mut second = app.page.clone();
    second.hits.get_mut(3).ok_or("fixture")?.path = "Work/New".into();
    replies.send(News::View(0, second))?;
    frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    assert!(ctx.memory(|m| m.has_focus(Id::unique("search"))));
    Ok(())
}
#[test]
fn ui_2_pointer_coalesces_until_exit_or_first_deadline() -> Result<(), Box<dyn std::error::Error>> {
    for case in [
        "idle", "exit", "deadline", "denied", "removal", "scope", "query",
    ] {
        let (mut app, ctx, _requests, replies) = setup();
        let initial = app.page.clone();
        let mut next = initial.clone();
        let moving = |app: &mut App, x| {
            frame(
                app,
                &ctx,
                1.,
                Theme::Light,
                vec![Event::PointerMoved(pos2(x, 215.))],
            );
        };
        moving(&mut app, 90.);
        for i in 1..=2 {
            next.hits.insert(0, fixture_hit(&format!("A{i}")));
            replies.send(News::View(0, next.clone()))?;
            moving(&mut app, 90. + i as f32);
            assert_eq!(app.page.hits.len(), 4);
        }
        match case {
            "idle" => {
                frame(&mut app, &ctx, 1., Theme::Light, vec![]);
                // 015 F12: stopping over results preserves the remaining hold.
                assert_eq!(app.page.hits.len(), 4);
                for _ in 0..8 {
                    frame(&mut app, &ctx, 1., Theme::Light, vec![]);
                }
            }
            "exit" => moving(&mut app, 5.),
            "deadline" => {
                for i in 0..10 {
                    moving(&mut app, 100. + i as f32);
                }
            }
            "removal" => {
                next.hits.pop();
                replies.send(News::View(0, next))?;
                moving(&mut app, 94.);
                assert_eq!(app.page.hits.len(), 5);
                continue;
            }
            _ => {
                match case {
                    "query" => {
                        app.q = "x".into();
                        app.search();
                    }
                    "scope" => app.choose("New".into()),
                    _ => replies.send(News::State(
                        "Stale or inaccessible result. Rescan to refresh.".into(),
                    ))?,
                }
                moving(&mut app, 93.);
                assert!(app.selected_hit().is_none());
                if case != "query" {
                    assert!(app.page.hits.is_empty());
                }
                continue;
            }
        }
        assert_eq!(app.page.hits.first().map(|h| h.name.as_str()), Some("A2"));
    }
    Ok(())
}

#[test]
fn ui_2_n1_replaced_path_needs_deliberate_new_selection() -> Result<(), Box<dyn std::error::Error>>
{
    let (mut app, ctx, requests, replies) = setup();
    let mut next = app.page.clone();
    next.hits.first_mut().ok_or("fixture")?.id = "new".into();
    replies.send(News::View(0, next))?;
    frame(&mut app, &ctx, 1., Theme::Light, order::stroke("Enter"));
    assert_eq!(
        app.loss_message(),
        "This file was replaced. Select it again."
    );
    assert!(app.selected_hit().is_none());
    app.open(true);
    assert!(requests.try_recv().is_err());
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![press(Key::ArrowDown, Modifiers::NONE)],
    );
    frame(&mut app, &ctx, 1., Theme::Light, order::stroke("Enter"));
    let Some(Action::Open(target, false, _)) = requests.try_recv()? else {
        return Err("missing reveal".into());
    };
    assert_eq!(target.id, "new");
    Ok(())
}
#[test]
fn ui_2_s1_refresh_immediately_before_or_after_pair() -> Result<(), Box<dyn std::error::Error>> {
    for before in [true, false] {
        let (mut app, ctx, requests, replies) = setup();
        let mut next = app.page.clone();
        next.hits.insert(0, fixture_hit("A"));
        if before {
            replies.send(News::View(0, next.clone()))?;
            frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        }
        pointer_click(&mut app, &ctx, 2.);
        pointer_click(&mut app, &ctx, 2.);
        if !before {
            replies.send(News::View(0, next))?;
            frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        }
        let Some(Action::Open(target, false, _)) = requests.try_recv()? else {
            return Err("no double click".into());
        };
        assert_eq!(target.name, if before { "Board" } else { "Forecast" });
        assert_eq!(app.selected_hit().map(|h| &h.id), Some(&target.id));
        assert!(requests.try_recv().is_err());
    }
    Ok(())
}
#[test]
fn ui_3_scale_keyboard_and_calendar() -> Result<(), Box<dyn std::error::Error>> {
    use std::time::{Duration, UNIX_EPOCH};
    for (delta, expected) in [
        (-1, "Dec 31, 1969  23:59 UTC"),
        (0, "Jan 1, 1970  00:00 UTC"),
        (951782400, "Feb 29, 2000  00:00 UTC"),
        (4107542400_i64, "Mar 1, 2100  00:00 UTC"),
    ] {
        let d = Duration::from_secs(delta.unsigned_abs());
        assert_eq!(
            draw::utc(Some(if delta < 0 {
                UNIX_EPOCH - d
            } else {
                UNIX_EPOCH + d
            })),
            expected
        );
    }
    for scale in [1., 1.25, 1.5, 2.] {
        for (w, h) in [(1280., 800.), (800., 600.), (620., 432.)] {
            for dark in [false, true] {
                let ctx = Context::default();
                let (client, requests, _replies) = Client::isolated();
                let mut app = App::from_client(&ctx, client);
                app.root = "Work".into();
                app.page.hits = (0..64)
                    .map(|i| fixture_hit(&format!("รายงาน\\文件\\{}{}年.xlsx", "長".repeat(80), i)))
                    .collect();
                let tick = |app: &mut App, events| {
                    let mut raw = RawInput {
                        screen_rect: Some(rect(0., 0., w, h)),
                        events,
                        ..Default::default()
                    };
                    if let Some(v) = raw.viewports.get_mut(&ViewportId::ROOT) {
                        v.native_pixels_per_point = Some(scale);
                    }
                    let mut render = ctx.run_ui(raw, |ui| {
                        app.receive(&ctx);
                        app.keys(&ctx);
                        app.screen(ui, Palette::new(dark, false));
                        assert!(ui.max_rect().right() <= w + 1.);
                        assert!(app.list_rect.height() > 100.);
                        let name = draw::shortened(ui, &hit().name, 16., 232.);
                        assert!(name.ends_with(".xlsx") && name.contains('…'));
                    });
                    render.textures_delta.clear();
                    assert_eq!(render.pixels_per_point, scale);
                };
                tick(&mut app, vec![]);
                assert!(ctx.memory(|m| m.has_focus(Id::unique("search"))));
                tick(&mut app, vec![press(Key::PageDown, Modifiers::NONE)]);
                tick(&mut app, vec![press(Key::PageDown, Modifiers::NONE)]);
                let scrolled = app.top;
                assert!(scrolled > 0.);
                let selected = app.selected;
                app.theme(&ctx, if dark { 1 } else { 2 });
                tick(&mut app, vec![]);
                assert_eq!(app.selected, selected);
                assert!((app.top - scrolled).abs() < 1.);
                tick(&mut app, vec![press(Key::PageUp, Modifiers::NONE)]);
                assert!(app.selected < selected);
                tick(&mut app, vec![press(Key::F5, Modifiers::NONE)]);
                assert!(matches!(requests.try_recv()?, Some(Action::Refresh)));
                tick(&mut app, vec![press(Key::F, Modifiers::CTRL)]);
                tick(
                    &mut app,
                    vec![Event::Ime(ImeEvent::Commit("รายงาน文件".into()))],
                );
                assert_eq!(app.q, "รายงาน文件");
                tick(&mut app, vec![press(Key::Escape, Modifiers::NONE)]);
                assert!(app.q.is_empty());
            }
        }
    }
    Ok(())
}
mod keyboard;
mod layout;
mod order;
#[test]
fn ui_1_idx_2_fresh_profile_offers_customization_without_browsing() {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let (client, requests, _replies) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    let mut found = false;
    for _ in 0..3 {
        let out = frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        if let Some(tree) = out.platform_output.accesskit_update {
            found |= tree
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Customize") || n.value() == Some("Customize"));
        }
    }
    assert!(requests.try_iter().next().is_none());
    assert!(found, "no Customize action on first run");
}
mod hybrid;
