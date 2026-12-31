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
    fn OpenFileById(
        volume: *mut c_void,
        id: *const FileId,
        access: u32,
        share: u32,
        attrs: *mut c_void,
        flags: u32,
    ) -> *mut c_void;
    fn GetFinalPathNameByHandleW(
        file: *mut c_void,
        path: *mut u16,
        capacity: u32,
        flags: u32,
    ) -> u32;
}

// FILE_ID_DESCRIPTOR with FileIdType and the 16-byte union.
#[repr(C)]
struct FileId {
    size: u32,
    kind: u32,
    number: u64,
    reserved: u64,
}

/// Resolve only the saved directory's metadata, never enumerate the volume.
/// The result is a denial candidate, never a grant. The caller must check
/// covered roots, every ancestor and the current identity before using it.
pub(crate) fn by_id(original: &Path, id: &str) -> io::Result<PathBuf> {
    use std::os::windows::io::FromRawHandle;
    let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
    let root = original.ancestors().last().ok_or_else(denied)?;
    if !fixed(root) {
        return Err(denied());
    }
    let (serial, number) = id.split_once('-').ok_or_else(denied)?;
    let volume = open(root, true)?;
    if !identity_of(volume.try_clone()?)?.starts_with(serial) {
        return Err(denied());
    }
    let descriptor = FileId {
        size: std::mem::size_of::<FileId>() as u32,
        kind: 0,
        number: u64::from_str_radix(number, 16).map_err(|_| denied())?,
        reserved: 0,
    };
    // SAFETY: Live local volume hint and FILE_ID_DESCRIPTOR. Metadata only,
    // share all, backup semantics for directories, no reparse or recall.
    let handle = unsafe {
        OpenFileById(
            volume.as_raw_handle(),
            &descriptor,
            0x80,
            7,
            null_mut(),
            0x0230_0000,
        )
    };
    if handle as isize == -1 || handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: This is the sole owning wrapper for the returned handle.
    let file = unsafe { File::from_raw_handle(handle) };
    let meta = file.metadata()?;
    if !meta.is_dir() || crate::skip(&meta) {
        return Err(denied());
    }
    let mut buf = vec![0u16; 32768];
    // SAFETY: The handle remains live and capacity is in UTF-16 units.
    let len = unsafe {
        GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    if len == 0 || len >= buf.len() || identity_of(file)? != id {
        return Err(denied());
    }
    let raw = String::from_utf16(&buf[..len]).map_err(|_| denied())?;
    let path = PathBuf::from(raw.strip_prefix(r"\\?\").ok_or_else(denied)?);
    if !path.starts_with(root) {
        return Err(denied());
    }
    Ok(path)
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
