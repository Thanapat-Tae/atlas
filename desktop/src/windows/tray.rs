//! Explorer notification area. Version 4 sends NIN_KEYSELECT and
//! WM_CONTEXTMENU for keyboard use. Native HMENU keeps system accessibility.
// https://learn.microsoft.com/windows/win32/api/shellapi/ns-shellapi-notifyicondataw
// https://learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw
use super::*;
use crate::availability::{BACKGROUND_READY, can_hide};

#[repr(C)]
struct Icon {
    size: u32,
    hwnd: Handle,
    id: u32,
    flags: u32,
    callback: u32,
    icon: Handle,
    tip: [u16; 128],
    state: u32,
    mask: u32,
    info: [u16; 256],
    version: u32,
    title: [u16; 64],
    info_flags: u32,
    guid: Guid,
    balloon: Handle,
}
#[link(name = "shell32", kind = "raw-dylib")]
unsafe extern "system" {
    fn Shell_NotifyIconW(op: u32, icon: *const Icon) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
}
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn LoadIconW(module: Handle, name: *const u16) -> Handle;
    fn SetTimer(h: Handle, id: usize, ms: u32, proc: Handle) -> usize;
    fn KillTimer(h: Handle, id: usize) -> i32;
    fn CreatePopupMenu() -> Handle;
    fn AppendMenuW(menu: Handle, flags: u32, id: usize, label: *const u16) -> i32;
    fn DestroyMenu(menu: Handle) -> i32;
    fn TrackPopupMenu(
        menu: Handle,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        h: Handle,
        rect: Handle,
    ) -> i32;
    fn SetForegroundWindow(h: Handle) -> i32;
    fn PostMessageW(h: Handle, msg: u32, w: usize, l: isize) -> i32;
}
const CALLBACK: u32 = 0x8000 + 1772;
const ID: u32 = 1772;
const TIMER: usize = 0x41544c53;
pub const CLOSE: u32 = 0x10;
const END_SESSION: u32 = 0x16;
const ADD: u32 = 0;
const MODIFY: u32 = 1;
const DELETE: u32 = 2;
const SET_FOCUS: u32 = 3;
const SET_VERSION: u32 = 4;

fn notify(h: Handle, op: u32) -> bool {
    // SAFETY: POD with nullable handles and zero-filled strings. Shared icon
    // from our own group resource 1 lives until process exit (LoadIconW).
    unsafe {
        let mut data: Icon = std::mem::zeroed();
        data.size = size_of::<Icon>() as u32;
        data.hwnd = h;
        data.id = ID;
        if op == MODIFY || op == ADD {
            data.flags = 0x84; // NIF_TIP | NIF_SHOWTIP
            data.tip[..5].copy_from_slice(&[65, 116, 108, 97, 115]);
        }
        if op == ADD {
            data.flags |= 3; // NIF_ICON | NIF_MESSAGE
            data.callback = CALLBACK;
            data.icon = LoadIconW(
                GetModuleHandleW(std::ptr::null()),
                std::ptr::without_provenance(1),
            );
            if data.icon.is_null() {
                return false;
            }
        }
        data.version = 4;
        Shell_NotifyIconW(op, &data) != 0
    }
}

#[derive(Clone, Copy, Default)]
pub struct Tray {
    restart: u32,
    pub enabled: bool,
    quitting: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Show,
    Settings,
    Quit,
    Lost,
    Hide,
    Handled,
    Pass,
}

trait Shell {
    fn install(&self) -> Option<u32>;
    fn remove(&self);
    fn present(&self) -> bool;
    fn menu(&self, pos: usize) -> Event;
}
struct Explorer(Handle);
impl Shell for Explorer {
    fn install(&self) -> Option<u32> {
        // SAFETY: registered broadcast for shell replacement. A timer
        // verifies icon liveness even if the broadcast is lost.
        let restart = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
        if restart == 0 || !notify(self.0, ADD) {
            return None;
        }
        if !notify(self.0, SET_VERSION)
            || unsafe { SetTimer(self.0, TIMER, 30_000, null_mut()) } == 0
        {
            notify(self.0, DELETE);
            return None;
        }
        Some(restart)
    }
    fn remove(&self) {
        // SAFETY: paired timer and icon on our UI thread.
        unsafe {
            KillTimer(self.0, TIMER);
        }
        notify(self.0, DELETE);
    }
    fn present(&self) -> bool {
        notify(self.0, MODIFY)
    }
    fn menu(&self, pos: usize) -> Event {
        menu(self.0, pos)
    }
}

impl Tray {
    pub fn set(&mut self, h: Handle, on: bool) -> bool {
        self.configure(&Explorer(h), on, BACKGROUND_READY)
    }
    pub fn remove(&mut self, h: Handle) {
        self.clear(&Explorer(h));
    }
    pub fn quit(&mut self, h: Handle) {
        self.quitting = true;
        self.remove(h);
    }
    pub fn event(&mut self, h: Handle, msg: u32, w: usize, l: isize) -> Event {
        self.handle(&Explorer(h), msg, w, l, BACKGROUND_READY)
    }
    fn configure(&mut self, shell: &impl Shell, on: bool, ready: bool) -> bool {
        self.clear(shell);
        if !on {
            return true;
        }
        if !ready || self.quitting {
            return false;
        }
        let Some(restart) = shell.install() else {
            return false;
        };
        self.enabled = true;
        self.restart = restart;
        true
    }
    fn clear(&mut self, shell: &impl Shell) {
        if self.enabled {
            self.enabled = false;
            shell.remove();
        }
    }
    fn handle(&mut self, shell: &impl Shell, msg: u32, w: usize, l: isize, ready: bool) -> Event {
        if !self.enabled {
            return Event::Pass;
        }
        match msg {
            END_SESSION if w != 0 => {
                self.quitting = true;
                self.clear(shell);
                Event::Pass
            }
            CLOSE if can_hide(ready, self.enabled, shell.present(), self.quitting) => Event::Hide,
            0x113 if w == TIMER => {
                if !shell.present() {
                    self.clear(shell);
                    return Event::Lost;
                }
                Event::Handled
            }
            m if m == self.restart => {
                if self.configure(shell, true, ready) {
                    Event::Handled
                } else {
                    Event::Lost
                }
            }
            CALLBACK if (l as u32 >> 16) == ID => match l as u16 {
                0x400 | 0x401 => Event::Show,
                0x7b => shell.menu(w),
                _ => Event::Handled,
            },
            _ => Event::Pass,
        }
    }
}
#[test]
fn availability_restore_only_when_reachable() {
    use std::cell::Cell;
    #[derive(Default)]
    struct Fake {
        working: Cell<bool>,
        installed: Cell<bool>,
    }
    impl Shell for Fake {
        fn install(&self) -> Option<u32> {
            self.installed.set(self.working.get());
            self.working.get().then_some(0xc123)
        }
        fn remove(&self) {
            assert!(self.installed.replace(false));
        }
        fn present(&self) -> bool {
            self.working.get() && self.installed.get()
        }
        fn menu(&self, pos: usize) -> Event {
            if pos == 1 {
                Event::Settings
            } else {
                Event::Quit
            }
        }
    }
    let shell = Fake::default();
    let mut tray = Tray::default();
    assert_eq!(tray.handle(&shell, CLOSE, 0, 0, true), Event::Pass);
    assert!(!tray.configure(&shell, true, true));
    shell.working.set(true);
    assert!(!tray.configure(&shell, true, false));
    assert!(tray.configure(&shell, true, true));
    assert_eq!(tray.handle(&shell, CLOSE, 0, 0, true), Event::Hide);
    assert_eq!(tray.handle(&shell, 0x112, 0xf020, 0, true), Event::Pass);
    let id = (ID as isize) << 16;
    assert_eq!(
        tray.handle(&shell, CALLBACK, 0, id | 0x401, true),
        Event::Show
    );
    assert_eq!(
        tray.handle(&shell, CALLBACK, 1, id | 0x7b, true),
        Event::Settings
    );
    assert_eq!(
        tray.handle(&shell, CALLBACK, 0, id | 0x7b, true),
        Event::Quit
    );
    assert_eq!(tray.handle(&shell, 0xc123, 0, 0, true), Event::Handled);
    for (msg, w) in [(0xc123, 0), (0x113, TIMER)] {
        shell.working.set(false);
        assert_eq!(tray.handle(&shell, CLOSE, 0, 0, true), Event::Pass);
        assert_eq!(tray.handle(&shell, msg, w, 0, true), Event::Lost);
        assert!(!shell.installed.get());
        shell.working.set(true);
        assert!(tray.configure(&shell, true, true));
    }
    assert_eq!(tray.handle(&shell, END_SESSION, 1, 0, true), Event::Pass);
    assert!(!shell.installed.get());
    assert!(!tray.configure(&shell, true, true));
}
fn menu(h: Handle, pos: usize) -> Event {
    // SAFETY: synchronous native menu. TPM_RETURNCMD | TPM_NONOTIFY |
    // TPM_RIGHTBUTTON. No WM_COMMAND or external arguments are accepted.
    let result = unsafe {
        let m = CreatePopupMenu();
        if m.is_null() {
            return Event::Show;
        }
        let complete = ["&Show Atlas", "&Settings", "&Quit Atlas"]
            .iter()
            .enumerate()
            .all(|(i, label)| AppendMenuW(m, 0, i + 1, wide(label).as_ptr()) != 0);
        SetForegroundWindow(h);
        let choice = if complete {
            TrackPopupMenu(
                m,
                0x182,
                pos as i16 as i32,
                (pos >> 16) as i16 as i32,
                0,
                h,
                null_mut(),
            )
        } else {
            1
        };
        PostMessageW(h, 0, 0, 0);
        DestroyMenu(m);
        choice
    };
    match result {
        1 => Event::Show,
        2 => Event::Settings,
        3 => Event::Quit,
        _ => {
            notify(h, SET_FOCUS);
            Event::Handled
        }
    }
}
