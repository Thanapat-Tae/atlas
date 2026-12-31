use super::*;
#[path = "refresh.rs"]
mod refresh;
fn chunk(generation: u64, start: usize, total: usize) -> Page {
    let end = (start + 200).min(total);
    Page {
        hits: (start..end)
            .map(|n| {
                let name = format!("รายงาน 合同 {n:05}.txt");
                Hit {
                    path: PathBuf::from(r"C:\Synthetic").join(&name),
                    name,
                    id: n.to_string(),
                    ..hit()
                }
            })
            .collect(),
        batch: Some(engine::Batch {
            generation,
            start,
            shown: end,
            more: end < total,
            continuation: start != 0,
        }),
        ..Default::default()
    }
}
#[test]
fn ui_1_ui_2_keyboard_crosses_the_loaded_boundary() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let (client, rx, reply) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    app.root = r"C:\Synthetic".into();
    app.publish(&ctx, chunk(1, 0, 401));
    app.selected = Some(199);
    app.ensure_visible();
    frame(
        &mut app,
        &ctx,
        1.,
        Theme::Dark,
        vec![press(Key::ArrowDown, Modifiers::NONE)],
    );
    assert!(matches!(
        rx.try_recv()?,
        Some(Action::Fetch {
            generation: 1,
            offset: 200,
            ..
        })
    ));
    app.open(true);
    assert!(rx.try_recv().is_err());
    reply.send(News::View(0, chunk(1, 200, 401)))?;
    frame(&mut app, &ctx, 1., Theme::Dark, vec![]);
    assert_eq!(app.selected, Some(200));
    assert_eq!(app.focused_row(&ctx), Some(200));
    app.open(true);
    assert!(matches!(rx.try_recv()?,Some(Action::Open(h, true, _)) if h.id=="200"));
    for key in [Key::ArrowUp, Key::PageDown, Key::PageUp] {
        frame(
            &mut app,
            &ctx,
            1.,
            Theme::Light,
            vec![press(key, Modifiers::NONE)],
        );
        assert_eq!(app.focused_row(&ctx), app.selected);
        assert_eq!(app.selected.is_some_and(|i| i >= 200), key == Key::PageDown);
    }
    Ok(())
}

#[test]
fn ui_1_srch_5_reverse_scroll_eviction_retry_and_stale_views()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    let (client, rx, reply) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    app.root = r"C:\Synthetic".into();
    app.publish(&ctx, chunk(1, 0, 801));
    app.selected = Some(5);
    for start in [200, 400, 600, 800] {
        app.scroll = Some((start - 4) as f32 * ROW);
        frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        assert!(matches!(rx.try_recv()?,Some(Action::Fetch{offset,..}) if offset==start));
        reply.send(News::View(0, chunk(1, start, 801)))?;
        frame(&mut app, &ctx, 1., Theme::Light, vec![]);
        assert!(app.page.hits.len() <= 600);
        assert_eq!(app.selected_hit().map(|h| h.id.as_str()), Some("5"));
    }
    assert_eq!(app.paging.base, 400);
    assert!(!app.more());
    app.scroll = Some(399. * ROW);
    frame(&mut app, &ctx, 1., Theme::Dark, vec![]);
    assert!(matches!(
        rx.try_recv()?,
        Some(Action::Fetch { offset: 399, .. })
    ));
    let mut back = chunk(1, 200, 801);
    if let Some(b) = &mut back.batch {
        b.shown = 801;
        b.more = false;
    }
    reply.send(News::View(0, back))?;
    frame(&mut app, &ctx, 1., Theme::Dark, vec![]);
    assert_eq!(app.loaded(399).map(|h| h.id.as_str()), Some("399"));
    // The reverse lead now includes the next interval. A direct action
    // must interrupt this work even if the selection is pinned.
    let Some(Action::Fetch {
        offset: 199,
        cancel,
        ..
    }) = rx.try_recv()?
    else {
        return Err("expected earlier interval".into());
    };
    app.open(false);
    assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
    assert!(matches!(rx.try_recv()?,Some(Action::Open(h, false, _)) if h.id=="5"));
    for _ in 0..16 {
        assert!(app.client.send(Action::Refresh));
    }
    app.ask(&ctx, 199);
    assert_eq!(app.paging.failed, Some(199));
    assert_eq!(rx.try_iter().count(), 16);
    app.ask(&ctx, 199);
    assert!(app.paging.failed.is_none());
    assert!(matches!(
        rx.try_recv()?,
        Some(Action::Fetch { offset: 199, .. })
    ));
    app.q = "รายงาน".into();
    app.search();
    app.q = "合同".into();
    app.search();
    reply.send(News::View(0, chunk(1, 0, 801)))?;
    reply.send(News::View(1, chunk(2, 0, 801)))?;
    reply.send(News::View(2, chunk(3, 0, 1)))?;
    frame(&mut app, &ctx, 1., Theme::Light, vec![]);
    assert_eq!(app.known(), 1);
    assert_eq!(app.page.batch.map(|b| b.generation), Some(3));
    Ok(())
}

#[test]
fn ui_2_srch_6_refresh_follows_only_exact_path_and_identity()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    let (client, rx, _reply) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    app.publish(&ctx, chunk(1, 0, 401));
    app.ask(&ctx, 200);
    app.integrate(&ctx, chunk(1, 200, 401));
    app.select_rank(220);
    app.ask(&ctx, 400);
    app.publish(&ctx, chunk(2, 0, 401));
    app.prefetch(&ctx, 0..4);
    app.integrate(&ctx, chunk(1, 400, 401));
    assert!(app.selected_hit().is_none());
    app.open(false);
    assert!(
        rx.try_iter()
            .flatten()
            .all(|a| matches!(a, Action::Fetch { .. }))
    );
    let mut moved = chunk(2, 200, 401);
    moved.hits.swap(20, 21);
    app.integrate(&ctx, moved);
    assert_eq!(app.selected, Some(221));
    app.open(true);
    assert!(matches!(rx.try_recv()?,Some(Action::Open(h, true, _)) if h.id=="220"));
    app.publish(&ctx, chunk(3, 0, 400));
    app.prefetch(&ctx, 0..4);
    let mut replacement = chunk(3, 200, 400);
    replacement.hits.get_mut(20).ok_or("fixture")?.id = "other".into();
    app.integrate(&ctx, replacement);
    app.open(true);
    assert!(app.selected.is_none());
    assert!(
        rx.try_iter()
            .flatten()
            .all(|a| matches!(a, Action::Fetch { .. }))
    );
    Ok(())
}

#[test]
fn ui_1_srch_5_stalled_prefetch_and_scrolled_refresh() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    let (client, rx, _reply) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    app.publish(&ctx, chunk(1, 0, 501));
    app.prefetch(&ctx, 192..199);
    assert!(matches!(
        rx.try_recv()?,
        Some(Action::Fetch { offset: 200, .. })
    ));
    app.paging.waiting.as_mut().ok_or("no deadline")?.1 = -1.;
    app.prefetch(&ctx, 192..199);
    assert_eq!(app.paging.failed, Some(200));
    app.ask(&ctx, 200);
    assert!(matches!(
        rx.try_recv()?,
        Some(Action::Fetch { offset: 200, .. })
    ));
    app.integrate(&ctx, chunk(1, 200, 501));
    app.top = 250. * ROW + 3.;
    app.visible = 6. * ROW;
    app.scroll = None;
    app.publish(&ctx, chunk(2, 0, 501));
    app.prefetch(&ctx, 0..6);
    let mut changed = chunk(2, 200, 501);
    changed.hits.swap(50, 51);
    app.integrate(&ctx, changed);
    assert_eq!(app.scroll, Some(251. * ROW + 3.));
    assert_eq!(app.selected, Some(0));
    assert!(!app.focus_row);
    Ok(())
}

#[test]
fn ui_1_srch_5_reverse_navigation_preempts_speculation() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    let (client, rx, _) = Client::isolated();
    let mut a = App::from_client(&ctx, client);
    a.publish(&ctx, chunk(7, 0, 1200));
    for n in [200, 400, 600] {
        a.ask(&ctx, n);
        rx.try_recv()?;
        a.integrate(&ctx, chunk(7, n, 1200));
    }
    assert_eq!(a.paging.base, 200);
    a.select_rank(200);
    a.ask(&ctx, 800);
    rx.try_recv()?;
    a.navigate(Key::ArrowUp);
    a.prefetch(&ctx, 200..210);
    assert!(matches!(
        rx.try_recv()?,
        Some(Action::Fetch { offset: 199, .. })
    ));
    a.integrate(&ctx, chunk(7, 800, 1200));
    assert_eq!(a.known(), 800);
    a.open(false);
    a.open(true);
    assert!(rx.try_recv().is_err());
    let mut earlier = chunk(7, 0, 1200);
    let b = earlier.batch.as_mut().ok_or("fixture")?;
    b.shown = 800;
    b.continuation = true;
    a.integrate(&ctx, earlier);
    assert_eq!(a.selected, Some(199));
    a.open(false);
    assert!(matches!(rx.try_recv()?,Some(Action::Open(h, false, _)) if h.id=="199"));
    Ok(())
}

#[test]
fn ui_1_ui_2_partial_enter_copy_and_cancel() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = Context::default();
    ctx.enable_accesskit();
    let (client, rx, reply) = Client::isolated();
    let mut a = App::from_client(&ctx, client);
    a.root = r"C:\Synthetic".into();
    let mut first = chunk(1, 0, 24);
    first.batch.as_mut().ok_or("fixture")?.more = true;
    a.publish(&ctx, first);
    a.select_rank(23);
    frame(
        &mut a,
        &ctx,
        1.,
        Theme::Dark,
        vec![press(Key::ArrowDown, Modifiers::NONE)],
    );
    assert!(matches!(
        rx.try_recv()?,
        Some(Action::Fetch { offset: 24, .. })
    ));
    for event in [
        press(Key::Enter, Modifiers::NONE),
        press(Key::C, Modifiers::CTRL | Modifiers::SHIFT),
    ] {
        frame(&mut a, &ctx, 1., Theme::Dark, vec![event]);
        assert!(rx.try_recv().is_err());
    }
    a.q = "updated".into();
    a.search();
    let old = chunk(1, 24, 200);
    reply.send(News::View(0, old))?;
    frame(&mut a, &ctx, 1., Theme::Light, vec![]);
    assert!(a.pending_query && a.selected_hit().is_none());
    assert!(rx.try_iter().flatten().next().is_none());
    Ok(())
}
