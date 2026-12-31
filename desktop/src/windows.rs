//! Native window integration only. COM interfaces stay on their creating thread.
use std::{ffi::c_void, path::PathBuf, ptr::null_mut};
pub(crate) mod civil;
pub(crate) mod hotkey;
pub(crate) mod instance;
pub(crate) mod login;
mod tray;
type Handle = *mut c_void;
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn MessageBoxW(h: Handle, text: *const u16, title: *const u16, flags: u32) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, out: Handle, flags: u32) -> i32;
    fn GetSysColor(id: i32) -> u32;
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}
pub fn failure() {
    // https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-messageboxw
    let msg = wide(
        "ATLAS_UI_UNAVAILABLE\n\nAtlas could not open a graphics window. Check your display driver or use atlas-cli.exe search <folder> <query>.",
    );
    // SAFETY: terminated strings owned for the full synchronous call.
    unsafe {
        MessageBoxW(
            null_mut(),
            msg.as_ptr(),
            wide("Atlas startup error").as_ptr(),
            16,
        );
    }
}
#[repr(C)]
struct Contrast {
    size: u32,
    flags: u32,
    scheme: *mut u16,
}
pub fn high_contrast() -> bool {
    let mut c = Contrast {
        size: size_of::<Contrast>() as u32,
        flags: 0,
        scheme: null_mut(),
    };
    // SAFETY: SPI_GETHIGHCONTRAST takes an initialized HIGHCONTRASTW.
    // https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-systemparametersinfow
    unsafe { SystemParametersInfoW(0x42, c.size, (&raw mut c).cast(), 0) != 0 && c.flags & 1 != 0 }
}
pub fn color(id: i32) -> eframe::egui::Color32 {
    // SAFETY: GetSysColor returns a COLORREF by value for a system color id.
    let [r, g, b, _] = unsafe { GetSysColor(id) }.to_le_bytes();
    eframe::egui::Color32::from_rgb(r, g, b)
}
// FileOpenDialog in folder mode. The dialog owns its modal loop on an STA.
// https://learn.microsoft.com/windows/win32/api/shobjidl_core/nn-shobjidl_core-ifileopendialog
// https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-imodalwindow-show
// https://learn.microsoft.com/windows/win32/api/shobjidl_core/ne-shobjidl_core-_fileopendialogoptions
// https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-ishellitem-getdisplayname
// https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-ifiledialog-setfolder
// https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-shcreateitemfromparsingname
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::Path,
};
type Hr = i32;
#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
const FILE_OPEN: Guid = Guid(
    0xdc1c5a9c,
    0xe88a,
    0x4dde,
    [0xa5, 0xa1, 0x60, 0xf8, 0x2a, 0x20, 0xae, 0xf7],
);
const OPEN_DIALOG: Guid = Guid(
    0xd57c7288,
    0xd4ad,
    0x4768,
    [0xbe, 0x02, 0x9d, 0x96, 0x95, 0x32, 0xd9, 0x60],
);
const SHELL_ITEM: Guid = Guid(
    0x43826d1e,
    0xe718,
    0x42ee,
    [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe],
);
#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: Handle, flags: u32) -> Hr;
    fn CoUninitialize();
    fn CoTaskMemFree(ptr: Handle);
    fn CoCreateInstance(
        class: *const Guid,
        outer: Handle,
        context: u32,
        iid: *const Guid,
        out: *mut Handle,
    ) -> Hr;
}
#[link(name = "shell32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SHCreateItemFromParsingName(
        path: *const u16,
        bind: Handle,
        iid: *const Guid,
        item: *mut Handle,
    ) -> Hr;
}
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetActiveWindow() -> Handle;
    fn GetWindowThreadProcessId(hwnd: Handle, pid: *mut u32) -> u32;
    fn GetWindowTextW(hwnd: Handle, text: *mut u16, limit: i32) -> i32;
    fn IsWindowVisible(hwnd: Handle) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn lstrlenW(text: *const u16) -> i32;
}
#[repr(C)]
struct Unknown {
    query_and_add_ref: [usize; 2],
    release: unsafe extern "system" fn(Handle) -> u32,
}
#[repr(C)]
struct FileDialog {
    unknown: Unknown,
    show: unsafe extern "system" fn(Handle, Handle) -> Hr,
    file_types_through_unadvise: [usize; 5],
    set_options: unsafe extern "system" fn(Handle, u32) -> Hr,
    get_options: unsafe extern "system" fn(Handle, *mut u32) -> Hr,
    set_default_folder: usize,
    set_folder: unsafe extern "system" fn(Handle, Handle) -> Hr,
    get_folder_through_get_file_name: [usize; 4],
    set_title: unsafe extern "system" fn(Handle, *const u16) -> Hr,
    button_labels: [usize; 2],
    get_result: unsafe extern "system" fn(Handle, *mut Handle) -> Hr,
}
#[repr(C)]
struct ShellItem {
    unknown: Unknown,
    bind_and_parent: [usize; 2],
    get_display_name: unsafe extern "system" fn(Handle, u32, *mut *mut u16) -> Hr,
}
struct Interface(Handle);
impl Interface {
    fn take(status: Hr, ptr: Handle) -> Result<Self, ()> {
        if status < 0 || ptr.is_null() {
            Err(())
        } else {
            Ok(Self(ptr))
        }
    }
}
impl Drop for Interface {
    fn drop(&mut self) {
        // SAFETY: owned COM interface pointers start with IUnknown. Release
        // exactly one reference on the same thread before uninitialization.
        unsafe {
            let v = *self.0.cast::<*const Unknown>();
            ((*v).release)(self.0);
        }
    }
}
struct Apartment;
impl Apartment {
    fn start() -> Result<Self, ()> {
        // SAFETY: null reserved argument and COINIT_APARTMENTTHREADED.
        checked(unsafe { CoInitializeEx(null_mut(), 2) })?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: one successful initialization on this thread, including S_FALSE.
        unsafe { CoUninitialize() }
    }
}
fn checked(hr: Hr) -> Result<(), ()> {
    if hr >= 0 { Ok(()) } else { Err(()) }
}

// Borrow only our active top-level window on the calling GUI thread.
// https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-getactivewindow
// https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-getwindowthreadprocessid
#[derive(Clone, Copy)]
pub struct Owner {
    hwnd: isize,
    thread: u32,
}
impl Owner {
    fn live(self) -> bool {
        let mut pid = 0;
        // SAFETY: Windows validates this borrowed handle. Never own or close it.
        let thread = unsafe { GetWindowThreadProcessId(self.hwnd as Handle, &mut pid) };
        thread != 0 && thread == self.thread && pid == std::process::id()
    }
}
pub fn active_owner() -> Option<Owner> {
    // Atlas has one native viewport. Refuse requests from a dialog or another app.
    let mut title = [0u16; 16];
    // SAFETY: GetActiveWindow is thread-local. The title buffer is writable.
    unsafe {
        let hwnd = GetActiveWindow();
        if hwnd.is_null() || IsWindowVisible(hwnd) == 0 {
            return None;
        }
        let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        if n != 5 || !title.iter().take(5).copied().eq("Atlas".encode_utf16()) {
            return None;
        }
        let owner = Owner {
            hwnd: hwnd as isize,
            thread: GetWindowThreadProcessId(hwnd, null_mut()),
        };
        owner.live().then_some(owner)
    }
}
pub type Choice = Result<Option<PathBuf>, ()>;
pub fn picker(owner: Owner, initial: &Path) -> Choice {
    if !owner.live() {
        return Err(());
    }
    let _apartment = Apartment::start()?;
    let mut raw = null_mut();
    // SAFETY: each vtable prefix follows shobjidl_core.h for the exact IID
    // requested. Interface guards outlive all method calls, including Show.
    // Inputs stay NUL-terminated and live until their synchronous calls return.
    unsafe {
        let dialog = Interface::take(
            CoCreateInstance(&FILE_OPEN, null_mut(), 1, &OPEN_DIALOG, &mut raw),
            raw,
        )?;
        let methods = &**dialog.0.cast::<*const FileDialog>();
        let mut options = 0;
        checked((methods.get_options)(dialog.0, &mut options))?;
        // NOCHANGEDIR | PICKFOLDERS | FORCEFILESYSTEM | PATHMUSTEXIST | DONTADDTORECENT
        checked((methods.set_options)(
            dialog.0,
            options | 0x8 | 0x20 | 0x40 | 0x800 | 0x0200_0000,
        ))?;
        checked((methods.set_title)(
            dialog.0,
            wide("Choose a local folder to search").as_ptr(),
        ))?;
        if !initial.as_os_str().is_empty() {
            if !initial.is_dir() {
                return Err(());
            }
            let path: Vec<u16> = initial.as_os_str().encode_wide().chain([0]).collect();
            let mut folder = null_mut();
            let start = Interface::take(
                SHCreateItemFromParsingName(path.as_ptr(), null_mut(), &SHELL_ITEM, &mut folder),
                folder,
            )?;
            checked((methods.set_folder)(dialog.0, start.0))?;
        }
        if !owner.live() {
            return Err(());
        }
        let status = (methods.show)(dialog.0, owner.hwnd as Handle);
        if status == 0x800704C7u32 as i32 {
            return Ok(None);
        }
        checked(status)?;
        let mut selection = null_mut();
        let result = Interface::take((methods.get_result)(dialog.0, &mut selection), selection)?;
        let shell = &**result.0.cast::<*const ShellItem>();
        let mut value = null_mut();
        // SIGDN_FILESYSPATH returns a task-allocated, NUL-terminated string.
        checked((shell.get_display_name)(result.0, 0x80058000, &mut value))?;
        if value.is_null() {
            return Err(());
        }
        let len = lstrlenW(value);
        let chosen = if len > 0 {
            chosen_path(std::slice::from_raw_parts(value, len as usize))
        } else {
            Err(())
        };
        CoTaskMemFree(value.cast());
        chosen
    }
}
fn chosen_path(value: &[u16]) -> Choice {
    if value.is_empty() || value.len() > 32767 {
        return Err(());
    }
    Ok(Some(PathBuf::from(OsString::from_wide(value))))
}

#[cfg(test)]
#[test]
fn chosen_path_preserves_long_utf16_or_reports_failure() {
    let mut original: Vec<u16> = r"C:\資料\งาน\".encode_utf16().collect();
    original.resize(556, 0xd800);
    let Ok(Some(path)) = chosen_path(&original) else {
        panic!("long path rejected")
    };
    assert!(path.as_os_str().encode_wide().eq(original.iter().copied()));
    assert!(chosen_path(&[]).is_err());
    original.resize(32767, 97);
    assert!(chosen_path(&original).is_ok());
    original.push(97);
    assert!(chosen_path(&original).is_err());
}

#[link(name = "shell32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SHParseDisplayName(
        name: *const u16,
        bind: Handle,
        item: *mut Handle,
        mask: u32,
        attributes: *mut u32,
    ) -> i32;
    fn SHOpenFolderAndSelectItems(
        item: Handle,
        count: u32,
        children: *const Handle,
        flags: u32,
    ) -> i32;
}

// https://learn.microsoft.com/windows/win32/api/shlobj_core/nf-shlobj_core-shparsedisplayname
// https://learn.microsoft.com/windows/win32/api/shlobj_core/nf-shlobj_core-shopenfolderandselectitems
// Called by the background task only after access and file identity validation.
pub fn reveal(path: &std::path::Path) -> bool {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut item = null_mut();
    let Ok(_apartment) = Apartment::start() else {
        return false;
    };
    // SAFETY: One thread owns the COM apartment and NUL-terminated path.
    // With count zero the PIDL identifies the file itself.
    unsafe {
        let parsed = SHParseDisplayName(name.as_ptr(), null_mut(), &mut item, 0, null_mut());
        let result = parsed >= 0
            && !item.is_null()
            && SHOpenFolderAndSelectItems(item, 0, std::ptr::null(), 0) >= 0;
        CoTaskMemFree(item);
        result
    }
}
