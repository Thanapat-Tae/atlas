use super::*;
use atlas::locations::{Grant, Mode};
use engine::{Edit, Overview};

fn common() -> Grant {
    Grant {
        path: r"C:\Synthetic\Documents".into(),
        id: "vol-1".into(),
        origin: "Documents".into(),
        enabled: true,
    }
}
#[test]
fn ui_5_ui_1_idx_2_session_preserves_query_without_early_action()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let (client, rx, reply) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    let data = new_profile();
    reply.send(News::Locations(Box::new(data)))?;
    frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![Event::Text("รายงาน 合同".into())],
    );
    assert!(matches!(
        rx.try_iter().flatten().collect::<Vec<_>>().as_slice(),
        [Action::StartSession]
    ));
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![press(Key::Enter, Modifiers::NONE)],
    );
    let actions = rx.try_iter().flatten().collect::<Vec<_>>();
    assert!(actions.is_empty());
    assert_eq!(app.q, "รายงาน 合同");
    assert!(app.selected_hit().is_none());
    Ok(())
}
#[test]
fn ui_5_first_frame_typing() {
    let ctx = Context::default();
    let (client, _, _) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![Event::Text("z".into())],
    );
    assert_eq!(app.q, "z");
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![Event::Text("e".into())],
    );
    assert_eq!(app.q, "ze");
}
fn new_profile() -> Overview {
    let mut data = Overview {
        fresh: true,
        ..Default::default()
    };
    data.catalog.common.push(common());
    data
}
fn accessible_edit(text: &str) -> Event {
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        target_tree: accesskit::TreeId::ROOT,
        target_node: Id::unique("search").accesskit_id(),
        action: accesskit::Action::SetValue,
        data: Some(accesskit::ActionData::Value(text.into())),
    })
}
#[test]
fn ui_5_delayed_discovery_requires_a_live_edit() -> Result<(), Box<dyn std::error::Error>> {
    for case in [
        "latest", "blank", "clear", "escape", "folder", "mode", "restored", "paused", "empty",
        "saved", "damaged", "inactive",
    ] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let (client, rx, reply) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        let tick = |app: &mut App, events| frame(app, &ctx, 1., Theme::Dark, events);
        tick(&mut app, vec![]);
        assert!(ctx.memory(|m| m.has_focus(Id::unique("search"))));
        if case == "restored" {
            app.q = "restored".into();
            app.search();
        } else if case == "blank" {
            tick(&mut app, vec![Event::Paste("   ".into())]);
        } else {
            tick(&mut app, vec![Event::Text("a".into())]);
            tick(&mut app, vec![Event::Paste("b".into())]);
            tick(&mut app, vec![accessible_edit("ล่าสุด 合同")]);
            assert_eq!(app.q, "ล่าสุด 合同");
        }
        assert!(rx.try_iter().flatten().next().is_none());
        let mut data = new_profile();
        match case {
            "escape" => {
                tick(&mut app, vec![press(Key::Escape, Modifiers::NONE)]);
            }
            "clear" => {
                tick(&mut app, vec![accessible_edit("")]);
            }
            "folder" => {
                tick(&mut app, vec![press(Key::L, Modifiers::CTRL)]);
            }
            "mode" => app.configure(Edit::Mode(Mode::Custom)),
            "paused" => app.paused = true,
            "saved" => {
                data.saved = true;
                data.fresh = false;
            }
            "damaged" => {
                data.recovery = true;
                data.saved = true;
                data.fresh = false;
            }
            "inactive" => data.fresh = false,
            "empty" => data.catalog.common.clear(),
            _ => {}
        }
        reply.send(News::Locations(Box::new(data)))?;
        tick(&mut app, vec![]);
        tick(&mut app, vec![press(Key::Enter, Modifiers::NONE)]);
        let actions = rx.try_iter().flatten().collect::<Vec<_>>();
        match case {
            "latest" => {
                assert!(matches!(actions.as_slice(), [Action::StartSession]));
                assert_eq!(app.q, "ล่าสุด 合同");
            }
            "mode" => assert!(matches!(
                actions.as_slice(),
                [Action::Configure(Edit::Mode(Mode::Custom))]
            )),
            _ => assert!(actions.is_empty(), "{case}"),
        }
    }
    Ok(())
}
#[test]
fn ui_5_paste_and_accessible_edits_never_accept_or_reveal() -> Result<(), Box<dyn std::error::Error>>
{
    for edit in [
        Event::Text("z".into()),
        Event::Paste("z".into()),
        accessible_edit("z"),
    ] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let (client, rx, reply) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        reply.send(News::Locations(Box::new(new_profile())))?;
        frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        frame(
            &mut app,
            &ctx,
            1.,
            Theme::Light,
            vec![edit, press(Key::Enter, Modifiers::NONE)],
        );
        frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        assert_eq!(app.q, "z");
        assert!(matches!(
            rx.try_iter().flatten().collect::<Vec<_>>().as_slice(),
            [Action::StartSession]
        ));
    }
    Ok(())
}
#[test]
fn ui_2_srch_5_scope_between_clicks_and_late_page() -> Result<(), Box<dyn std::error::Error>> {
    let (mut app, ctx, rx, tx) = setup();
    pointer_click(&mut app, &ctx, 0.);
    let rev = app.client.current();
    let old = app.page.clone();
    app.configure(Edit::Mode(Mode::Custom));
    assert!(app.first_click.is_none() && app.pressed_row.is_none());
    tx.send(News::View(rev, old.clone()))?;
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Dark,
        vec![press(Key::Enter, Modifiers::NONE)],
    );
    assert!(app.page.hits.is_empty());
    assert!(
        rx.try_iter()
            .flatten()
            .all(|a| !matches!(a, Action::Open(..)))
    );
    app.locations.changing = false;
    app.q = "Board".into();
    app.search();
    let rev = app.client.current();
    app.configure(Edit::Mode(Mode::Everywhere));
    tx.send(News::View(rev, old))?;
    tx.send(News::Copy(rev, "must not copy".into()))?;
    let out = frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    assert!(app.page.hits.is_empty() && app.deferred.is_none());
    assert!(out.platform_output.commands.is_empty());
    assert_eq!(app.q, "Board");
    Ok(())
}
#[test]
fn ui_3_ui_4_keyboard_and_shortcut_do_not_escape_location_dialog() {
    let (mut app, ctx, rx, _reply) = setup();
    app.q = "keep".into();
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Light,
        vec![press(Key::K, Modifiers::CTRL)],
    );
    assert!(app.locations.open);
    app.summon(&ctx, true);
    app.open(true);
    assert!(app.locations.open);
    assert!(rx.try_iter().flatten().next().is_none());
    assert_eq!(app.q, "keep");
}
#[test]
fn ui_2_no_consent_when_empty_or_user_saved_empty() {
    let ctx = Context::default();
    let (client, rx, _reply) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    for saved in [false, true] {
        app.locations.info.saved = saved;
        if saved {
            app.locations.info.catalog.common.push(common());
        }
        assert!(!app.common_start());
        frame(
            &mut app,
            &ctx,
            1.,
            Theme::Light,
            vec![press(Key::Enter, Modifiers::NONE)],
        );
    }
    assert!(rx.try_iter().flatten().next().is_none())
}

#[test]
fn ui_2_scope_exact_selection_or_none() -> Result<(), Box<dyn std::error::Error>> {
    for survives in [true, false] {
        let (mut app, ctx, _rx, tx) = setup();
        app.selected = Some(1);
        let mut page = app.page.clone();
        app.configure(Edit::Mode(Mode::Everywhere));
        page.hits.swap(1, 2);
        if !survives {
            page.hits.remove(2);
        }
        tx.send(News::Scope(PathBuf::from("Changed")))?;
        tx.send(News::Locations(Box::default()))?;
        tx.send(News::View(app.client.current(), page))?;
        frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        assert_eq!(
            app.selected_hit().map(|h| h.name.as_str()),
            survives.then_some("Board")
        );
    }
    Ok(())
}
