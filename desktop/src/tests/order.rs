//! Action expectations are explicit. A separate-frame run is not an oracle.
use super::keyboard::{Desktop, TestResult};
use super::*;

#[path = "focus.rs"]
mod focus;
#[path = "interaction.rs"]
mod interaction;
#[path = "space.rs"]
mod space;

const SEARCH: &str = "Search filenames";

pub(super) fn stroke(name: &str) -> Vec<Event> {
    let (k, m) = match name {
        "x" => (Key::X, Modifiers::NONE),
        "Down" => (Key::ArrowDown, Modifiers::NONE),
        "Tab" => (Key::Tab, Modifiers::NONE),
        "BackTab" => (Key::Tab, Modifiers::SHIFT),
        "Enter" => (Key::Enter, Modifiers::NONE),
        "Copy" => (Key::C, Modifiers::CTRL | Modifiers::SHIFT),
        "Find" => (Key::F, Modifiers::CTRL),
        "Location" => (Key::L, Modifiers::CTRL),
        "Esc" => (Key::Escape, Modifiers::NONE),
        _ => panic!("unknown stroke {name}"),
    };
    let mut events = vec![press(k, m)];
    if k == Key::X {
        events.push(Event::Text("x".into()));
    }
    events.push(Event::Key {
        key: k,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: m,
    });
    events
}

fn start(at: &str) -> Desktop {
    let mut d = Desktop::new();
    d.app.root = r"C:\Work".into();
    d.app.location = r"C:\Work".into();
    for h in &mut d.app.page.hits {
        h.path = d.app.root.join(&h.name);
    }
    d.app.q = "fin".into();
    d.tick(vec![]);
    match at {
        "row" => {
            d.act(press(Key::ArrowDown, Modifiers::NONE));
        }
        "folder" => {
            d.act(press(Key::L, Modifiers::CTRL));
        }
        "search" | "settings" => {
            d.act(press(Key::F, Modifiers::CTRL));
            d.app.settings = at == "settings";
            d.tick(vec![]);
        }
        label => {
            d.tab_to(label);
        }
    }
    assert!(d.requests.try_iter().flatten().next().is_none());
    d
}

fn requests(d: &Desktop) -> Vec<String> {
    d.requests
        .try_iter()
        .flatten()
        .map(|a| match a {
            Action::Open(h, c, _) => {
                format!("{} {}", if c { "copy" } else { "reveal" }, h.path.display())
            }
            Action::Folder(p) => format!("folder {}", p.display()),
            _ => panic!("unexpected non-file command"),
        })
        .collect()
}

fn check(
    at: &str,
    keys: &[&str],
    target: &[&str],
    query: &str,
    focus: &str,
    selected: Option<&str>,
) -> TestResult {
    let mut differences = Vec::new();
    for split in 0..(1usize << (keys.len() - 1)) {
        let mut d = start(at);
        let previous = d.app.client.current();
        let old = d.app.page.clone();
        let mut events = Vec::new();
        for (i, name) in keys.iter().enumerate() {
            events.extend(stroke(name));
            if split & (1 << i) != 0 || i + 1 == keys.len() {
                d.tick(std::mem::take(&mut events));
            }
        }
        let out = d.tick(vec![]);
        let observed = requests(&d);
        let u = out
            .platform_output
            .accesskit_update
            .as_ref()
            .ok_or("missing tree")?;
        let chosen: Vec<_> = u
            .nodes
            .iter()
            .filter(|(_, n)| n.is_selected() == Some(true))
            .filter_map(|(_, n)| n.label())
            .collect();
        let details: Vec<_> = u
            .nodes
            .iter()
            .filter_map(|(_, n)| n.label().or(n.value()))
            .filter(|s| s.starts_with(r"C:\Work\"))
            .collect();
        let wanted = selected.map(|s| format!(r"C:\Work\{s}"));
        let path = d.app.selected_hit().and_then(|h| h.path.to_str());
        let focused = Desktop::focus(&out);
        let actual = (
            &observed,
            d.app.q.as_str(),
            focused,
            path,
            &chosen,
            &details,
        );
        if observed != target
            || d.app.q != query
            || focused != Some(focus)
            || path != wanted.as_deref()
            || chosen != selected.as_slice()
            || details.first().copied() != wanted.as_deref()
            || details.iter().any(|p| Some(*p) != wanted.as_deref())
            || d.app.settings != (at == "settings")
        {
            differences.push(format!("{at} {keys:?} split={split:02b} got={actual:?} expected=({target:?},{query:?},{focus},{wanted:?})"));
        }
        if selected.is_none() {
            if d.app.client.current() != previous {
                d.replies.send(News::View(previous, old.clone()))?;
                d.tick(vec![]);
                if d.app.selected_hit().is_some() {
                    differences.push("late page actionable".into());
                }
            }
            d.publish(Page {
                hits: vec![fixture_hit("Fresh")],
                ..Page::default()
            })?;
            d.tick(vec![]);
            if !requests(&d).is_empty() {
                differences.push("request replayed on publication".into());
            }
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
    Ok(())
}

macro_rules! case {
    ($name:ident, $at:expr, [$($key:expr),+], [$($req:expr),*], $q:expr, $focus:expr, $hit:expr) => {
        #[test]
        fn $name() -> TestResult { check($at, &[$($key),+], &[$($req),*], $q,$focus,$hit) }
    }
}
case!(
    ui_2_f2_tab_enter,
    "row",
    ["Tab", "Enter"],
    [r"reveal C:\Work\Forecast"],
    "fin",
    "Forecast",
    Some("Forecast")
);
case!(
    ui_2_f2_reverse_enter,
    "row",
    ["BackTab", "Enter"],
    [r"reveal C:\Work\Annual"],
    "fin",
    "Annual",
    Some("Annual")
);
case!(
    ui_2_f2_tab_copy,
    "row",
    ["Tab", "Copy"],
    [r"copy C:\Work\Forecast"],
    "fin",
    "Forecast",
    Some("Forecast")
);
case!(
    ui_1_f2_tab_clear,
    "search",
    ["Tab", "Enter"],
    [],
    "",
    SEARCH,
    None
);
case!(
    ui_1_f2_find_edit,
    "row",
    ["Find", "x", "Enter"],
    [],
    "x",
    SEARCH,
    None
);
case!(
    ui_1_f2_edit_escape,
    "search",
    ["x", "Enter", "Esc"],
    [],
    "",
    SEARCH,
    None
);
case!(
    ui_1_f2_folder_find,
    "folder",
    ["x", "Enter", "Find"],
    ["folder x"],
    "fin",
    SEARCH,
    None
);
case!(
    ui_1_f2_folder_down,
    "folder",
    ["x", "Enter", "Down"],
    ["folder x"],
    "fin",
    SEARCH,
    None
);
case!(
    ui_1_f2_folder_copy,
    "folder",
    ["x", "Enter", "Copy"],
    ["folder x"],
    "fin",
    SEARCH,
    None
);
case!(
    ui_1_f2_clear_down,
    "Clear",
    ["Enter", "Down"],
    [],
    "",
    SEARCH,
    None
);
case!(
    ui_1_f2_clear_copy,
    "Clear",
    ["Enter", "Copy"],
    [],
    "",
    SEARCH,
    None
);
case!(
    ui_2_f2_button_to_folder,
    "Show in Explorer",
    ["Location", "Enter"],
    [r"folder C:\Work"],
    "fin",
    SEARCH,
    None
);
case!(
    ui_3_f2_settings_enter,
    "settings",
    ["Enter"],
    [],
    "fin",
    SEARCH,
    Some("Annual")
);

#[test]
fn ui_2_f2_batch_limit_and_cancellation() -> TestResult {
    const N: usize = crate::keyboard::MAX_STEPS;
    for count in [N, N + 1] {
        let mut d = start("search");
        let mut events: Vec<_> = (1..count).flat_map(|_| stroke("Down")).collect();
        events.extend(stroke("Enter"));
        d.tick(events);
        if count == N {
            assert_eq!(requests(&d), [r"reveal C:\Work\Draft"]);
        } else {
            assert!(requests(&d).is_empty());
        }
        d.publish(Page {
            hits: vec![fixture_hit("New")],
            ..Page::default()
        })?;
        assert!(requests(&d).is_empty());
    }
    let mut d = start("row");
    let mut events = stroke("Tab");
    events.extend(stroke("Copy"));
    events.push(Event::WindowFocused(false));
    events.push(Event::WindowFocused(true));
    d.tick(events);
    d.tick(vec![]);
    assert!(requests(&d).is_empty());
    // Simulate egui aborting the multipass update after its first pass.
    d.ctx
        .options_mut(|o| o.max_passes = std::num::NonZeroUsize::MIN);
    d.tick([stroke("Tab"), stroke("Enter")].concat());
    d.tick(vec![]);
    assert!(requests(&d).is_empty());
    Ok(())
}

#[test]
fn ui_1_f2_publication_between_passes() {
    let mut d = start("row");
    let input = RawInput {
        events: [stroke("Find"), stroke("x"), stroke("Enter")].concat(),
        screen_rect: Some(rect(0., 0., 1280., 800.)),
        ..Default::default()
    };
    let mut sent = false;
    let ctx = d.ctx.clone();
    let mut out = ctx.run_ui(input, |ui| {
        d.app.receive(&ctx);
        d.app.keys(&ctx);
        let p = Palette::new(false, false);
        d.app.screen(ui, p);
        d.app.settings(&ctx, p);
        if !sent && d.app.q == "x" {
            sent = d
                .replies
                .send(News::View(
                    d.app.client.current(),
                    Page {
                        hits: vec![fixture_hit("x")],
                        ..Page::default()
                    },
                ))
                .is_ok();
        }
    });
    out.textures_delta.clear();
    assert!(sent && d.app.pending_query);
    d.tick(vec![]);
    assert!(requests(&d).is_empty());
    d.tick(stroke("Enter"));
    assert_eq!(requests(&d), [r"reveal Work\x"]);
}

#[test]
fn ui_1_f2_focus_text_and_commands() {
    for text in [" ", "文件", "รายงาน"] {
        let mut d = start("row");
        let mut events = stroke("Find");
        events.push(Event::Text(text.into()));
        events.extend(stroke("Copy"));
        d.tick(events);
        assert_eq!(d.app.q, text);
        assert!(requests(&d).is_empty());
    }
    let mut d = start("search");
    d.tick(
        [
            stroke("Enter"),
            stroke("Down"),
            stroke("Copy"),
            stroke("Tab"),
            stroke("Enter"),
        ]
        .concat(),
    );
    assert_eq!(
        requests(&d),
        [
            r"reveal C:\Work\Annual",
            r"copy C:\Work\Board",
            r"reveal C:\Work\Forecast"
        ]
    );
}
