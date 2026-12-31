//! Explicit editor destinations and row intent during publication (M3).
use super::*;

const FOLDER: &str = "Local folder path";
const NEW: &str = r"C:\New";
const ROOT: &str = r"C:\Work";

fn board(change: &str) -> Result<Desktop, Box<dyn std::error::Error>> {
    let mut d = start("row");
    assert_eq!(Desktop::focus(&d.tick(vec![])), Some("Board"));
    if change != "none" {
        let mut page = d.app.page.clone();
        if change == "insert" {
            let mut a = fixture_hit("A");
            a.path = d.app.root.join("A");
            page.hits.insert(0, a);
        }
        d.replies.send(News::View(d.app.client.current(), page))?;
    }
    Ok(d)
}

fn state(
    d: &mut Desktop,
    focus: &str,
    q: &str,
    folder: &str,
    selected: Option<&str>,
) -> TestResult {
    for _ in 0..2 {
        let out = d.tick(vec![]);
        let tree = out
            .platform_output
            .accesskit_update
            .as_ref()
            .ok_or("tree")?;
        assert_eq!(Desktop::focus(&out), Some(focus));
        assert!(!d.app.focus_row && !d.app.folder_focus && !d.app.focus);
        if [FOLDER, SEARCH].contains(&focus) {
            assert!(!d.app.restore_row);
        }
        assert_eq!(d.app.root, std::path::Path::new(ROOT));
        assert_eq!(d.app.q, q);
        assert_eq!(d.app.location, folder);
        for (id, value) in [("scope", folder), ("search", q)] {
            let field = tree
                .nodes
                .iter()
                .find(|(n, _)| *n == Id::unique(id).accesskit_id())
                .ok_or("field")?;
            assert_eq!(field.1.value().unwrap_or_default(), value);
        }
        let chosen: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.is_selected() == Some(true))
            .filter_map(|(_, n)| n.label())
            .collect();
        assert_eq!(chosen, selected.as_slice());
        let path = selected.map(|s| d.app.root.join(s));
        assert_eq!(d.app.selected_hit().map(|h| &h.path), path.as_ref());
        let details: Vec<_> = tree
            .nodes
            .iter()
            .filter_map(|(_, n)| n.label().or(n.value()))
            .filter(|s| s.starts_with(r"C:\Work\"))
            .collect();
        // A label and its inline text run may expose the same full path.
        let wanted = path.as_ref().and_then(|p| p.to_str());
        assert_eq!(details.first().copied(), wanted);
        assert!(details.iter().all(|s| Some(*s) == wanted));
    }
    Ok(())
}

#[test]
fn ui_1_ui_2_m3_shortcuts_at_publication() -> TestResult {
    for change in ["none", "unchanged", "insert"] {
        let first = if change == "insert" { "A" } else { "Annual" };
        let first_copy = format!(r"copy C:\Work\{first}");
        for (keys, focus, q, folder, selected, expected) in [
            (
                &["Location", NEW, "Enter"][..],
                SEARCH,
                "fin",
                NEW,
                None,
                Some(r"folder C:\New"),
            ),
            (
                &["Location", "Tab", "Copy"],
                "Choose folder",
                "fin",
                ROOT,
                Some("Board"),
                Some(r"copy C:\Work\Board"),
            ),
            (
                &["Location", NEW, "Tab", "Copy"],
                "Choose folder",
                "fin",
                ROOT,
                Some("Board"),
                Some(r"copy C:\Work\Board"),
            ),
            (&["Find", "new", "Enter"], SEARCH, "new", ROOT, None, None),
            (&["Find", "new", "Copy"], SEARCH, "new", ROOT, None, None),
            (
                &["Find", "Tab", "Tab", "Copy"],
                first,
                "fin",
                ROOT,
                Some(first),
                Some(first_copy.as_str()),
            ),
            (
                &["Tab", "Copy"],
                "Forecast",
                "fin",
                ROOT,
                Some("Forecast"),
                Some(r"copy C:\Work\Forecast"),
            ),
            (
                &["BackTab", "Enter"],
                "Annual",
                "fin",
                ROOT,
                Some("Annual"),
                Some(r"reveal C:\Work\Annual"),
            ),
            (
                &["Down", "Enter"],
                "Forecast",
                "fin",
                ROOT,
                Some("Forecast"),
                Some(r"reveal C:\Work\Forecast"),
            ),
            (&["Esc", "Enter"], SEARCH, "", ROOT, None, None),
        ] {
            for cuts in 0..1usize << (keys.len() - 1) {
                let mut d = board(change)?;
                let stale = d.app.page.clone();
                let old = d.app.client.current();
                let mut batch = Vec::new();
                for (i, key) in keys.iter().enumerate() {
                    if *key == NEW || *key == "new" {
                        batch.push(Event::Text((*key).into()));
                    } else {
                        batch.extend(stroke(key));
                    }
                    if cuts >> i & 1 == 1 || i + 1 == keys.len() {
                        d.tick(std::mem::take(&mut batch));
                        if i == 0 && matches!(*key, "Find" | "Location") {
                            assert!(!d.app.focus_row && !d.app.restore_row, "{change} {key}");
                            state(
                                &mut d,
                                if *key == "Find" { SEARCH } else { FOLDER },
                                "fin",
                                ROOT,
                                Some("Board"),
                            )?;
                        }
                        if *key == NEW {
                            state(&mut d, FOLDER, "fin", NEW, Some("Board"))?;
                        }
                    }
                }
                let got = requests(&d);
                assert_eq!(got, expected.as_slice(), "{change} {keys:?} mask={cuts}");
                state(&mut d, focus, q, folder, selected)?;
                assert!(requests(&d).is_empty());
                if q != "fin" {
                    assert!(d.app.pending_query);
                    d.replies.send(News::View(old, stale))?;
                    d.tick(vec![]);
                    assert!(d.app.selected_hit().is_none());
                    d.publish(Page {
                        hits: vec![fixture_hit("Fresh")],
                        ..Default::default()
                    })?;
                    assert_eq!(Desktop::focus(&d.tick(vec![])), Some(SEARCH));
                    assert!(requests(&d).is_empty());
                }
            }
        }
    }
    Ok(())
}

#[test]
fn ui_1_m3_cancel_picker_at_publication() -> TestResult {
    for change in ["none", "unchanged", "insert"] {
        for action in ["Copy", "Enter"] {
            for batch in [false, true] {
                let mut d = board(change)?;
                let (tx, rx) = std::sync::mpsc::channel();
                d.app.picker = Some(rx);
                tx.send(Ok(None))?;
                d.tick(vec![]);
                state(&mut d, SEARCH, "fin", ROOT, Some("Board"))?;
                assert!(requests(&d).is_empty());
                let mut edit = vec![Event::Text("ไทย文件".into())];
                if !batch {
                    d.tick(std::mem::take(&mut edit));
                }
                edit.extend(stroke(action));
                d.tick(edit);
                state(&mut d, SEARCH, "ไทย文件", ROOT, None)?;
                assert!(d.app.pending_query);
                d.publish(Page::default())?;
                d.tick(vec![]);
                assert!(requests(&d).is_empty());
            }
        }
    }
    Ok(())
}

#[test]
fn ui_2_m3_rename_then_loss_and_editor_focus() -> TestResult {
    for (id, field) in [("search", SEARCH), ("scope", FOLDER)] {
        for change in ["none", "unchanged", "insert"] {
            let mut d = board(change)?;
            d.tick(vec![Event::AccessKitActionRequest(
                accesskit::ActionRequest {
                    action: accesskit::Action::Focus,
                    target_tree: accesskit::TreeId::ROOT,
                    target_node: Id::unique(id).accesskit_id(),
                    data: None,
                },
            )]);
            state(&mut d, field, "fin", ROOT, Some("Board"))?;
            let mut renamed = d.app.page.clone();
            let file = renamed
                .hits
                .iter_mut()
                .find(|h| h.name == "Board")
                .ok_or("fixture")?;
            file.name = "Now".into();
            file.path = d.app.root.join("Now");
            d.publish(renamed.clone())?;
            state(&mut d, field, "fin", ROOT, Some("Now"))?;
            renamed.hits.retain(|h| h.name != "Now");
            d.publish(renamed)?;
            state(&mut d, field, "fin", ROOT, None)?;
            d.tick(stroke("Copy"));
            d.tick(vec![]);
            assert!(requests(&d).is_empty());
        }
    }
    Ok(())
}

#[test]
fn ui_2_m3_row_click_then_rename_and_loss() -> TestResult {
    for change in ["none", "unchanged", "insert"] {
        let mut d = board(change)?;
        let id = draw::row_id(d.app.page.hits.get(2).ok_or("Forecast")?);
        let pos = d
            .ctx
            .read_response(id)
            .ok_or("visible Forecast")?
            .rect
            .center();
        let mut batch = vec![Event::PointerMoved(pos)];
        batch.extend([true, false].map(|pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        }));
        d.tick(batch);
        state(&mut d, "Forecast", "fin", ROOT, Some("Forecast"))?;
        let mut page = d.app.page.clone();
        let h = page
            .hits
            .iter_mut()
            .find(|h| h.name == "Forecast")
            .ok_or("Forecast")?;
        h.name = "Later".into();
        h.path = d.app.root.join("Later");
        d.publish(page.clone())?;
        state(&mut d, "Later", "fin", ROOT, Some("Later"))?;
        d.tick(stroke("Enter"));
        assert_eq!(requests(&d), [r"reveal C:\Work\Later"]);
        page.hits.retain(|h| h.name != "Later");
        d.publish(page.clone())?;
        d.publish(page)?;
        d.tick([stroke("Enter"), stroke("Copy")].concat());
        d.tick(vec![]);
        assert!(d.app.selected_hit().is_none() && requests(&d).is_empty());
    }
    Ok(())
}

#[test]
fn ui_4_restore_after_refresh_without_file_action() -> TestResult {
    let mut d = board("insert")?;
    d.app.receive(&d.ctx);
    d.app.summon(&d.ctx, true);
    state(&mut d, SEARCH, "fin", ROOT, Some("Board"))?;
    d.app.forget_scope = Some(d.app.root.clone());
    d.app.summon(&d.ctx, true);
    assert!(d.app.forget_scope.is_some() && !d.app.focus);
    d.app.forget_scope = None;
    let (_tx, rx) = std::sync::mpsc::channel();
    d.app.picker = Some(rx);
    d.app.summon(&d.ctx, true);
    assert!(!d.app.focus);
    d.app.picker = None;
    d.app.summon(&d.ctx, false);
    assert!(d.app.status.contains("Switch to Atlas") && !d.app.focus);
    assert!(requests(&d).is_empty());
    Ok(())
}

#[test]
fn ui_2_rename_concurrent_tab() -> TestResult {
    for (tab, want) in [("Tab", "Forecast"), ("BackTab", "Annual")] {
        let mut d = board("none")?;
        let mut page = d.app.page.clone();
        let h = page.hits.get_mut(1).ok_or("Board")?;
        h.name = "Bravo".into();
        h.path = d.app.root.join("Bravo");
        d.replies.send(News::View(d.app.client.current(), page))?;
        d.tick([stroke(tab), stroke("Copy")].concat());
        assert_eq!(requests(&d), [format!(r"copy C:\Work\{want}")]);
        state(&mut d, want, "fin", ROOT, Some(want))?;
    }
    Ok(())
}
