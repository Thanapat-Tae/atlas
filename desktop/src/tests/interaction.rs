//! Interaction tests on actual widget bounds, with a controlled in-memory service.
use super::*;

fn target(d: &mut Desktop, name: &str) -> (Pos2, accesskit::NodeId) {
    let frame = d.tick(vec![]);
    let tree = frame
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap_or_else(|| panic!("tree"));
    let (id, node) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some(name) && n.supports_action(accesskit::Action::Click))
        .unwrap_or_else(|| panic!("clickable {name}"));
    let b = node.bounds().unwrap_or_else(|| panic!("bounds {name}"));
    (
        pos2(((b.x0 + b.x1) / 2.) as f32, ((b.y0 + b.y1) / 2.) as f32),
        *id,
    )
}
fn click(d: &mut Desktop, name: &str) -> Vec<Event> {
    let (pos, _) = target(d, name);
    let mut events = vec![Event::PointerMoved(pos)];
    events.extend([true, false].map(|pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }));
    events
}
fn invoke(d: &mut Desktop, name: &str) -> Vec<Event> {
    let (_, id) = target(d, name);
    vec![Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::Click,
        target_tree: accesskit::TreeId::ROOT,
        target_node: id,
        data: None,
    })]
}

#[test]
fn ui_2_m1_order_and_targets() -> TestResult {
    let mut errors = Vec::new();
    for (first, second, expected, selected) in [
        ("Forecast", "Enter", r"reveal C:\Work\Forecast", "Forecast"),
        ("Forecast", "Copy", r"copy C:\Work\Forecast", "Forecast"),
        (
            "Show in Explorer",
            "Down",
            r"reveal C:\Work\Annual",
            "Board",
        ),
        ("Copy path", "Down", r"copy C:\Work\Annual", "Board"),
        (
            "Forecast",
            "Show in Explorer",
            r"reveal C:\Work\Forecast",
            "Forecast",
        ),
        ("Enter", "Forecast", r"reveal C:\Work\Annual", "Forecast"),
        ("Copy", "Forecast", r"copy C:\Work\Annual", "Forecast"),
    ] {
        for via in ["click", "invoke"] {
            for cut in 0..3 {
                let mut d = start("search");
                let mut action = |s: &str| match s {
                    "Enter" | "Down" | "Copy" => stroke(s),
                    _ if via == "invoke" => invoke(&mut d, s),
                    _ => click(&mut d, s),
                };
                let mut e = action(first);
                let split = match cut {
                    0 => 0,
                    1 => e.len().saturating_sub(1),
                    _ => e.len(),
                };
                e.extend(action(second));
                let tail = e.split_off(split);
                if !e.is_empty() {
                    d.tick(e);
                }
                d.tick(tail);
                let out = d.tick(vec![]);
                let tree = out
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .ok_or("tree")?;
                let chosen: Vec<_> = tree
                    .nodes
                    .iter()
                    .filter(|(_, n)| n.is_selected() == Some(true))
                    .filter_map(|(_, n)| n.label())
                    .collect();
                let path = d.app.root.join(selected);
                let observed = requests(&d);
                let focused = Desktop::focus(&out);
                if observed != [expected]
                    || chosen != [selected]
                    || d.app.selected_hit().map(|h| &h.path) != Some(&path)
                    || !tree
                        .nodes
                        .iter()
                        .any(|(_, n)| n.label().or(n.value()) == path.to_str())
                    || (second != "Show in Explorer" && focused != Some(selected))
                {
                    errors.push(format!("{via} {first} {second} split={cut} expected {expected} got {observed:?}, focus={focused:?} selected={chosen:?}"));
                }
                d.tick(vec![]);
                assert!(requests(&d).is_empty());
            }
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

#[test]
fn ui_2_m1_press_is_not_a_click() {
    for cut in 0..3 {
        let mut d = start("search");
        let mut e = click(&mut d, "Forecast");
        let release = e.pop().into_iter();
        if cut == 1 {
            d.tick(std::mem::take(&mut e));
        }
        e.extend(stroke("Enter"));
        if cut == 2 {
            d.tick(std::mem::take(&mut e));
        }
        e.extend(release);
        d.tick(e);
        assert_eq!(requests(&d), [r"reveal C:\Work\Annual"]);
        assert_eq!(Desktop::focus(&d.tick(vec![])), Some("Forecast"));
    }
}

#[test]
fn ui_2_m1_cancel_releases_without_activation() {
    for overflow in [true, false] {
        for name in ["Forecast", "Show in Explorer", "Copy path"] {
            let mut d = start("search");
            let mut e = click(&mut d, name);
            let mut end = e.split_off(2);
            d.tick(e);
            if overflow {
                end.extend((0..33).flat_map(|_| stroke("Down")));
            } else {
                end.push(Event::WindowFocused(false));
            }
            d.tick(end);
            assert!(!d.ctx.input(|i| i.pointer.any_down()));
            d.tick(vec![]);
            assert!(requests(&d).is_empty());
            assert_eq!(
                d.app.selected_hit().map(|h| h.name.as_str()),
                Some("Annual")
            );
            let next = click(&mut d, "Draft");
            d.tick(next);
            d.tick(stroke("Enter"));
            assert_eq!(requests(&d), [r"reveal C:\Work\Draft"]);
        }
    }
}

#[test]
fn ui_1_r1_background_accessible_edit() {
    let mut d = start("search");
    let ctx = d.ctx.clone();
    let set = Event::AccessKitActionRequest(accesskit::ActionRequest {
        target_tree: accesskit::TreeId::ROOT,
        target_node: Id::unique("search").accesskit_id(),
        action: accesskit::Action::SetValue,
        data: Some(accesskit::ActionData::Value("ค้น 文件".into())),
    });
    let mut events = vec![set];
    events.extend(stroke("Enter"));
    events.extend(stroke("Copy"));
    let mut out = ctx.run_ui(
        RawInput {
            focused: false,
            events,
            ..Default::default()
        },
        |ui| {
            d.app.receive(&ctx);
            d.app.keys(&ctx);
            d.app.screen(ui, Palette::new(false, false));
        },
    );
    out.textures_delta.clear();
    assert!(!ctx.input(|i| i.focused));
    assert_eq!(d.app.q, "ค้น 文件");
    assert!(d.app.pending_query && d.app.selected_hit().is_none());
    d.tick(vec![]);
    assert!(requests(&d).is_empty());
}

#[test]
fn ui_1_r1_multiword_and_limits() {
    for n in [16, 17] {
        let mut d = start("search");
        let mut e = vec![];
        for i in 0..n {
            if i > 0 {
                e.push(press(Key::Space, Modifiers::NONE));
                e.push(Event::Text(" ".into()));
                e.push(Event::Key {
                    key: Key::Space,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                });
            }
            e.extend(stroke("x"));
        }
        d.tick(e);
        assert_eq!(d.app.q, vec!["x"; n].join(" "));
    }
    for n in [31, 32, 33] {
        let mut d = start("search");
        let mut e: Vec<_> = (1..n).flat_map(|_| stroke("Down")).collect();
        e.extend(stroke("Enter"));
        d.tick(e);
        if n <= 32 {
            assert_eq!(requests(&d), [r"reveal C:\Work\Draft"]);
        } else {
            assert!(requests(&d).is_empty());
        }
        d.tick(vec![]);
        assert!(requests(&d).is_empty());
        d.tick(stroke("Enter"));
        assert_eq!(requests(&d).len(), 1);
    }
}

#[test]
fn ui_2_m2_refresh_at_press_release_and_after_click() -> TestResult {
    for change in ["insert", "rename", "delete", "replace"] {
        for phase in [
            "press",
            "held",
            "release",
            "after",
            "access",
            "after access",
        ] {
            for action in ["Enter", "Copy", "Show in Explorer", "Copy path"] {
                let mut d = start("search");
                let mut view = d.app.page.clone();
                match change {
                    "insert" => view.hits.insert(0, fixture_hit("Added")),
                    "delete" => {
                        view.hits.remove(2);
                    }
                    "replace" => view.hits.get_mut(2).ok_or("fixture")?.id = "new".into(),
                    _ => {
                        let f = view.hits.get_mut(2).ok_or("fixture")?;
                        f.name = "Renamed".into();
                        f.path = d.app.root.join(&f.name);
                    }
                }
                let mut events = if phase.contains("access") {
                    invoke(&mut d, "Forecast")
                } else {
                    click(&mut d, "Forecast")
                };
                let suffix = match action {
                    "Enter" | "Copy" => stroke(action),
                    _ => click(&mut d, action),
                };
                if phase.starts_with("after") {
                    d.tick(std::mem::take(&mut events));
                } else if matches!(phase, "held" | "release") {
                    let release = events.split_off(2);
                    d.tick(events);
                    events = release;
                }
                d.replies
                    .send(News::View(d.app.client.current(), view.clone()))?;
                if phase == "held" {
                    d.tick(vec![]);
                }
                events.extend(suffix);
                d.tick(events);
                d.replies.send(News::View(d.app.client.current(), view))?;
                d.tick(vec![]);
                let expected = if change == "insert" {
                    Some("Forecast")
                } else if change == "rename" && phase.starts_with("after") {
                    Some("Renamed")
                } else {
                    None
                };
                let verb = if action.starts_with("Copy") {
                    "copy"
                } else {
                    "reveal"
                };
                let want: Vec<_> = expected
                    .into_iter()
                    .map(|name| format!(r"{verb} C:\Work\{name}"))
                    .collect();
                assert_eq!(requests(&d), want, "{phase} {change} {action}");
                assert_eq!(
                    d.app.selected_hit().map(|h| h.name.as_str()),
                    expected,
                    "{phase} {change} {action}"
                );
                if change == "replace" {
                    assert!(d.app.loss_message().contains("replaced"), "{phase}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn ui_2_f12_controlled_motion_and_steady_updates() -> TestResult {
    let mut d = start("search");
    let (pos, _) = target(&mut d, "Annual");
    let mut view = d.app.page.clone();
    let mut step = |time: f64, dx: f32, n: usize, visible: usize| -> TestResult {
        let ctx = &d.ctx;
        if n > 0 {
            view.hits.insert(0, fixture_hit(&format!("add{n}")));
            d.replies
                .send(News::View(d.app.client.current(), view.clone()))?;
        }
        let input = RawInput {
            time: Some(time),
            screen_rect: Some(rect(0., 0., 1280., 800.)),
            events: vec![Event::PointerMoved(pos + vec2(dx, 0.))],
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            d.app.receive(ctx);
            d.app.screen(ui, Palette::new(false, false));
        });
        out.textures_delta.clear();
        assert_eq!(d.app.page.hits.len(), 4 + visible, "at {time}");
        assert_eq!(d.app.selected_hit().ok_or("selection")?.name, "Annual");
        Ok(())
    };
    step(1., 0., 0, 0)?;
    step(1.01, 0., 1, 1)?;
    step(2., 2., 2, 1)?;
    step(2.04, 3., 3, 1)?;
    step(2.08, 3., 4, 1)?;
    step(2.119, 3., 0, 1)?;
    step(2.121, 3., 5, 5)?;
    step(3., 4., 6, 5)?;
    step(3.01, -2000., 0, 6)?;
    Ok(())
}

#[test]
fn ui_2_f11_held_enter_and_repeated_navigation() {
    for at in ["search", "row", "Show in Explorer", "Copy path"] {
        let mut d = start(at);
        let down = || press(Key::Enter, Modifiers::NONE);
        d.tick(vec![down(), down(), down()]);
        for _ in 0..3 {
            d.tick(vec![down()]);
        }
        let once = requests(&d);
        assert_eq!(once.len(), 1, "held at {at}");
        d.tick(stroke("Enter").into_iter().skip(1).collect());
        d.tick((0..6).flat_map(|_| stroke("Enter")).collect());
        assert_eq!(
            requests(&d),
            once.into_iter().cycle().take(6).collect::<Vec<_>>()
        );
    }
    let mut d = start("search");
    d.tick(vec![press(Key::ArrowDown, Modifiers::NONE); 3]);
    assert_eq!(d.app.selected, Some(3));
}

#[test]
fn ui_3_f11_settings_cannot_invoke_underlying_file() {
    for at in ["search", "row", "Show in Explorer", "Copy path"] {
        let mut d = start(at);
        d.app.settings = true;
        d.tick(vec![]);
        d.tick([stroke("Enter"), stroke("Copy")].concat());
        assert!(requests(&d).is_empty(), "{at}");
        d.tick(stroke("Esc"));
        assert_eq!(Desktop::focus(&d.tick(vec![])), Some(SEARCH));
    }
}
#[test]
fn ui_3_f11_details_keeps_toggle_focus() {
    let mut d = start("search");
    let ctx = &d.ctx;
    let mut step = |events| {
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(rect(0., 0., 800., 550.)),
                events,
                ..Default::default()
            },
            |ui| {
                d.app.receive(ctx);
                d.app.keys(ctx);
                d.app.screen(ui, Palette::new(false, false));
            },
        );
        out.textures_delta.clear();
        Desktop::focus(&out).map(str::to_owned)
    };
    step(vec![]);
    assert!((0..12).any(|_| step(stroke("Tab")).as_deref() == Some("Details")));
    for name in ["Results", "Details"] {
        step(stroke("Enter"));
        assert_eq!(step(vec![]).as_deref(), Some(name));
    }
    assert!(requests(&d).is_empty());
}
#[test]
fn ui_1_f5_folder_draft_is_never_the_scope() {
    for leave in ["Tab", "Esc", "Find"] {
        let mut d = start("folder");
        d.tick(stroke("x"));
        d.tick(stroke(leave));
        let out = d.tick(vec![]);
        assert_eq!(d.app.q, "fin", "{leave}");
        assert_eq!(d.app.location, r"C:\Work", "{leave}");
        assert_eq!(d.app.selected, Some(0));
        assert_eq!(
            Desktop::focus(&out),
            Some(if leave == "Tab" {
                "Choose folder"
            } else {
                SEARCH
            })
        );
        assert!(requests(&d).is_empty());
    }
}
fn begin_forget(d: &mut Desktop) {
    let event = invoke(d, "Forget folder and index");
    d.tick(event);
    d.tick(vec![]);
}
#[test]
fn ui_3_forget_requires_explicit_scoped_confirmation() -> TestResult {
    for finish in ["Esc", "Cancel", "Enter", "change", "confirm"] {
        let mut d = start("settings");
        begin_forget(&mut d);
        let out = d.tick(vec![]);
        assert_eq!(Desktop::focus(&out), Some("Cancel"));
        let u = out
            .platform_output
            .accesskit_update
            .as_ref()
            .ok_or("missing tree")?;
        assert!(u.nodes.iter().any(|(_, n)| n.label().or(n.value())
            == Some(
                "Atlas will remove its saved filename index. Your original files will stay on disk."
            )));
        for text in [r"C:\Work", "original files"] {
            assert!(
                u.nodes
                    .iter()
                    .any(|(_, n)| n.label().or(n.value()).is_some_and(|s| s.contains(text))),
                "{text}"
            );
        }
        d.tick(stroke("Copy"));
        assert!(requests(&d).is_empty());
        let confirm = invoke(&mut d, "Forget this folder");
        match finish {
            "confirm" => {
                d.tick([confirm.clone(), confirm].concat());
            }
            "change" => {
                d.replies.send(News::Scope("Other".into()))?;
                d.tick(confirm);
            }
            "Cancel" => {
                let e = invoke(&mut d, finish);
                d.tick(e);
            }
            _ => {
                d.tick(stroke(finish));
            }
        }
        let out = d.tick(vec![]);
        let got: Vec<_> = d.requests.try_iter().flatten().collect();
        if finish == "confirm" {
            assert!(
                matches!(&got[..], [Action::Forget(path)] if path==std::path::Path::new(r"C:\Work"))
            );
            assert_eq!(d.app.q, "fin");
            d.replies.send(News::Forgotten)?;
            d.tick(vec![]);
            assert!(
                d.app.root.as_os_str().is_empty()
                    && d.app.q.is_empty()
                    && d.app.page.hits.is_empty()
            );
        } else {
            assert!(got.is_empty());
            if finish != "change" {
                assert_eq!(d.app.q, "fin");
                assert_eq!(d.app.page.hits.len(), 4);
                assert_eq!(d.app.selected, Some(0));
                assert_eq!(Desktop::focus(&out), Some(SEARCH));
            } else {
                assert_eq!(d.app.root, PathBuf::from("Other"));
            }
        }
    }
    Ok(())
}

#[test]
fn ui_4_accessible_shortcut_control() -> TestResult {
    let mut d = start("settings");
    let out = d.tick(vec![]);
    assert!(
        out.platform_output
            .accesskit_update
            .ok_or("tree")?
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Global shortcut"))
    );
    Ok(())
}

#[test]
fn sec_7_pending_forget_blocks_second_enter() {
    let mut d = start("settings");
    begin_forget(&mut d);
    let confirm = invoke(&mut d, "Forget this folder");
    d.tick([confirm, stroke("Enter")].concat());
    d.tick(stroke("Copy"));
    d.tick(stroke("Enter"));
    let got: Vec<_> = d.requests.try_iter().flatten().collect();
    assert!(matches!(got.as_slice(), [Action::Forget(_)]));
}
#[test]
fn ui_1_modal_ignores_background_set_value() {
    let mut d = start("settings");
    begin_forget(&mut d);
    d.tick(vec![Event::AccessKitActionRequest(
        accesskit::ActionRequest {
            action: accesskit::Action::SetValue,
            target_tree: accesskit::TreeId::ROOT,
            target_node: Id::unique("search").accesskit_id(),
            data: Some(accesskit::ActionData::Value("new".into())),
        },
    )]);
    d.tick(vec![]);
    assert_eq!(d.app.q, "fin");
}

#[test]
fn ui_5_sec_7_refusal_and_plural_confirmation() -> TestResult {
    for route in ["typed", "picker", "add", "exclude"] {
        let mut d = start("search");
        d.app.selected = Some(1);
        let old = d.app.page.clone();
        let root = d.app.root.clone();
        let rev = d.app.client.current();
        d.app.paused = true;
        let bad = PathBuf::from(r"C:\Missing");
        if route == "typed" {
            d.tick(vec![press(Key::L, Modifiers::CTRL)]);
            d.tick(vec![Event::Text(bad.display().to_string())]);
            d.tick(stroke("Enter"));
        } else {
            let (tx, rx) = std::sync::mpsc::channel();
            d.app.picker = Some(rx);
            d.app.locations.pick = match route {
                "add" => Some(false),
                "exclude" => Some(true),
                _ => None,
            };
            tx.send(Ok(Some(bad.clone())))?;
            d.tick(vec![]);
        }
        let actions = d.requests.try_iter().flatten().collect::<Vec<_>>();
        match actions.as_slice() {
            [Action::Folder(p)] if route == "typed" || route == "picker" => assert_eq!(*p, bad),
            [Action::Configure(engine::Edit::Add(p))] if route == "add" => assert_eq!(*p, bad),
            [Action::Configure(engine::Edit::Exclude(p))] if route == "exclude" => {
                assert_eq!(*p, bad)
            }
            _ => panic!("unexpected {route} route"),
        }
        assert!(d.app.page.hits.is_empty());
        let mut info = engine::Overview {
            saved: true,
            error: "Add folder refused. Check local access.".into(),
            ..Default::default()
        };
        for i in 0..2 {
            info.profile.locations.push(atlas::locations::Grant {
                path: root.join(i.to_string()),
                origin: "Folder".into(),
                enabled: true,
                id: i.to_string(),
            });
        }
        d.replies.send(News::View(rev, old.clone()))?;
        d.replies.send(News::Copy(rev, "stale".into()))?;
        d.replies.send(News::Locations(Box::new(info)))?;
        d.replies
            .send(News::View(d.app.client.current(), old.clone()))?;
        let out = d.tick(vec![]);
        assert_ne!(rev, d.app.client.current());
        assert!(
            out.platform_output
                .commands
                .iter()
                .all(|cmd| matches!(cmd, egui::OutputCommand::TextSelectionSettled(_))),
            "{route} {:?}",
            out.platform_output.commands
        );
        assert_eq!(d.app.root, root);
        assert!(d.app.paused);
        assert_eq!(d.app.selected, Some(1));
        assert_eq!(d.app.q, "fin");
        d.app.settings = true;
        d.tick(vec![]);
        for label in ["Cancel", "Forget all locations"] {
            d.app.settings = true;
            d.tick(vec![]);
            let e = invoke(&mut d, "Forget locations and index");
            d.tick(e);
            d.tick(vec![]);
            let e = invoke(&mut d, label);
            d.tick(e);
            let got = d.requests.try_iter().flatten().collect::<Vec<_>>();
            if label == "Cancel" {
                assert!(got.is_empty());
            } else {
                assert!(matches!(got.as_slice(),[Action::Forget(p)] if p==&root));
            }
        }
    }
    Ok(())
}

#[test]
fn ui_3_sec_7_confirm_recovery_without_a_loaded_root() -> TestResult {
    for accept in [false, true] {
        let mut d = start("settings");
        d.app.root.clear();
        d.app.location.clear();
        d.app.reset_page();
        d.replies.send(News::Locations(Box::new(engine::Overview {
            saved: true,
            recovery: true,
            ..Default::default()
        })))?;
        d.tick(vec![]);
        let event = invoke(&mut d, "Recover saved locations");
        d.tick(event);
        d.tick(vec![]);
        let out = d.tick(vec![]);
        assert_eq!(Desktop::focus(&out), Some("Cancel"));
        let event = invoke(&mut d, if accept { "Reset locations" } else { "Cancel" });
        d.tick(event);
        let got = d.requests.try_iter().flatten().collect::<Vec<_>>();
        if accept {
            assert!(matches!(got.as_slice(),[Action::Forget(p)] if p.as_os_str().is_empty()));
            d.replies.send(News::Forgotten)?;
            d.replies.send(News::Locations(Box::default()))?;
            d.tick(vec![]);
            assert!(!d.app.locations.info.saved && !d.app.forgetting && d.app.page.hits.is_empty());
            d.app.choose(r"C:\Fresh".into());
            assert!(
                matches!(d.requests.try_iter().flatten().next(),Some(Action::Folder(p)) if p==std::path::Path::new(r"C:\Fresh"))
            );
        } else {
            assert!(got.is_empty() && d.app.locations.info.recovery);
        }
    }
    Ok(())
}
