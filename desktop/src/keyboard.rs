//! Keep native input order across egui focus changes within one update.
use eframe::egui::{Context, Event, Id, Key, Modifiers, Plugin, RawInput, Ui, accesskit};
use std::collections::VecDeque;
use std::num::NonZeroUsize;

// A step is a run of ordinary edits or one command. egui processes Tab and
// Escape before any widget runs, so splitting inside App::keys is too late.
// https://docs.rs/egui/0.38.1/egui/trait.Plugin.html#method.input_hook
// https://docs.rs/egui/0.38.1/src/egui/context.rs.html
pub(super) const MAX_STEPS: usize = 32;

#[derive(Default)]
pub(super) struct Keyboard {
    steps: VecDeque<Vec<Event>>,
    remaining: usize,
}

fn command(event: &Event) -> Option<bool> {
    match event {
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => Some(
            matches!(
                key,
                Key::Tab
                    | Key::Escape
                    | Key::Enter
                    | Key::Space
                    | Key::ArrowDown
                    | Key::ArrowUp
                    | Key::PageDown
                    | Key::PageUp
                    | Key::F5
            ) || (matches!(key, Key::F | Key::L) && modifiers.matches_logically(Modifiers::CTRL))
                || (*key == Key::C
                    && modifiers.matches_logically(Modifiers::CTRL | Modifiers::SHIFT)),
        ),
        Event::PointerButton { .. } => Some(true),
        Event::AccessKitActionRequest(r)
            if matches!(
                r.action,
                accesskit::Action::Click | accesskit::Action::Focus
            ) =>
        {
            Some(true)
        }
        Event::AccessKitActionRequest(r)
            if matches!(
                r.action,
                eframe::egui::accesskit::Action::SetValue
                    | eframe::egui::accesskit::Action::ReplaceSelectedText
            ) =>
        {
            Some(false)
        }
        Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Copy | Event::Ime(_) => Some(false),
        _ => None,
    }
}

// Cancel activation, not button-up processing. Forget the in-flight gesture
// before egui evaluates the release, so it cannot close a click or a pair.
// https://docs.rs/egui/0.38.1/src/egui/input_state/mod.rs.html
fn cancel(ctx: &Context, input: &mut RawInput, background: bool) {
    ctx.input_mut(|i| {
        if i.pointer.any_down() {
            i.pointer = Default::default();
        }
    });
    input.events.retain(|e| match e {
        Event::PointerButton { pressed, .. } => !pressed,
        Event::AccessKitActionRequest(r) => {
            background
                && r.action == accesskit::Action::SetValue
                && r.target_tree == accesskit::TreeId::ROOT
                && r.target_node == Id::unique("search").accesskit_id()
                && matches!(r.data, Some(accesskit::ActionData::Value(_)))
        }
        _ => command(e).is_none(),
    });
}

fn file_button(ctx: &Context) -> bool {
    ctx.memory(|m| {
        m.has_focus(Id::unique("Show in Explorer")) || m.has_focus(Id::unique("Copy path"))
    })
}

impl Keyboard {
    fn split(&mut self, ctx: &Context, input: &mut RawInput, budget: usize) -> usize {
        let mut last = None;
        let mut boundaries = Vec::new();
        // A focus transfer's destination is unknown until egui has drawn it.
        // Resolve ambiguous Space/text runs when delivering that step.
        let mut may_activate = file_button(ctx);
        let mut held = ctx.input(|i| i.key_down(Key::Space));
        for (index, event) in input.events.iter().enumerate() {
            // Only a space actually paired with Space belongs to that key.
            if matches!(event, Event::Text(s) if s==" ")
                && matches!(
                    input.events.get(index.wrapping_sub(1)),
                    Some(Event::Key {
                        key: Key::Space,
                        pressed: true,
                        ..
                    })
                )
            {
                continue;
            }
            match event {
                Event::Key {
                    key: Key::Space,
                    pressed,
                    ..
                } => {
                    // Repeat is derived later by egui. Keep repeated downs in
                    // the current step so one long hold cannot exhaust it.
                    let repeat = held && *pressed;
                    held = *pressed;
                    if repeat {
                        continue;
                    }
                }
                Event::Key {
                    key: Key::Tab,
                    pressed: true,
                    ..
                }
                | Event::PointerButton { .. } => may_activate = false,
                Event::AccessKitActionRequest(r)
                    if matches!(
                        r.action,
                        accesskit::Action::Click | accesskit::Action::Focus
                    ) =>
                {
                    may_activate = false;
                }
                Event::Key {
                    key: Key::F | Key::L,
                    pressed: true,
                    modifiers,
                    ..
                } if modifiers.matches_logically(Modifiers::CTRL) => may_activate = false,
                _ => {}
            }
            // Keep long runs of keyboard text in editors in a single step.
            let typed_space = matches!(
                event,
                Event::Key {
                    key: Key::Space,
                    pressed: true,
                    ..
                }
            ) && matches!(input.events.get(index+1),Some(Event::Text(s)) if s==" ");
            if let Some(next) = command(event) {
                let next = next && (!typed_space || may_activate);
                if last.is_some_and(|previous| previous || next) {
                    if boundaries.len() + 1 >= budget {
                        // No partial dispatch, especially no Enter after a lost edit.
                        self.steps.clear();
                        cancel(ctx, input, false);
                        return 0;
                    }
                    boundaries.push(index);
                }
                last = Some(next);
            }
        }
        // Move the suffix, never duplicate events or break up IME edits.
        let remaining = budget - 1 - boundaries.len();
        for i in boundaries.into_iter().rev() {
            self.steps.push_front(input.events.split_off(i));
        }
        remaining
    }
}

impl Plugin for Keyboard {
    fn debug_name(&self) -> &'static str {
        "Atlas keyboard"
    }

    fn setup(&mut self, ctx: &Context) {
        // Allow a settling pass after each focus transfer. This is a ceiling,
        // not a request to redraw for each character.
        ctx.options_mut(|o| {
            o.max_passes = NonZeroUsize::new(2 * MAX_STEPS + 2).unwrap_or(NonZeroUsize::MIN)
        });
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        let first = ctx.current_pass_index() == 0;
        if first || !input.events.is_empty() {
            // An interrupted update must never carry work into a later one.
            self.steps.clear();
        }
        if !input.focused
            || input
                .events
                .iter()
                .any(|e| matches!(e, Event::WindowFocused(false)))
        {
            self.steps.clear();
            cancel(ctx, input, !input.focused);
            return;
        }
        if first {
            self.remaining = self.split(ctx, input, MAX_STEPS);
        } else if let Some(step) = self.steps.pop_front() {
            input.events = step;
            if file_button(ctx)
                && input.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key {
                            key: Key::Space,
                            pressed: true,
                            ..
                        }
                    )
                })
            {
                self.remaining = self.split(ctx, input, self.remaining + 1);
            }
        }
        // Backward Tab takes effect at the next begin_pass. A submitted
        // editor or Clear can request search focus after it was drawn.
        if input.events.iter().any(|e| {
            matches!(
                e,
                Event::Key {
                    key: Key::Tab | Key::Enter,
                    pressed: true,
                    ..
                }
            )
        }) {
            self.steps.push_front(Vec::new());
        }
    }

    fn on_begin_pass(&mut self, ui: &mut Ui) {
        // egui derives repeat from held keys even if the backend omits the flag.
        // Filter before both application shortcuts and widget activation.
        ui.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(
                    e,
                    Event::Key {
                        key,
                        pressed: true,
                        repeat: true,
                        ..
                    } if matches!(key,Key::Enter|Key::Space)
                )
            })
        });
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        if !self.steps.is_empty() {
            ui.ctx().request_discard("Process the next input step");
        }
    }
}
