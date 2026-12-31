//! UI-thread only. No hook, timer or app pointer crosses the Win32 boundary.
//! https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-registerhotkey
//! https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-unregisterhotkey
//! https://learn.microsoft.com/windows/win32/inputdev/wm-hotkey
//! https://learn.microsoft.com/windows/win32/api/commctrl/nf-commctrl-setwindowsubclass
//! https://learn.microsoft.com/windows/win32/api/commctrl/nf-commctrl-removewindowsubclass
//! https://learn.microsoft.com/windows/win32/api/commctrl/nf-commctrl-defsubclassproc
use super::*;
use crate::shortcut::Backend;
use eframe::egui::Context;
use std::cell::RefCell;

type Proc = unsafe extern "system" fn(Handle, u32, usize, isize, usize, usize) -> isize;
#[link(name = "comctl32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SetWindowSubclass(h: Handle, f: Proc, id: usize, data: usize) -> i32;
    fn RemoveWindowSubclass(h: Handle, f: Proc, id: usize) -> i32;
    fn DefSubclassProc(h: Handle, msg: u32, w: usize, l: isize) -> isize;
}
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn RegisterHotKey(h: Handle, id: i32, mods: u32, vk: u32) -> i32;
    fn UnregisterHotKey(h: Handle, id: i32) -> i32;
    fn SetForegroundWindow(h: Handle) -> i32;
    fn ShowWindow(h: Handle, n: i32) -> i32;
    fn IsIconic(h: Handle) -> i32;
    fn EnumThreadWindows(
        t: u32,
        f: unsafe extern "system" fn(Handle, isize) -> i32,
        data: isize,
    ) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

// https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-enumthreadwindows
// https://learn.microsoft.com/windows/win32/api/processthreadsapi/nf-processthreadsapi-getcurrentthreadid
unsafe extern "system" fn find(h: Handle, data: isize) -> i32 {
    let mut title = [0u16; 16];
    // SAFETY: synchronous enumeration on this thread with a live output slot.
    unsafe {
        if GetWindowTextW(h, title.as_mut_ptr(), 16) == 5
            && title.iter().take(5).copied().eq("Atlas".encode_utf16())
        {
            *(data as *mut Handle) = h;
            return 0;
        }
    }
    1
}
#[derive(Default)]
struct Signal {
    ctx: Option<Context>,
    enabled: bool,
    pending: Option<bool>,
    registered: u32,
    show: Option<u32>,
    tray: tray::Tray,
    settings: bool,
    lost: bool,
}
impl Signal {
    fn accept(&self, key: usize) -> bool {
        self.enabled
            && self.pending.is_none()
            && (65..=90).contains(&key)
            && self.registered & (1 << (key - 65)) != 0
    }
}
thread_local! {static SIGNAL:RefCell<Signal>=RefCell::default();}
const SUBCLASS: usize = 1771;
fn reveal(h: Handle, settings: bool, lost: bool) {
    // SAFETY: never bypass foreground policy. Showing without activation
    // first keeps a refused request reachable from the taskbar.
    let success = unsafe {
        if IsIconic(h) != 0 {
            ShowWindow(h, 9);
        } else if IsWindowVisible(h) == 0 {
            ShowWindow(h, 8);
        }
        SetForegroundWindow(h) != 0
    };
    let ctx = SIGNAL.with(|s| {
        let mut s = s.borrow_mut();
        s.pending = Some(success);
        s.settings |= settings;
        s.lost |= lost;
        s.ctx.clone()
    });
    if let Some(ctx) = ctx {
        ctx.request_repaint();
    }
}

fn shell(h: Handle, msg: u32, w: usize, l: isize) -> Option<isize> {
    use tray::Event::*;
    if w == 0 && l == 0 && SIGNAL.with(|s| s.borrow().show == Some(msg)) {
        reveal(h, false, false);
        return Some(1);
    }
    // Never borrow TLS across Shell calls or a nested menu message loop.
    let mut icon = SIGNAL.with(|s| s.borrow().tray);
    let event = icon.event(h, msg, w, l);
    if msg == 0x82 {
        icon.quit(h);
        instance::unmark(h);
    }
    if event == Quit {
        icon.quit(h);
    }
    if !icon.enabled {
        SIGNAL.with(|s| s.borrow_mut().tray = icon);
    }
    match event {
        Pass => return None,
        Show | Settings | Lost => reveal(h, event == Settings, event == Lost),
        // SAFETY: translate the local native Quit command into the original
        // window's close path, letting eframe unwind all resources.
        Quit => unsafe {
            ShowWindow(h, 8);
            return Some(DefSubclassProc(h, tray::CLOSE, 0, 0));
        },
        // SAFETY: live callback HWND on its creating thread. SW_HIDE.
        Hide => unsafe {
            ShowWindow(h, 0);
        },
        Handled => (),
    }
    Some(0)
}
unsafe extern "system" fn dispatch(
    h: Handle,
    msg: u32,
    w: usize,
    l: isize,
    _id: usize,
    _data: usize,
) -> isize {
    if let Ok(Some(result)) = std::panic::catch_unwind(|| shell(h, msg, w, l)) {
        return result;
    }
    if msg == 0x312 && (65..=90).contains(&w) && (l as usize >> 16) == w {
        let _ = std::panic::catch_unwind(|| {
            if SIGNAL.with(|s| s.borrow().accept(w)) {
                // SAFETY: borrowed subclass window, on its owning thread. Never
                // force activation if Windows declines the foreground request.
                // https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-isiconic
                // https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-showwindow
                // https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setforegroundwindow
                reveal(h, false, false);
            }
        });
        return 0;
    }
    // SAFETY: pass through the original callback arguments unchanged.
    unsafe {
        if msg == 0x82 {
            RemoveWindowSubclass(h, dispatch, SUBCLASS);
        }
        DefSubclassProc(h, msg, w, l)
    }
}
#[derive(Default)]
pub struct Native {
    ctx: Option<Context>,
    owner: Option<Owner>,
}
impl Native {
    pub fn new(ctx: Context) -> Self {
        Self {
            ctx: Some(ctx),
            owner: None,
        }
    }
    fn attach(&mut self) -> Option<Owner> {
        let ctx = self.ctx.clone()?;
        if let Some(owner) = self.owner {
            return owner.live().then_some(owner);
        }
        let mut h: Handle = null_mut();
        // SAFETY: find returns only a window on the UI thread. No Rust
        // reference is retained by the installed subclass.
        unsafe {
            let thread = GetCurrentThreadId();
            EnumThreadWindows(thread, find, (&mut h as *mut Handle) as isize);
            if h.is_null() || SetWindowSubclass(h, dispatch, SUBCLASS, 0) == 0 {
                return None;
            }
            let show = instance::mark(h);
            SIGNAL.with(|s| {
                let mut s = s.borrow_mut();
                s.ctx = Some(ctx);
                s.show = show;
            });
            self.owner = Some(Owner {
                hwnd: h as isize,
                thread,
            });
        }
        self.owner
    }
    pub fn initialize(&mut self) -> bool {
        self.attach().is_some() && SIGNAL.with(|s| s.borrow().show.is_some())
    }
    pub fn tray(&mut self, on: bool) -> bool {
        let Some(o) = self.attach() else {
            return !on;
        };
        let mut icon = SIGNAL.with(|s| s.borrow().tray);
        let ok = icon.set(o.hwnd as Handle, on);
        SIGNAL.with(|s| s.borrow_mut().tray = icon);
        ok
    }
    pub fn quit(&self) {
        if let Some(o) = self.owner.filter(|o| o.live()) {
            let mut icon = SIGNAL.with(|s| s.borrow().tray);
            icon.quit(o.hwnd as Handle);
            SIGNAL.with(|s| s.borrow_mut().tray = icon);
        }
    }
    pub fn enable(&self, enabled: bool) {
        if self.owner.is_some() {
            SIGNAL.with(|s| s.borrow_mut().enabled = enabled);
        }
    }
    pub fn take(&self) -> Option<(bool, bool, bool)> {
        self.owner?;
        SIGNAL.with(|s| {
            let mut s = s.borrow_mut();
            Some((
                s.pending.take()?,
                std::mem::take(&mut s.settings),
                std::mem::take(&mut s.lost),
            ))
        })
    }
}
impl Backend for Native {
    fn register(&mut self, key: u8) -> bool {
        let Some(o) = self.attach() else { return false };
        // SAFETY: live HWND on this thread. One ID per letter, MOD_NOREPEAT.
        let ok = unsafe { RegisterHotKey(o.hwnd as Handle, key.into(), 0x4006, key.into()) != 0 };
        if ok {
            SIGNAL.with(|s| s.borrow_mut().registered |= 1 << (key - b'A'));
        }
        ok
    }
    fn release(&mut self, key: u8) -> bool {
        let Some(o) = self.owner else { return false };
        // SAFETY: the HWND and ID were paired by register on this thread.
        let ok = !o.live() || unsafe { UnregisterHotKey(o.hwnd as Handle, key.into()) != 0 };
        if ok {
            SIGNAL.with(|s| {
                let mut s = s.borrow_mut();
                s.registered &= !(1 << (key - b'A'));
                s.pending = None;
            });
        }
        ok
    }
    fn save(&mut self, key: u8) -> bool {
        use atlas::session;
        self.ctx.is_some()
            && session::desktop_dir()
                .and_then(|dir| session::set_shortcut(&dir, key))
                .is_ok()
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        if let Some(o) = self.owner {
            let mut signal = SIGNAL.with(|s| s.take());
            if o.live() {
                signal.tray.remove(o.hwnd as Handle);
                instance::unmark(o.hwnd as Handle);
                // SAFETY: clean up any registrations still owned after errors.
                unsafe {
                    for key in b'A'..=b'Z' {
                        if signal.registered & (1 << (key - b'A')) != 0 {
                            UnregisterHotKey(o.hwnd as Handle, key.into());
                        }
                    }
                    RemoveWindowSubclass(o.hwnd as Handle, dispatch, SUBCLASS);
                }
            }
        }
    }
}
#[test]
fn ui_4_coalesce_while_pending() {
    let mut s = Signal {
        enabled: true,
        registered: 1,
        ..Default::default()
    };
    assert!(s.accept(65));
    assert!(!s.accept(66));
    s.pending = Some(false);
    assert!(!s.accept(65));
    s.pending = None;
    s.enabled = false;
    assert!(!s.accept(65));
}
