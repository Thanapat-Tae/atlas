//! Desktop discovery returns metadata only. No directory creation or folder walk.
//! https://learn.microsoft.com/windows/win32/shell/knownfolderid
//! https://learn.microsoft.com/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath
//! https://learn.microsoft.com/windows/win32/api/shlobj_core/ne-shlobj_core-known_folder_flag
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-getlogicaldrives
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-getdrivetypew
//! https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-querydosdevicew
use super::*;
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr::null_mut};
#[link(name = "shell32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SHGetKnownFolderPath(
        id: *const u8,
        flags: u32,
        user: *mut c_void,
        out: *mut *mut u16,
    ) -> i32;
}
#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CoTaskMemFree(p: *mut c_void);
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLogicalDrives() -> u32;
    fn QueryDosDeviceW(name: *const u16, out: *mut u16, capacity: u32) -> u32;
    fn lstrlenW(s: *const u16) -> i32;
}
const KNOWN: [(&str, u128); 11] = [
    ("Desktop", 0xB4BFCC3ADB2C424CB0297FE99A87C641u128),
    ("Documents", 0xFDD39AD0238F46AFADB46C85480369C7u128),
    ("Downloads", 0x374DE290123F4565916439C4925E467Bu128),
    ("Pictures", 0x33E281304E1E4676835A98395C3BC3BBu128),
    ("Music", 0x4BD8D5716D1948D3BE97422220080E43u128),
    ("Videos", 0x18989B1D99B5455B841CAB7C74E4DDFCu128),
    ("Profile", 0x5E6C858F0E2247609AFEEA3317B67173u128),
    ("UserProfiles", 0x0762D272C50A4BB0A382697DCD729B80u128),
    ("Windows", 0xF38BF4041D4342F2930567DE0B28FC23u128),
    ("ProgramData", 0x62AB5D82FDC14DC3A9DD070D1D495D97u128),
    ("LocalAppData", 0xF1B327856FBA4FCF9D557B8E7F157091u128),
];
pub(crate) fn known(name: &str) -> Option<PathBuf> {
    let (_, id) = KNOWN.iter().find(|(n, _)| *n == name)?;
    let mut bytes = id.to_be_bytes();
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    let mut raw = null_mut();
    // SAFETY: GUID fields use native little-endian order. The aligned identifier
    // lives for this call. Copy the task-allocated string and release on all paths.
    let guid = u128::from_ne_bytes(bytes);
    unsafe {
        let ok = SHGetKnownFolderPath(
            std::ptr::from_ref(&guid).cast(),
            0x4000,
            null_mut(),
            &mut raw,
        ) >= 0;
        let path = if ok && !raw.is_null() {
            Some(PathBuf::from(OsString::from_wide(
                std::slice::from_raw_parts(raw, lstrlenW(raw) as usize),
            )))
        } else {
            None
        };
        CoTaskMemFree(raw.cast());
        path
    }
}
pub(crate) fn fixed(path: &Path) -> bool {
    let Some(Component::Prefix(p)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(d) | Prefix::VerbatimDisk(d)) = p.kind() else {
        return false;
    };
    let device = [d as u16, 58, 0];
    let mut out = [0u16; 1024];
    // SAFETY: terminated drive strings, buffer length in WCHARs, no retained pointers.
    let len = unsafe {
        if GetDriveTypeW([d as u16, 58, 92, 0].as_ptr()) != 3 {
            return false;
        }
        QueryDosDeviceW(device.as_ptr(), out.as_mut_ptr(), out.len() as u32)
    };
    if len == 0 {
        return false;
    }
    let target = String::from_utf16_lossy(out.split(|x| *x == 0).next().unwrap_or_default());
    // Refuse mapped/substituted directories and unfamiliar virtual volumes.
    target
        .strip_prefix(r"\Device\HarddiskVolume")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
pub(crate) fn drives() -> Vec<PathBuf> {
    // SAFETY: reads the drive-letter mask only. Check the drive type before opening.
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(|v| mask & (1u32 << (v - b'A')) != 0)
        .map(|v| PathBuf::from(format!("{}:\\", v as char)))
        .filter(|p| fixed(p))
        .collect()
}
