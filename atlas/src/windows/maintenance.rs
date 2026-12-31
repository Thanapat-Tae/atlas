//! Per-user MSI helper, launched by Windows Installer in the installing user's context.
//! https://learn.microsoft.com/windows/win32/shell/knownfolderid
//! https://learn.microsoft.com/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath
//! https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-messageboxw
//! https://learn.microsoft.com/windows/win32/api/bcrypt/nf-bcrypt-bcryptopenalgorithmprovider
//! https://learn.microsoft.com/windows/win32/api/bcrypt/nf-bcrypt-bcrypthash
//! https://learn.microsoft.com/windows/win32/api/bcrypt/nf-bcrypt-bcryptclosealgorithmprovider
use std::{
    ffi::{OsString, c_void},
    io,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::null_mut,
};
type H = *mut c_void;
#[repr(C)]
pub struct Guid(u32, u16, u16, [u8; 8]);
pub const LOCAL: Guid = Guid(
    0xf1b32785,
    0x6fba,
    0x4fcf,
    [0x9d, 0x55, 0x7b, 0x8e, 0x7f, 0x15, 0x70, 0x91],
);
pub const MENU: Guid = Guid(
    0xa77f5d77,
    0x2e2b,
    0x44c3,
    [0xa6, 0xa2, 0xab, 0xa6, 0x01, 0x05, 0x4a, 0x51],
);
#[link(name = "shell32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SHGetKnownFolderPath(g: &Guid, flags: u32, user: H, out: *mut *mut u16) -> i32;
}
#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CoTaskMemFree(p: H);
}
#[link(name = "user32", kind = "raw-dylib")]
unsafe extern "system" {
    fn MessageBoxW(owner: H, msg: *const u16, title: *const u16, flags: u32) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn lstrlenW(s: *const u16) -> i32;
}
#[link(name = "bcrypt", kind = "raw-dylib")]
unsafe extern "system" {
    fn BCryptOpenAlgorithmProvider(
        h: *mut H,
        alg: *const u16,
        provider: *const u16,
        flags: u32,
    ) -> i32;
    fn BCryptHash(
        h: H,
        key: H,
        key_len: u32,
        data: *const u8,
        len: u32,
        out: *mut u8,
        n: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(h: H, flags: u32) -> i32;
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn prompt(message: &str, question: bool) -> bool {
    // SAFETY: both zero-terminated buffers remain live until the dialog returns.
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            wide("Atlas Setup").as_ptr(),
            if question { 0x124 } else { 0x10 },
        ) == 6
    }
}
pub fn folder(id: &Guid) -> io::Result<PathBuf> {
    let mut ptr = null_mut();
    // SAFETY: the shell returns a task-allocated terminated string on success.
    // Copy it before releasing the allocation, including on error.
    unsafe {
        let ok = SHGetKnownFolderPath(id, 0, null_mut(), &mut ptr) >= 0;
        let path = if ok && !ptr.is_null() {
            Some(OsString::from_wide(std::slice::from_raw_parts(
                ptr,
                lstrlenW(ptr) as usize,
            )))
        } else {
            None
        };
        CoTaskMemFree(ptr.cast());
        path.map(PathBuf::from)
            .ok_or(io::ErrorKind::NotFound.into())
    }
}
pub fn hash(bytes: &[u8]) -> io::Result<String> {
    let n = u32::try_from(bytes.len()).map_err(|_| io::ErrorKind::InvalidData)?;
    let mut h = null_mut();
    let mut digest = [0u8; 32];
    // SAFETY: the provider is scoped to this call. No key, no retained pointers.
    // Both buffers have their declared lengths.
    unsafe {
        if BCryptOpenAlgorithmProvider(&mut h, wide("SHA256").as_ptr(), std::ptr::null(), 0) < 0 {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let code = BCryptHash(h, null_mut(), 0, bytes.as_ptr(), n, digest.as_mut_ptr(), 32);
        BCryptCloseAlgorithmProvider(h, 0);
        if code < 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(digest.iter().map(|b| format!("{b:02X}")).collect())
}
