use super::*;

fn spaces(count: usize, paired: bool) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..count {
        events.push(press(Key::Space, Modifiers::NONE));
        if paired {
            events.push(Event::Text(" ".into()));
        }
    }
    events.push(Event::Key {
        key: Key::Space,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    events
}

fn exercise(held: usize, taps: usize) {
    for (label, op) in [("Show in Explorer", "reveal"), ("Copy path", "copy")] {
        for paired in [true, false] {
            for split in [false, true] {
                let mut d = start(label);
                let events: Vec<_> = (0..taps).flat_map(|_| spaces(held, paired)).collect();
                if split {
                    for e in events {
                        d.tick(vec![e]);
                    }
                } else {
                    d.tick(events);
                }
                d.tick(vec![]);
                d.tick(vec![]);
                assert_eq!(
                    requests(&d),
                    vec![format!(r"{op} C:\Work\Draft"); taps],
                    "{label} paired={paired} split={split} taps={taps} held={held}"
                );
                d.tick(spaces(1, paired));
                assert_eq!(requests(&d), [format!(r"{op} C:\Work\Draft")]);
            }
        }
    }
}

#[test]
fn ui_2_f2_held_space() {
    exercise(6, 1);
    let mut d = start("Copy path");
    d.tick(spaces(45, true));
    assert_eq!(requests(&d), [r"copy C:\Work\Draft"]);
}

#[test]
fn ui_2_f2_distinct_space_presses() {
    exercise(1, 2);
    exercise(2, 3);
    let mut d = start("Show in Explorer");
    d.tick([stroke("Tab"), spaces(2, true), spaces(1, true)].concat());
    assert_eq!(requests(&d), [r"copy C:\Work\Draft"; 2]);
}

#[test]
fn ui_2_f2_space_edits_and_bound() {
    for at in ["search", "folder"] {
        let mut d = start(at);
        let mut events = vec![Event::Text("one".into())];
        events.extend(spaces(3, true));
        for _ in 0..40 {
            events.extend(spaces(1, true));
            events.push(Event::Text("two".into()));
        }
        d.tick(events);
        d.tick(vec![]);
        let value = if at == "search" {
            &d.app.q
        } else {
            &d.app.location
        };
        assert!(
            value.contains(&format!("one   {}", " two".repeat(40))),
            "{value}"
        );
        assert!(requests(&d).is_empty());
    }
    let mut d = start("Copy path");
    d.tick((0..33).flat_map(|_| spaces(1, true)).collect());
    d.tick(vec![]);
    assert!(requests(&d).is_empty());
    d.tick(spaces(1, true));
    assert_eq!(requests(&d), [r"copy C:\Work\Draft"]);
}

// Assignment 020. Real egui frames, no Windows input.
fn words() -> Vec<Event> {
    let mut e = Vec::new();
    for i in 0..40 {
        if i != 0 {
            e.extend(spaces(1, true));
        }
        e.push(Event::Text("word".into()));
    }
    e
}
#[test]
fn ui_1_multiword_after_focus_change() {
    for mouse in [false, true] {
        let mut d = if mouse { start("row") } else { start("Clear") };
        let mut e = if mouse {
            let p = d
                .ctx
                .read_response(Id::unique("search"))
                .map(|x| x.rect.center())
                .unwrap_or_default();
            let mut e = vec![Event::PointerMoved(p)];
            e.extend([true, false].map(|pressed| Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }));
            e
        } else {
            stroke("BackTab")
        };
        e.extend(words());
        d.tick(e);
        d.tick(vec![]);
        assert_eq!(d.app.q.matches("word").count(), 40);
        assert!(requests(&d).is_empty());
    }
}
#[test]
fn ui_2_held_space_never_activates_tab_destination() {
    for before in [true, false] {
        let mut d = start("Show in Explorer");
        d.tick(stroke("BackTab"));
        d.tick(vec![]);
        let mut held = spaces(1, true);
        let up = held.pop();
        d.tick(held.clone());
        assert!(requests(&d).is_empty());
        let e = if before {
            [held, stroke("Tab")].concat()
        } else {
            [stroke("Tab"), held].concat()
        };
        d.tick(e);
        d.tick(up.into_iter().collect());
        d.tick(vec![]);
        assert!(requests(&d).is_empty());
    }
}
