use super::*;

#[test]
fn reverse_prefetch_starts_before_the_last_resident_batch() -> Result<(), Box<dyn std::error::Error>>
{
    let ctx = Context::default();
    let (client, rx, _) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    app.publish(&ctx, chunk(1, 0, 1600));
    for offset in (200..=1200).step_by(200) {
        app.ask(&ctx, offset);
        rx.try_recv()?;
        app.integrate(&ctx, chunk(1, offset, 1600));
    }
    assert_eq!(app.paging.base, 800);
    app.prefetch(&ctx, 1200..1209);
    app.prefetch(&ctx, 1199..1208);
    assert!(rx.try_recv().is_err());
    app.prefetch(&ctx, 1000..1009);
    assert!(matches!(
        rx.try_recv(),
        Ok(Some(Action::Fetch { offset: 799, .. }))
    ));
    let mut reverse = chunk(1, 600, 1600);
    reverse.batch.as_mut().ok_or("batch")?.shown = 1400;
    app.integrate(&ctx, reverse);
    assert_eq!(app.page.hits.len(), 600);
    for _ in 0..3 {
        app.prefetch(&ctx, 1000..1009);
    }
    assert!(rx.try_recv().is_err());
    assert!(app.loaded(799).is_some());
    Ok(())
}

#[test]
fn refresh_cancels_residual_scroll_after_snapshot_shrinks() -> Result<(), Box<dyn std::error::Error>>
{
    let ctx = Context::default();
    let (client, _rx, _) = Client::isolated();
    let mut app = App::from_client(&ctx, client);
    let tick = |app: &mut App| {
        frame(app, &ctx, 1., Theme::Light, vec![]);
    };
    app.publish(&ctx, chunk(1, 0, 200));
    tick(&mut app);
    let top = 99. * ROW + 3.;
    app.scroll = Some(top);
    tick(&mut app);
    assert!((app.top - top).abs() < 1.);
    let mut first = chunk(2, 0, 24);
    first.batch.as_mut().ok_or("batch")?.more = true;
    app.publish(&ctx, first);
    for _ in 0..4 {
        tick(&mut app);
    }
    app.integrate(&ctx, chunk(2, 24, 200));
    assert_eq!(app.scroll, Some(top));
    for _ in 0..60 {
        tick(&mut app);
        assert!(
            (app.top - top).abs() < 1.,
            "expected {top}, observed {}",
            app.top
        );
    }
    Ok(())
}

// Render a shrunken first viewport long enough for the old scroll offset to
// overshoot. Then restore a row and check subsequent frames, not just the
// first frame with a programmatic scroll request.
#[test]
fn refresh_preserves_row_position_through_split_delivery() -> Result<(), Box<dyn std::error::Error>>
{
    for row in [99, 199, 1200, 2] {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let (client, rx, _) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        let total = 1400;
        app.publish(&ctx, chunk(1, 0, total));
        for offset in (200..=row + 20).step_by(200) {
            app.ask(&ctx, offset);
            rx.try_recv()?;
            app.integrate(&ctx, chunk(1, offset, total));
        }
        app.selected = Some(row);
        app.scroll = Some((row - 2) as f32 * ROW + 4.);
        let tick = |app: &mut App| {
            frame(app, &ctx, 1., Theme::Dark, vec![]);
        };
        tick(&mut app);
        let y = row as f32 * ROW - app.top;
        let target = app.selected_hit().ok_or("selection")?.clone();
        for (generation, inserted) in [(2, true), (3, false)] {
            let count = total + usize::from(inserted);
            let mut data: Vec<_> = (0..total)
                .step_by(200)
                .flat_map(|start| chunk(generation, start, total).hits)
                .collect();
            if inserted {
                data.insert(0, hit());
            }
            let mut offset = 0;
            while offset <= row + 10 {
                let end = match offset {
                    0 => 24,
                    24 => 200,
                    _ => offset + 200,
                };
                let mut next = chunk(generation, offset, count);
                next.hits = data.get(offset..end).ok_or("range")?.to_vec();
                next.batch.as_mut().ok_or("batch")?.shown = end;
                if offset > 0 && app.paging.waiting.is_none() {
                    app.ask(&ctx, offset);
                }
                app.publish(&ctx, next);
                for _ in 0..3 {
                    tick(&mut app);
                }
                rx.try_iter().for_each(drop);
                offset = end;
            }
            let shifted = row + usize::from(inserted);
            for _ in 0..45 {
                tick(&mut app);
                assert_eq!(app.selected, Some(shifted));
                assert_eq!(app.selected_hit().map(|h| &h.path), Some(&target.path));
                let delta = shifted as f32 * ROW - app.top - y;
                assert!(delta.abs() < 1., "row {row} moved by {delta} points");
            }
        }
        app.navigate(Key::PageDown);
        tick(&mut app);
        assert!(app.selected.is_some_and(|i| i > row));
        assert!(app.top > row as f32 * ROW - y);
    }
    Ok(())
}

#[test]
fn loaded_action_preempts_fetch_but_pending_navigation_refuses_both()
-> Result<(), Box<dyn std::error::Error>> {
    for boundary in [24, 200] {
        let ctx = Context::default();
        let (client, rx, _) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        let mut first = chunk(1, 0, 401);
        first.hits.truncate(boundary);
        first.batch.as_mut().ok_or("batch")?.shown = boundary;
        app.publish(&ctx, first);
        app.select_rank(boundary - 1);
        app.ask(&ctx, boundary);
        let Some(Action::Fetch { cancel, .. }) = rx.try_recv()? else {
            return Err("expected fetch".into());
        };
        app.open(true);
        assert!(
            matches!(rx.try_recv()?, Some(Action::Open(h, true, _)) if h.id == (boundary-1).to_string())
        );
        assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
        app.navigate(Key::ArrowDown);
        app.prefetch(&ctx, boundary - 5..boundary);
        assert!(matches!(rx.try_recv()?, Some(Action::Fetch {offset,..}) if offset == boundary));
        app.open(true);
        app.open(false);
        assert!(rx.try_recv().is_err());
        app.integrate(&ctx, chunk(1, boundary, 401));
        assert_eq!(app.selected, Some(boundary));
        for copy in [false, true] {
            app.open(copy);
            assert!(
                matches!(rx.try_recv()?, Some(Action::Open(h, c, _)) if h.id == boundary.to_string() && c == copy)
            );
        }
    }
    Ok(())
}
