//! Real egui frames with a synthetic worker. No OS input, clipboard or Explorer.
use super::*;
use std::sync::mpsc::SyncSender;

pub(super) type TestResult = Result<(), Box<dyn std::error::Error>>;
pub(super) struct Desktop {
    pub(super) app: App,
    pub(super) ctx: Context,
    pub(super) requests: Receiver<Option<Action>>,
    pub(super) replies: SyncSender<News>,
}
fn key(k: Key) -> Event {
    press(k, Modifiers::NONE)
}
fn copy() -> Event {
    press(Key::C, Modifiers::CTRL | Modifiers::SHIFT)
}
// These cases describe individual strokes. Include the key-up that
// distinguishes a deliberate second Enter from auto-repeat.
fn strokes(events: Vec<Event>) -> Vec<Event> {
    let mut result = Vec::new();
    for e in events {
        let enter = matches!(
            e,
            Event::Key {
                key: Key::Enter,
                pressed: true,
                ..
            }
        );
        result.push(e);
        if enter {
            result.push(Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
    }
    result
}
impl Desktop {
    pub(super) fn new() -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let (client, requests, replies) = Client::isolated();
        let mut app = App::from_client(&ctx, client);
        app.root = "Work".into();
        app.location = "Work".into();
        app.page.hits = ["Annual", "Board", "Forecast", "Draft"]
            .map(fixture_hit)
            .to_vec();
        let mut d = Self {
            app,
            ctx,
            requests,
            replies,
        };
        d.tick(vec![]);
        d
    }
    pub(super) fn tick(&mut self, events: Vec<Event>) -> FullOutput {
        let input = RawInput {
            events,
            screen_rect: Some(rect(0., 0., 1280., 800.)),
            ..Default::default()
        };
        let ctx = &self.ctx;
        let mut out = ctx.run_ui(input, |ui| {
            self.app.receive(ctx);
            self.app.keys(ctx);
            self.app.screen(ui, Palette::new(false, false));
            self.app.settings(ctx, Palette::new(false, false));
        });
        out.textures_delta.clear();
        out
    }
    pub(super) fn act(&mut self, event: Event) -> FullOutput {
        self.tick(strokes(vec![event]));
        self.tick(vec![])
    }
    pub(super) fn focus(out: &FullOutput) -> Option<&str> {
        let u = out.platform_output.accesskit_update.as_ref()?;
        u.nodes.iter().find(|(id, _)| *id == u.focus)?.1.label()
    }
    pub(super) fn tab_to(&mut self, label: &str) -> FullOutput {
        for _ in 0..12 {
            let out = self.act(key(Key::Tab));
            if Self::focus(&out) == Some(label) {
                return out;
            }
        }
        panic!("Tab did not reach {label}")
    }
    fn actions(&self) -> Vec<(PathBuf, String, bool)> {
        self.requests
            .try_iter()
            .flatten()
            .filter_map(|a| match a {
                Action::Open(h, c, _) => Some((h.path, h.id, c)),
                _ => None,
            })
            .collect()
    }
    pub(super) fn publish(&mut self, page: Page) -> TestResult {
        self.replies
            .send(News::View(self.app.client.current(), page))?;
        self.tick(vec![]);
        Ok(())
    }
    fn check_target(&mut self, expected: &Hit, label: &str) -> TestResult {
        let out = self.tick(vec![]);
        let u = out
            .platform_output
            .accesskit_update
            .as_ref()
            .ok_or("missing tree")?;
        assert_eq!(Self::focus(&out), Some(label));
        let selected: Vec<_> = u
            .nodes
            .iter()
            .filter(|(_, n)| n.is_selected() == Some(true))
            .filter_map(|(_, n)| n.label())
            .collect();
        assert_eq!(selected, [label]);
        let path = expected.path.display().to_string();
        assert!(
            u.nodes
                .iter()
                .any(|(_, n)| n.label().or(n.value()) == Some(path.as_str())),
            "details must show {path}"
        );
        let hit = self.app.selected_hit().ok_or("missing selection")?;
        assert_eq!((&hit.id, &hit.path), (&expected.id, &expected.path));
        Ok(())
    }
}

#[test]
fn ui_2_ui_3_f1_tab_copy_before_enter() {
    let mut d = Desktop::new();
    d.tab_to("Forecast");
    d.act(copy());
    assert_eq!(
        d.actions(),
        [(fixture_hit("Forecast").path, "Forecast".into(), true)]
    );
}

#[test]
fn ui_2_f1_tab_refresh_actions() -> TestResult {
    for change in ["none", "unchanged", "insert", "rename", "twins"] {
        for action in ["copy", "Enter", "Show in Explorer", "Copy path"] {
            let mut d = Desktop::new();
            let mut target = fixture_hit("Forecast");
            let mut label = "Forecast";
            if change == "twins" {
                target = fixture_hit(r"West\Legal\รายงาน文件.txt");
                label = r"รายงาน文件.txt in Work\West\Legal";
                d.app.page.hits = vec![fixture_hit(r"East\Legal\รายงาน文件.txt"), target.clone()];
                d.tick(vec![]);
            }
            d.tab_to(label);
            let mut page = d.app.page.clone();
            match change {
                "insert" => page.hits.insert(0, fixture_hit("A")),
                "rename" => {
                    target = Hit {
                        id: target.id,
                        ..fixture_hit("ZZ")
                    };
                    label = "ZZ";
                    page.hits.remove(2);
                    page.hits.push(target.clone());
                }
                "twins" => page.hits.reverse(),
                _ => {}
            }
            if change != "none" {
                d.publish(page)?;
            }
            d.check_target(&target, label)?;
            if matches!(action, "Show in Explorer" | "Copy path") {
                // Give the action button focus directly. Tabbing across
                // intervening results would deliberately select those files.
                d.ctx.memory_mut(|m| m.request_focus(Id::unique(action)));
                let button = d.tick(vec![]);
                assert_eq!(Desktop::focus(&button), Some(action));
            }
            d.act(if action == "copy" {
                copy()
            } else {
                key(Key::Enter)
            });
            assert_eq!(
                d.actions(),
                [(
                    target.path,
                    target.id,
                    matches!(action, "copy" | "Copy path")
                )],
                "{change} {action}"
            );
        }
    }
    Ok(())
}

#[test]
fn ui_2_f1_tab_identity_loss() -> TestResult {
    for change in ["delete", "replace", "unknown"] {
        let mut d = Desktop::new();
        d.tab_to("Forecast");
        let mut page = d.app.page.clone();
        let old = page.hits.remove(2);
        if change != "delete" {
            let id = if change == "unknown" {
                String::new()
            } else {
                "replacement".into()
            };
            page.hits.insert(2, Hit { id, ..old.clone() });
        }
        for _ in 0..2 {
            d.publish(page.clone())?;
            let out = d.act(key(Key::Enter));
            d.act(copy());
            assert!(d.actions().is_empty(), "{change}");
            assert!(d.app.selected_hit().is_none());
            let u = out
                .platform_output
                .accesskit_update
                .as_ref()
                .ok_or("missing tree")?;
            for (_, n) in &u.nodes {
                assert_ne!(n.is_selected(), Some(true));
                assert!(!matches!(
                    n.label().or(n.value()),
                    Some("Show in Explorer" | "Copy path" | "Full path" | r"Work\Forecast")
                ));
            }
        }
        d.act(key(Key::ArrowDown));
        d.check_target(&fixture_hit("Annual"), "Annual")?;
        d.act(key(Key::Enter));
        assert_eq!(
            d.actions(),
            [(fixture_hit("Annual").path, "Annual".into(), false)]
        );
    }
    Ok(())
}

#[test]
fn ui_3_f1_reverse_tab_and_non_row_focus() -> TestResult {
    let mut d = Desktop::new();
    d.tab_to("Forecast");
    d.act(press(Key::Tab, Modifiers::SHIFT));
    d.check_target(&fixture_hit("Board"), "Board")?;
    for label in ["Show in Explorer", "Search filenames", "Clear"] {
        if label == "Search filenames" {
            d.act(press(Key::F, Modifiers::CTRL));
        } else {
            d.tab_to(label);
        }
        let mut page = d.app.page.clone();
        page.hits.reverse();
        d.publish(page)?;
        assert_eq!(Desktop::focus(&d.tick(vec![])), Some(label));
    }
    Ok(())
}

impl Desktop {
    fn sequence(&mut self, events: Vec<Event>, batch: bool) {
        let events = strokes(events);
        if batch {
            self.tick(events);
        } else {
            for event in events {
                self.tick(vec![event]);
            }
        }
        self.tick(vec![]);
    }
}

#[test]
fn ui_2_f2_ordered_reveal_and_copy() {
    use Key::{ArrowDown as Down, Enter};
    for batch in [true, false] {
        for row in [false, true] {
            for (events, search_target, row_target, is_copy) in [
                (vec![key(Enter), key(Down)], "Annual", "Board", false),
                (
                    vec![key(Down), key(Enter), key(Down)],
                    "Board",
                    "Forecast",
                    false,
                ),
                (
                    vec![key(Down), key(Down), key(Enter)],
                    "Forecast",
                    "Draft",
                    false,
                ),
                (vec![copy(), key(Down)], "Annual", "Board", true),
                (
                    vec![key(Down), copy(), key(Down)],
                    "Board",
                    "Forecast",
                    true,
                ),
                (
                    vec![key(Down), key(Down), copy()],
                    "Forecast",
                    "Draft",
                    true,
                ),
            ] {
                let mut d = Desktop::new();
                if row {
                    d.act(key(Down));
                }
                let target = fixture_hit(if row { row_target } else { search_target });
                d.sequence(events, batch);
                assert_eq!(
                    d.actions(),
                    [(target.path, target.id, is_copy)],
                    "batch={batch}, row={row}"
                );
            }
        }
    }
}

#[test]
fn ui_1_ui_2_f2_edit_blocks_pending_and_obsolete() -> TestResult {
    for batch in [true, false] {
        for (name, events) in [
            (
                "text then Down and Enter",
                vec![
                    Event::Text("x".into()),
                    key(Key::ArrowDown),
                    key(Key::Enter),
                ],
            ),
            ("text then copy", vec![Event::Text("x".into()), copy()]),
            (
                "paste then Enter",
                vec![Event::Paste("x".into()), key(Key::Enter)],
            ),
            (
                "IME commit then copy",
                vec![Event::Ime(ImeEvent::Commit("x".into())), copy()],
            ),
        ] {
            let mut d = Desktop::new();
            let stale = d.app.page.clone();
            d.sequence(events, batch);
            assert_eq!(d.app.q, "x", "{name}");
            let old = d.app.client.current();
            assert!(d.app.pending_query);
            assert!(d.actions().is_empty(), "{name}, batch={batch}");
            assert!(d.ctx.memory(|m| m.has_focus(Id::unique("search"))));
            d.act(Event::Text("y".into()));
            assert_eq!(d.app.q, "xy");
            d.replies.send(News::View(old, stale.clone()))?;
            d.act(copy());
            assert!(d.app.selected_hit().is_none());
            assert!(d.actions().is_empty());
            let new = fixture_hit("xy");
            d.publish(Page {
                hits: vec![new.clone()],
                ..Page::default()
            })?;
            d.replies.send(News::View(old, stale))?;
            d.tick(vec![]);
            assert!(d.actions().is_empty(), "replayed refusal");
            d.act(copy());
            d.act(key(Key::Enter));
            assert_eq!(
                d.actions(),
                [
                    (new.path.clone(), new.id.clone(), true),
                    (new.path, new.id, false)
                ]
            );
        }
    }
    Ok(())
}

#[test]
fn ui_1_f2_action_on_each_side_of_an_edit() {
    for batch in [true, false] {
        let mut d = Desktop::new();
        d.sequence(
            vec![key(Key::Enter), Event::Text("文件".into()), copy()],
            batch,
        );
        assert_eq!(
            d.actions(),
            [(fixture_hit("Annual").path, "Annual".into(), false)]
        );
        assert_eq!(d.app.q, "文件");
        let mut d = Desktop::new();
        d.app.q = "รายงาน".into();
        d.act(press(Key::F, Modifiers::CTRL));
        d.sequence(
            vec![key(Key::Backspace), key(Key::ArrowDown), key(Key::Enter)],
            batch,
        );
        assert!(d.app.q.is_empty());
        assert!(d.actions().is_empty());
    }
}
#[test]
fn ui_2_f2_independent_presses_and_widget_activation() {
    let mut d = Desktop::new();
    d.sequence(
        vec![
            key(Key::Enter),
            key(Key::ArrowDown),
            copy(),
            key(Key::ArrowDown),
            key(Key::Enter),
        ],
        true,
    );
    let targets = d.actions();
    let expected = ["Annual", "Board", "Forecast"].map(|name| {
        let hit = fixture_hit(name);
        (hit.path, hit.id, name == "Board")
    });
    assert_eq!(targets, expected);
    d.act(press(Key::F, Modifiers::CTRL));
    d.tab_to("Clear");
    d.act(key(Key::Enter));
    assert!(d.app.pending_query);
    assert!(d.actions().is_empty());
}

#[test]
fn ui_1_f2_folder_submission_owns_enter() {
    let mut d = Desktop::new();
    d.act(press(Key::L, Modifiers::CTRL));
    d.act(Event::Text("New".into()));
    d.act(key(Key::Enter));
    let mut actions = d.requests.try_iter().flatten();
    assert!(
        matches!(actions.next(), Some(Action::Folder(path)) if path==std::path::Path::new("New"))
    );
    assert!(actions.next().is_none());
    assert!(d.app.selected_hit().is_none());
}

#[test]
fn ui_2_f2_noop_edit_and_action_buttons() {
    let mut d = Desktop::new();
    d.sequence(
        vec![key(Key::Backspace), key(Key::ArrowDown), key(Key::Enter)],
        true,
    );
    assert_eq!(
        d.actions(),
        [(fixture_hit("Board").path, "Board".into(), false)]
    );
    for (label, name, copy) in [
        ("Show in Explorer", "Board", false),
        ("Copy path", "Forecast", true),
    ] {
        d.ctx.memory_mut(|m| m.request_focus(Id::unique(label)));
        d.tick(vec![]);
        d.sequence(vec![key(Key::Enter), key(Key::ArrowDown)], true);
        assert_eq!(d.actions(), [(fixture_hit(name).path, name.into(), copy)]);
    }
}
