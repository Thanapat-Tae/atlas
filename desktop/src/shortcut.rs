//! UI-4. Only Ctrl+Shift plus one letter is assignable. Keep Atlas Copy local.
use super::*;
use atlas::session;
use windows::hotkey::Native;

pub trait Backend {
    fn register(&mut self, key: u8) -> bool;
    fn release(&mut self, key: u8) -> bool;
    fn save(&mut self, key: u8) -> bool;
}

pub(super) struct Binding<B: Backend = Native> {
    pub(super) backend: B,
    active: u8,
    desired: u8,
    pub panel: bool,
    recording: bool,
    message: &'static str,
}

fn allowed(key: u8) -> bool {
    key.is_ascii_uppercase() && key != b'C'
}

impl<B: Backend> Binding<B> {
    fn load(backend: B, key: u8) -> Self {
        let mut this = Self {
            backend,
            active: 0,
            desired: key,
            panel: false,
            recording: false,
            message: "",
        };
        this.apply(key, false);
        this
    }
    fn apply(&mut self, key: u8, save: bool) {
        self.recording = false;
        if key != 0 && !allowed(key) {
            self.message = "Use Ctrl+Shift and a letter except C.";
            return;
        }
        let old = self.active;
        if key != old && key != 0 && !self.backend.register(key) {
            self.message = "Shortcut unavailable. Try another or retry.";
            return;
        }
        if save && !self.backend.save(key) {
            if key != old && key != 0 {
                self.backend.release(key);
            }
            self.message = "Could not save. Check local storage.";
            return;
        }
        if old != key && old != 0 && !self.backend.release(old) {
            if key != 0 {
                self.backend.release(key);
            }
            self.backend.save(old);
            self.message = "Could not release shortcut. Restart Atlas.";
            return;
        }
        self.desired = key;
        self.active = key;
        self.message = "";
    }
    fn capture(&mut self, ctx: &Context) {
        if !ctx.input(|i| i.focused) {
            self.recording = false;
            return;
        }
        ctx.input_mut(|i| {
            for event in &i.events {
                if let Event::Key {
                    key,
                    modifiers,
                    pressed: true,
                    repeat: false,
                    ..
                } = event
                {
                    if *key == Key::Escape {
                        self.recording = false;
                        break;
                    }
                    let name = key.name();
                    if modifiers.ctrl
                        && modifiers.shift
                        && !modifiers.alt
                        && !modifiers.mac_cmd
                        && name.len() == 1
                        && let Some(k) = name.bytes().next().filter(|k| allowed(*k))
                    {
                        self.apply(k, true);
                        break;
                    }
                    self.recording = false;
                    self.message = "Use Ctrl+Shift and a letter except C.";
                    break;
                }
            }
            i.events
                .retain(|e| !matches!(e, Event::Key { pressed: true, .. } | Event::Text(_)));
        });
    }
    pub fn controls(&mut self, ui: &mut Ui) {
        ui.heading("Global shortcut");
        ui.label("Bring Atlas forward while it’s running.");
        if self.active == 0 {
            ui.label("Off");
        } else {
            ui.label(format!("Active · Ctrl+Shift+{}", char::from(self.active)));
        }
        ui.label(
            "Use Ctrl+Shift and a letter, for example Ctrl+Shift+J. C is reserved for Copy path.",
        );
        if !self.message.is_empty() {
            ui.label(self.message);
        }
        if self.recording {
            ui.label("Press your shortcut now or Esc to cancel.");
        } else {
            if ui.button("Record shortcut").clicked() {
                self.recording = true;
                self.message = "";
            }
            if self.desired != 0
                && self.active == 0
                && allowed(self.desired)
                && ui
                    .button(format!("Retry Ctrl+Shift+{}", char::from(self.desired)))
                    .clicked()
            {
                self.apply(self.desired, false);
            }
            if (self.active != 0 || self.desired != 0) && ui.button("Disable shortcut").clicked() {
                self.apply(0, true);
            }
        }
        if ui.button("Back to Settings").clicked() {
            self.close();
        }
    }
    pub fn close(&mut self) {
        self.panel = false;
        self.recording = false;
    }
}
impl<B: Backend> Drop for Binding<B> {
    fn drop(&mut self) {
        if self.active != 0 {
            self.backend.release(self.active);
        }
    }
}
impl Default for Binding {
    fn default() -> Self {
        Self::load(Native::default(), 0)
    }
}
impl App {
    pub(super) fn start_shortcut(&mut self, ctx: &Context) {
        let key = session::desktop_dir()
            .and_then(|dir| session::shortcut(&dir))
            .unwrap_or(255);
        self.shortcut = Binding::load(Native::new(ctx.clone()), key);
        if !self.shortcut.backend.initialize() {
            self.status = "Window activation unavailable. Restart Atlas.".into();
        }
        self.availability.start(&mut self.shortcut.backend);
        if !self.shortcut.message.is_empty() {
            self.settings = true;
            self.shortcut.panel = true;
        }
    }
    pub(super) fn shortcut_guard(&mut self) {
        if !self.settings {
            self.shortcut.close();
            self.availability.panel = false;
        }
        self.shortcut.backend.enable(
            self.picker.is_none()
                && !self.forgetting
                && self.forget_scope.is_none()
                && !self.shortcut.recording,
        );
    }
    pub(super) fn shortcut_input(&mut self, ctx: &Context) -> bool {
        if let Some((foreground, settings, lost)) = self.shortcut.backend.take() {
            self.summon(ctx, foreground);
            if settings
                && self.picker.is_none()
                && self.forget_scope.is_none()
                && !self.locations.open
            {
                self.settings = true;
                self.focus = false;
            }
            if lost {
                self.availability.missing();
                self.status = "Tray unavailable. Close will quit Atlas.".into();
            }
        }
        if self.settings && self.shortcut.recording {
            self.shortcut.capture(ctx);
            return true;
        }
        false
    }
    pub(super) fn summon(&mut self, ctx: &Context, foreground: bool) {
        if self.forget_scope.is_some()
            || self.locations.open
            || self.picker.is_some()
            || self.shortcut.recording
        {
            return;
        }
        if !foreground {
            self.status = "Windows kept another window in front. Switch to Atlas to search.".into();
            return;
        }
        self.settings = false;
        self.availability.panel = false;
        self.shortcut.close();
        self.focus_editor(Editor::Search);
        ctx.request_discard("Global shortcut");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    #[derive(Default)]
    struct Mock {
        keys: Vec<u8>,
        saved: u8,
        conflict: bool,
        fail: bool,
    }
    impl Backend for Rc<RefCell<Mock>> {
        fn register(&mut self, k: u8) -> bool {
            if self.borrow().conflict {
                return false;
            }
            self.borrow_mut().keys.push(k);
            true
        }
        fn release(&mut self, k: u8) -> bool {
            self.borrow_mut().keys.retain(|x| *x != k);
            true
        }
        fn save(&mut self, k: u8) -> bool {
            if self.borrow().fail {
                return false;
            }
            self.borrow_mut().saved = k;
            true
        }
    }
    #[test]
    fn ui_4_conflict_restart_and_cleanup() {
        let backend = Rc::new(RefCell::new(Mock::default()));
        let mut b = Binding::load(backend.clone(), 0);
        for k in [b'C', b'9', 255] {
            b.apply(k, true);
            assert_eq!(b.active, 0);
        }
        b.apply(b'J', true);
        backend.borrow_mut().conflict = true;
        b.apply(b'L', true);
        assert_eq!(backend.borrow().keys, b"J");
        backend.borrow_mut().conflict = false;
        backend.borrow_mut().fail = true;
        b.apply(b'K', true);
        assert_eq!(backend.borrow().keys, b"J");
        backend.borrow_mut().fail = false;
        b.apply(b'K', true);
        assert_eq!(backend.borrow().keys, b"K");
        drop(b);
        assert!(backend.borrow().keys.is_empty());
        backend.borrow_mut().conflict = true;
        let saved = backend.borrow().saved;
        let mut b = Binding::load(backend.clone(), saved);
        assert_eq!((b.desired, b.active), (b'K', 0));
        backend.borrow_mut().conflict = false;
        b.apply(b.desired, false);
        assert_eq!(b.active, b'K');
        b.apply(0, true);
        assert!(backend.borrow().keys.is_empty());
        assert_eq!(backend.borrow().saved, 0);
    }
}
