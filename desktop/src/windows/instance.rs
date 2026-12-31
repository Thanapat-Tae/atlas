//! A session-local mutex serializes startup through shutdown. The only IPC
//! operation is a registered, zero-payload message to the marked Atlas HWND.
// https://learn.microsoft.com/windows/win32/sync/kernel-object-namespaces
// https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-sendmessagetimeoutw
use super::*;
use crate::availability::{Attempt, elect};
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateMutexW(attrs: Handle, owned: i32, name: *const u16) -> Handle;
    fn WaitForSingleObject(handle: Handle, timeout: u32) -> u32;
    fn CloseHandle(handle: Handle) -> i32;
    fn ReleaseMutex(handle: Handle) -> i32;
    fn LocalFree(mem: Handle) -> Handle;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
}
#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        info: Handle,
        size: u32,
        len: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: Handle, out: *mut *mut u16) -> i32;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
}
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn EnumWindows(cb: unsafe extern "system" fn(Handle, isize) -> i32, data: isize) -> i32;
    fn SetPropW(h: Handle, name: *const u16, data: Handle) -> i32;
    fn GetPropW(h: Handle, name: *const u16) -> Handle;
    fn RemovePropW(h: Handle, name: *const u16) -> Handle;
    fn SendMessageTimeoutW(
        h: Handle,
        msg: u32,
        w: usize,
        l: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
}

fn identity() -> Result<String, ()> {
    // GetCurrentProcessToken pseudo-handle on Windows 11.
    token_identity(-4isize as Handle)
}
fn token_identity(token: Handle) -> Result<String, ()> {
    let mut user = [0usize; 32];
    let mut len = 0;
    let mut text = null_mut();
    // SAFETY: borrowed token handle, TokenUser, aligned
    // storage larger than TOKEN_USER plus SECURITY_MAX_SID_SIZE on x64.
    // The SID points inside user. Free only the converted Windows string.
    unsafe {
        if GetTokenInformation(
            token,
            1,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut len,
        ) == 0
            || ConvertSidToStringSidW(user[0] as Handle, &mut text) == 0
        {
            return Err(());
        }
        let sid = String::from_utf16(std::slice::from_raw_parts(text, lstrlenW(text) as usize));
        LocalFree(text.cast());
        Ok(format!(
            "Atlas.FileSearch.17E06B41.{}",
            sid.map_err(|_| ())?
        ))
    }
}

struct Endpoint {
    name: Vec<u16>,
    msg: u32,
    found: Handle,
}
fn same_user(h: Handle, expected: &[u16]) -> bool {
    let mut pid = 0;
    let mut token = null_mut();
    // SAFETY: query only the process behind our marked HWND. Request
    // PROCESS_QUERY_LIMITED_INFORMATION and TOKEN_QUERY. Fail closed.
    unsafe {
        if GetWindowThreadProcessId(h, &mut pid) == 0 {
            return false;
        }
        let process = OpenProcess(0x1000, 0, pid);
        if process.is_null() {
            return false;
        }
        let ok = OpenProcessToken(process, 8, &mut token) != 0;
        CloseHandle(process);
        if !ok {
            return false;
        }
        let same = token_identity(token).is_ok_and(|id| wide(&id) == expected);
        CloseHandle(token);
        same
    }
}
impl Endpoint {
    fn new(id: &str) -> Result<Self, ()> {
        let name = wide(id);
        // SAFETY: terminated name, no process pointers exchanged.
        let msg = unsafe { RegisterWindowMessageW(name.as_ptr()) };
        if msg == 0 {
            return Err(());
        }
        Ok(Self {
            name,
            msg,
            found: null_mut(),
        })
    }
}
unsafe extern "system" fn find(h: Handle, data: isize) -> i32 {
    // SAFETY: synchronous EnumWindows callback, no ownership of HWND.
    unsafe {
        let endpoint = &mut *(data as *mut Endpoint);
        if GetPropW(h, endpoint.name.as_ptr()) as usize == endpoint.msg as usize
            && same_user(h, &endpoint.name)
        {
            endpoint.found = h;
            return 0;
        }
    }
    1
}

pub fn mark(h: Handle) -> Option<u32> {
    let endpoint = Endpoint::new(&identity().ok()?).ok()?;
    // SAFETY: owned UI window, small integer marker, no pointer.
    (unsafe { SetPropW(h, endpoint.name.as_ptr(), endpoint.msg as usize as Handle) } != 0)
        .then_some(endpoint.msg)
}
pub fn unmark(h: Handle) {
    if let Ok(id) = identity() {
        // SAFETY: paired with mark before destroying the UI window.
        unsafe {
            RemovePropW(h, wide(&id).as_ptr());
        }
    }
}

pub struct Guard {
    mutex: Handle,
    owner: bool,
}
impl Drop for Guard {
    fn drop(&mut self) {
        // SAFETY: !Send guard is dropped on the thread that acquired it.
        unsafe {
            if self.owner {
                ReleaseMutex(self.mutex);
            }
            CloseHandle(self.mutex);
        }
    }
}
pub fn acquire() -> Result<Option<Guard>, ()> {
    let id = identity()?;
    let mut endpoint = Endpoint::new(&id)?;
    // SAFETY: default process DACL, current session and token user only.
    let mutex = unsafe { CreateMutexW(null_mut(), 0, wide(&format!(r"Local\{id}")).as_ptr()) };
    if mutex.is_null() {
        return Err(());
    }
    let mut guard = Guard {
        mutex,
        owner: false,
    };
    let primary = elect(|| {
        // SAFETY: fixed timeouts; no references retained or sent to peers.
        unsafe {
            match WaitForSingleObject(mutex, 75) {
                0 | 0x80 => {
                    guard.owner = true;
                    return Attempt::Primary;
                }
                258 => (),
                _ => return Attempt::Failed,
            }
            endpoint.found = null_mut();
            EnumWindows(find, (&raw mut endpoint) as isize);
            if endpoint.found.is_null() {
                return Attempt::Busy;
            }
            let mut ack = 0;
            if SendMessageTimeoutW(endpoint.found, endpoint.msg, 0, 0, 0x23, 500, &mut ack) != 0
                && ack == 1
            {
                Attempt::Shown
            } else {
                Attempt::Failed
            }
        }
    })?;
    Ok(primary.then_some(guard))
}
pub fn unavailable() {
    // SAFETY: fixed, terminated diagnostic. Never start a competing writer.
    unsafe {
        MessageBoxW(null_mut(),wide("Could not reach Atlas. It may still be starting or closing. Try again in a moment.").as_ptr(),wide("Atlas").as_ptr(),48);
    }
}
