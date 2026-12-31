//! Inspect egui paint commands and the AccessKit tree, without a native viewport.
use super::*;

#[test]
fn availability_settings_accessibility_and_restore() {
    for scale in [1., 1.25, 1.5, 2.] {
        for system in [Theme::Dark, Theme::Light] {
            for mode in [0, 1, 2] {
                let ctx = Context::default();
                ctx.enable_accesskit();
                let (client, requests, _replies) = Client::isolated();
                let mut app = App::from_client(&ctx, client);
                app.theme(&ctx, mode);
                app.q = "contract acme".into();
                app.page.hits = vec![hit()];
                app.selected = Some(0);
                app.settings = true;
                app.availability.panel = true;
                app.focus = false;
                let mut labels = Vec::new();
                for step in 0..5 {
                    let mut input = RawInput {
                        screen_rect: Some(rect(0., 0., 620., 432.)),
                        system_theme: Some(system),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(scale);
                    let mut output = ctx.run_ui(input, |ui| {
                        if step == 3 && app.settings {
                            app.summon(&ctx, true);
                        }
                        app.receive(&ctx);
                        app.keys(&ctx);
                        let dark = ui.visuals().dark_mode;
                        if step > 0 {
                            assert_eq!(dark, mode == 2 || (mode == 0 && system == Theme::Dark));
                        }
                        app.present(ui, Palette::new(dark, false), false);
                    });
                    output.textures_delta.clear();
                    assert_eq!(output.pixels_per_point, scale);
                    if let Some(tree) = output.platform_output.accesskit_update {
                        for (_, node) in tree.nodes {
                            if let Some(label) = node.label().or(node.value()) {
                                labels.push(label.to_owned());
                            }
                        }
                    }
                }
                for label in [
                    "Start Atlas when I sign in",
                    "Keep Atlas in the tray on close",
                    "Back to Settings",
                ] {
                    assert!(labels.iter().any(|s| s == label), "{label}: {labels:?}");
                }
                assert_eq!(app.q, "contract acme");
                assert_eq!(app.selected, Some(0));
                assert!(ctx.memory(|m| m.has_focus(Id::unique("search"))));
                assert!(requests.try_iter().next().is_none());
            }
        }
    }
}

fn render(app: &mut App, ctx: &Context, w: f32, h: f32, scale: f32, dark: bool) -> FullOutput {
    let mut input = RawInput {
        screen_rect: Some(rect(0., 0., w, h)),
        system_theme: Some(if dark { Theme::Dark } else { Theme::Light }),
        ..Default::default()
    };
    if let Some(v) = input.viewports.get_mut(&ViewportId::ROOT) {
        v.native_pixels_per_point = Some(scale);
    }
    let mut out = ctx.run_ui(input, |ui| {
        app.receive(ctx);
        app.keys(ctx);
        let p = Palette::new(dark, false);
        app.screen(ui, p);
        app.settings(ctx, p);
    });
    out.textures_delta.clear();
    out
}
fn painted(out: &FullOutput) -> impl Iterator<Item = &epaint::TextShape> {
    out.shapes.iter().filter_map(|s| {
        if let Shape::Text(t) = &s.shape {
            Some(t)
        } else {
            None
        }
    })
}
fn has_text(out: &FullOutput, s: &str) -> bool {
    painted(out).any(|t| t.galley.text().contains(s))
}
#[test]
fn atlas_window_icon_and_settings_share_the_package_identity() {
    let icon = atlas_icon();
    assert_eq!((icon.width, icon.height), (64, 64));
    assert_eq!(icon.rgba.len(), 64 * 64 * 4);
    assert_eq!(icon.rgba[3], 0);
    assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] == 255));
    assert_eq!(atlas::version(), env!("CARGO_PKG_VERSION"));
    let about = format!("About Atlas {}", atlas::version());
    for (dark, scale) in [(false, 1.), (true, 2.)] {
        let (mut app, ctx, _rq, _rp) = setup();
        app.settings = true;
        // The first pass sizes the floating Settings panel.
        let _ = render(&mut app, &ctx, 1060., 694., scale, dark);
        let out = render(&mut app, &ctx, 1060., 694., scale, dark);
        assert!(has_text(&out, &about));
    }
}

#[test]
fn ui_3_f3_distinguishes_middle_folders() -> Result<(), Box<dyn std::error::Error>> {
    for w in [620., 1060.] {
        for count in [2, 3] {
            let (mut app, ctx, _rq, _rp) = setup();
            ctx.enable_accesskit();
            let name = format!("Contract {}.docx", "長".repeat(72));
            let parts = ["West", "東京", "เชียงใหม่"];
            app.page.hits = parts
                .iter()
                .take(count)
                .map(|folder| {
                    fixture_hit(&format!(
                        r"{}\{folder}\{}\{name}",
                        "shared".repeat(16),
                        "archive".repeat(14)
                    ))
                })
                .collect();
            for compact in [false, true] {
                app.compact_paths = compact;
                let out = render(&mut app, &ctx, w, 694., 1., false);
                let u = out
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .ok_or("tree")?;
                for (folder, h) in parts.iter().zip(&app.page.hits) {
                    assert!(
                        painted(&out).any(|t| t.galley.text().contains(folder)
                            && t.galley.text().chars().count() < 25),
                        "{folder} at {w}"
                    );
                    let label = format!("{name} in {}", h.path.parent().ok_or("parent")?.display());
                    assert!(u.nodes.iter().any(|(_, n)| n.label() == Some(&label)));
                }
            }
        }
    }
    Ok(())
}
#[test]
fn ui_3_f4_actual_hint_and_f6_match() {
    for dark in [false, true] {
        let (mut app, ctx, _rq, _rp) = setup();
        app.q.clear();
        let out = render(&mut app, &ctx, 1060., 694., 1., dark);
        let p = Palette::new(dark, false);
        let hint = painted(&out)
            .find(|t| t.galley.text() == "Search file and folder names")
            .unwrap_or_else(|| panic!("missing hint"));
        assert!(
            hint.galley
                .job
                .sections
                .iter()
                .all(|s| s.format.color == p.muted)
        );
        let narrow = render(&mut app, &ctx, 620., 432., 1., dark);
        assert!(painted(&narrow).any(|t| {
            t.galley.text() == "Try contract acme"
                && t.galley
                    .job
                    .sections
                    .iter()
                    .all(|s| s.format.color == p.muted)
        }));
        assert!(painted(&out).any(|t| {
            t.galley.text() == "Annual"
                && t.galley.job.sections.iter().any(|s| {
                    s.format.font_id.size >= 17.
                        && s.format.background == p.mark
                        && s.format.color == p.match_ink
                        && s.format.underline.width > 0.
                })
        }));
    }
}
#[test]
fn ui_3_f7_local_in_details_and_utc_available() {
    let (mut app, ctx, _rq, _rp) = setup();
    for h in &mut app.page.hits {
        h.modified = Some(std::time::UNIX_EPOCH);
    }
    let out = render(&mut app, &ctx, 1280., 800., 1., false);
    assert!(has_text(&out, "local") && has_text(&out, "Jan 1, 1970  00:00 UTC"));
}
#[test]
fn ui_3_f8_f9_dates_and_visible_rows() {
    for scale in [1., 1.25, 1.5, 2.] {
        for dark in [false, true] {
            let (mut app, ctx, _rq, _rp) = setup();
            ctx.enable_accesskit();
            for (w, h) in [
                (620., 432.),
                (800., 600.),
                (920., 600.),
                (1060., 694.),
                (1076., 700.),
                (1280., 800.),
            ] {
                let out = render(&mut app, &ctx, w, h, scale, dark);
                assert!(
                    app.visible >= 3. * ROW,
                    "{w} {scale} visible={}",
                    app.visible
                );
                let header = painted(&out).any(|t| t.galley.text() == "Modified" && t.pos.y < 180.);
                assert_eq!(header, w >= 1060., "{w} at {scale}");
                assert_eq!(out.pixels_per_point, scale);
                assert_eq!(app.selected, Some(0));
                assert_eq!(ctx.global_style().animation_time, 0.);
                assert!(ctx.memory(|m| m.has_focus(Id::unique("search"))));
                println!(
                    "geometry {w}x{h} scale={scale} dark={dark} height={} modified={header}",
                    app.visible
                );
            }
        }
    }
}
#[test]
fn ui_1_no_matches_offers_a_filename_example_only_when_complete() {
    for (state, need) in [
        ("complete", "ext:docx"),
        ("paused", "Paused"),
        ("partial", "incomplete"),
        ("unavailable", "unavailable"),
        ("pending", "Searching"),
        ("empty", "folder is empty"),
        ("first", "Choose a local folder"),
    ] {
        let (mut app, ctx, _rq, _rp) = setup();
        app.page = Page {
            message: "No matches.".into(),
            indexed: 2,
            ..Default::default()
        };
        match state {
            "first" => {
                app.root.clear();
                app.page = Page::default();
            }
            "empty" => {
                app.page.message = "This folder is empty.".into();
                app.page.indexed = 0;
            }
            "pending" => {
                app.pending_query = true;
                app.status = "Searching…".into();
            }
            "unavailable" => app.status = "Folder unavailable".into(),
            "partial" => app.page.status = "0 matches   ·   Partial · 2 skipped".into(),
            "paused" => app.paused = true,
            _ => {}
        }
        let out = render(&mut app, &ctx, 620., 432., 1., false);
        assert!(has_text(&out, need), "{state}");
        assert_eq!(has_text(&out, "ext:docx"), state == "complete");
    }
}

#[test]
fn ui_3_layout_theme_switch_keeps_file_scroll_and_focus() {
    let (mut app, ctx, _rq, _rp) = setup();
    ctx.enable_accesskit();
    app.q = "contract".into();
    app.page.hits = (0..60)
        .map(|i| fixture_hit(&format!("contract{i}")))
        .collect();
    app.selected = Some(20);
    app.focus_row = true;
    app.scroll = Some(ROW * 18.);
    for (w, mode, hc) in [
        (1060., 1, false),
        (620., 2, false),
        (920., 0, true),
        (1280., 0, false),
        (800., 1, false),
    ] {
        app.theme(&ctx, mode);
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(rect(0., 0., w, if w == 620. { 432. } else { 694. })),
                system_theme: Some(Theme::Dark),
                ..Default::default()
            },
            |root| {
                app.receive(&ctx);
                app.keys(&ctx);
                let p = if hc {
                    Palette::contrast(
                        Color32::BLACK,
                        Color32::WHITE,
                        Color32::YELLOW,
                        Color32::BLACK,
                    )
                } else {
                    Palette::new(root.visuals().dark_mode, false)
                };
                app.present(root, p, hc);
            },
        );
        out.textures_delta.clear();
        assert_eq!(app.q, "contract");
        assert_eq!(app.selected, Some(20));
        assert!((app.top - ROW * 18.).abs() < 1., "{w} scroll {}", app.top);
        assert_eq!(app.focused_row(&ctx), Some(20));
        assert_eq!(app.contrast_on, hc);
    }
}
#[test]
fn ui_3_f7_utc_line_has_clearance_at_default_height() {
    let (mut app, ctx, _rq, _rp) = setup();
    for h in &mut app.page.hits {
        h.path = PathBuf::from(
            r"C:\Work Library\Projects\Regional offices\West\Legal\2026\Contract.docx",
        );
        h.modified = Some(std::time::UNIX_EPOCH);
    }
    let out = render(&mut app, &ctx, 1060., 694., 1., false);
    assert!(
        painted(&out)
            .any(|t| t.galley.text().contains(" UTC") && t.pos.y + t.galley.size().y <= 490.)
    );
}

#[test]
fn ui_5_ui_3_scope_header_preserves_count_and_singular() {
    use atlas::locations::{Grant, Mode};
    let (mut app, ctx, _rq, _rp) = setup();
    app.locations.info.saved = true;
    for (mode, origin, wide, narrow) in [
        (
            Mode::Everywhere,
            "Folder",
            "Everywhere · 1 folder",
            "Everywhere · 1",
        ),
        (
            Mode::Custom,
            "Folder",
            "Custom locations · 1 folder",
            "Custom · 1",
        ),
        (Mode::Pc, "Drive", "This PC · 1 drive", "This PC · 1"),
    ] {
        app.locations.info.profile.mode = mode;
        app.locations.info.profile.locations = vec![Grant {
            path: if mode == Mode::Pc { r"D:\" } else { r"D:\Work" }.into(),
            id: "fixture".into(),
            origin: origin.into(),
            enabled: true,
        }];
        for (width, expected) in [(1060., wide), (620., narrow)] {
            let out = render(&mut app, &ctx, width, 600., 1., false);
            assert!(
                painted(&out).any(|t| t.galley.text() == expected),
                "{expected}"
            );
        }
    }
}
