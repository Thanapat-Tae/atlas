//! Small Windows boundary. No names or data leave this process.
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, Prefix},
};

// https://learn.microsoft.com/windows/win32/api/fileapi/ns-fileapi-by_handle_file_information
#[repr(C)]
#[derive(Default)]
struct Info {
    attributes: u32,
    times: [u32; 6],
    serial: u32,
    size: [u32; 2],
    links: u32,
    high: u32,
    low: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetFileInformationByHandle(handle: *mut c_void, info: *mut Info) -> i32;
    fn FindFirstChangeNotificationW(path: *const u16, tree: i32, filter: u32) -> *mut c_void;
    fn FindNextChangeNotification(h: *mut c_void) -> i32;
    fn FindCloseChangeNotification(h: *mut c_void) -> i32;
    fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
}

// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-getdrivetypew
pub(super) fn local(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(d) | Prefix::VerbatimDisk(d)) = prefix.kind() else {
        return false;
    };
    let root = [u16::from(d), 58, 92, 0];
    // SAFETY: root is a live, terminated UTF-16 drive root.
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6)
}

// Request FILE_LIST_DIRECTORY or FILE_READ_DATA without reading bytes.
// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-createfilew
pub(super) fn open(path: &Path, dir: bool) -> io::Result<File> {
    inspect(path, dir).map(|(file, _)| file)
}
fn inspect(path: &Path, dir: bool) -> io::Result<(File, std::fs::Metadata)> {
    let file = OpenOptions::new()
        .read(true)
        .access_mode(1 | 0x80)
        .custom_flags(0x0020_0000 | 0x0010_0000 | if dir { 0x0200_0000 } else { 0 })
        .open(path)?;
    let m = file.metadata()?;
    if super::skip(&m) || if dir { !m.is_dir() } else { !m.is_file() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok((file, m))
}

// One operation, one checked leaf handle. No permissions, metadata or
// handles from this delivery are reused for later batches or actions.
pub(super) fn checked_hit(path: &Path) -> io::Result<(String, std::fs::Metadata)> {
    if !super::valid_path(path) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let (file, meta) = inspect(path, false)?;
    Ok((identity_of(file)?, meta))
}

// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-getfileinformationbyhandle
pub(super) fn identity(path: &Path) -> io::Result<String> {
    identity_of(open(path, true)?)
}
pub fn file_identity(path: &Path) -> io::Result<String> {
    if !super::accessible(path) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    identity_of(open(path, false)?)
}
fn identity_of(file: File) -> io::Result<String> {
    let mut info = Info::default();
    // SAFETY: File owns a valid handle throughout. Info matches the C layout.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(format!(
        "{:08x}-{:08x}{:08x}",
        info.serial, info.high, info.low
    ))
}

// Coarse notifications are invalidations. Arm before enumeration, rearm
// before publishing an event, reconcile the entire scope on loss or error.
// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-findfirstchangenotificationw
// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-findnextchangenotification
// https://learn.microsoft.com/windows/win32/api/synchapi/nf-synchapi-waitforsingleobject
pub struct Watcher(*mut c_void);
impl Watcher {
    pub fn start(root: &Path) -> io::Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        let path = super::folder(root)?;
        let mut wide: Vec<_> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        // SAFETY: live NUL-terminated local directory. Only file/directory
        // names and security changes. Recheck read access on every action.
        let handle = unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 1, 0x103) };
        if handle as isize == -1 || handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }
    pub fn wait(&mut self, ms: u32) -> io::Result<bool> {
        // SAFETY: this receiver owns the valid notification until Drop.
        match unsafe { WaitForSingleObject(self.0, ms) } {
            258 => Ok(false),
            0 => {
                // SAFETY: this handle has just signalled, no other waiter.
                if unsafe { FindNextChangeNotification(self.0) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(true)
            }
            _ => Err(io::Error::last_os_error()),
        }
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: unique handle returned by FindFirstChangeNotificationW.
        unsafe {
            FindCloseChangeNotification(self.0);
        }
    }
}

// https://learn.microsoft.com/windows/win32/api/winnls/nf-winnls-normalizestring
#[link(name = "normaliz", kind = "raw-dylib")]
unsafe extern "system" {
    fn NormalizeString(form: i32, src: *const u16, n: i32, dst: *mut u16, cap: i32) -> i32;
}

pub(super) fn nfkc(text: &str) -> Option<String> {
    if text.is_ascii() || text.len() > 8192 {
        return None;
    }
    let src: Vec<_> = text.encode_utf16().collect();
    // SAFETY: src is live for this length query, zero capacity allows null.
    let cap =
        unsafe { NormalizeString(5, src.as_ptr(), src.len() as i32, std::ptr::null_mut(), 0) };
    if !(1..=262144).contains(&cap) {
        return None;
    }
    let mut buf = vec![0u16; cap as usize];
    // SAFETY: independent UTF-16 buffers, explicit lengths in code units.
    let n = unsafe { NormalizeString(5, src.as_ptr(), src.len() as i32, buf.as_mut_ptr(), cap) };
    if n <= 0 || n > cap {
        return None;
    }
    buf.truncate(n as usize);
    String::from_utf16(&buf).ok()
}

// At creation only, request a protected directory DACL limited to the user.
// Never set or repair permissions on an existing file or directory.
// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-createdirectoryw
// https://learn.microsoft.com/windows/win32/api/sddl/nf-sddl-convertstringsecuritydescriptortosecuritydescriptorw
// https://learn.microsoft.com/windows/win32/api/sddl/nf-sddl-convertsecuritydescriptortostringsecuritydescriptorw
#[repr(C)]
struct Attributes {
    size: u32,
    sd: *mut c_void,
    inherit: i32,
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateDirectoryW(name: *const u16, attrs: *const Attributes) -> i32;
    fn LocalFree(address: *mut c_void) -> *mut c_void;
    fn GetDiskFreeSpaceExW(
        path: *const u16,
        available: *mut u64,
        total: *mut u64,
        free: *mut u64,
    ) -> i32;
}
#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        s: *const u16,
        rev: u32,
        sd: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn ConvertSecurityDescriptorToStringSecurityDescriptorW(
        sd: *const c_void,
        rev: u32,
        info: u32,
        s: *mut *mut u16,
        size: *mut u32,
    ) -> i32;
    fn GetFileSecurityW(
        path: *const u16,
        info: u32,
        sd: *mut c_void,
        cap: u32,
        need: *mut u32,
    ) -> i32;
    fn OpenProcessToken(process: *mut c_void, rights: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(
        token: *mut c_void,
        class: u32,
        data: *mut c_void,
        cap: u32,
        need: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: *const c_void, s: *mut *mut u16) -> i32;
}
fn user_sid() -> io::Result<String> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    let mut token = std::ptr::null_mut();
    let mut buffer = [0usize; 128];
    let mut need = 0;
    let mut text = std::ptr::null_mut();
    // SAFETY: current-process pseudo handle, query only. TokenUser returns a
    // pointer-aligned SID_AND_ATTRIBUTES whose first field points inside buffer.
    unsafe {
        if OpenProcessToken(-1isize as *mut _, 8, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(token);
        if GetTokenInformation(
            token.as_raw_handle(),
            1,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut need,
        ) == 0
            || ConvertSidToStringSidW(buffer[0] as *const _, &mut text) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut len = 0;
        while len < 184 && *text.add(len) != 0 {
            len += 1;
        }
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        Ok(result)
    }
}
pub(super) fn private_dir(dir: &Path) -> io::Result<()> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let sid = user_sid()?;
    let rule = format!("D:P(A;OICI;FA;;;{sid})");
    let sddl: Vec<_> = rule.encode_utf16().chain([0]).collect();
    if std::fs::symlink_metadata(dir).is_err() {
        let mut attrs = Attributes {
            size: size_of::<Attributes>() as u32,
            sd: null_mut(),
            inherit: 0,
        };
        // SAFETY: valid SDDL and terminated path. CreateDirectory never changes
        // an existing directory. Free the conversion result after the call.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut attrs.sd,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let made = CreateDirectoryW(wide.as_ptr(), &attrs);
            let err = io::Error::last_os_error();
            LocalFree(attrs.sd);
            if made == 0 {
                return Err(err);
            }
        }
    }
    super::folder(dir)?;
    let mut buf = [0usize; 1024];
    let mut n = 0u32;
    let mut string = null_mut();
    let mut avail = 0u64;
    // SAFETY: descriptor is returned in the aligned bounded buffer, conversion
    // returns an allocated, terminated string with n UTF-16 units, freed here.
    let desc = unsafe {
        if GetFileSecurityW(
            wide.as_ptr(),
            5,
            buf.as_mut_ptr().cast(),
            size_of_val(&buf) as u32,
            &mut n,
        ) == 0
            || ConvertSecurityDescriptorToStringSecurityDescriptorW(
                buf.as_ptr().cast(),
                1,
                5,
                &mut string,
                &mut n,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(string, n as usize));
        LocalFree(string.cast());
        if GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, null_mut(), null_mut()) == 0
            || avail < 5_250_000_000
        {
            return Err(io::ErrorKind::StorageFull.into());
        }
        text
    };
    if desc.trim_end_matches('\0') != format!("O:{sid}{rule}") {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}
pub(crate) mod locations;

// SEC-7. Keep a file identity through confirmation and rename the checked
// handle without replacement. No byte from the record becomes a path.
// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-createfilew
// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-setfileinformationbyhandle
// https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_rename_info
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    serial: u32,
    id: [u32; 2],
    created: [u32; 2],
    written: [u32; 2],
    size: [u32; 2],
}
impl Stamp {
    pub(crate) fn key(&self) -> String {
        format!(
            "{:x}-{:x?}-{:x?}-{:x?}-{:x?}",
            self.serial, self.id, self.created, self.written, self.size
        )
    }
}
pub(crate) fn stamp(file: &File) -> io::Result<Stamp> {
    let mut info = Info::default();
    // SAFETY: the borrowed file owns the handle and Info is the Windows ABI.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.links != 1 || info.attributes & (0x10 | 0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let [a, b, _, _, c, d] = info.times;
    Ok(Stamp {
        serial: info.serial,
        id: [info.high, info.low],
        created: [a, b],
        written: [c, d],
        size: info.size,
    })
}
// Only compare a previously validated cache stamp on a sharing violation.
// FILE_READ_ATTRIBUTES requests no file data. Keep the no-follow flags
// and stamp's single-link and local-file checks.
// https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-createfilew
pub(crate) fn cache_stamp(path: &Path) -> io::Result<Stamp> {
    let file = OpenOptions::new()
        .read(true)
        .access_mode(0x80)
        .custom_flags(0x0020_0000 | 0x0010_0000)
        .open(path)?;
    stamp(&file)
}
pub(crate) fn pin(path: &Path, directory: bool) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .access_mode(if directory { 0x81 } else { 0x10081 })
        .share_mode(if directory { 3 } else { 1 })
        .custom_flags(0x0020_0000 | 0x0010_0000 | if directory { 0x0200_0000 } else { 0 })
        .open(path)?;
    let meta = f.metadata()?;
    if super::skip(&meta) || meta.is_dir() != directory {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(f)
}
#[repr(C)]
struct Rename {
    replace: u32,
    parent: *mut c_void,
    bytes: u32,
    name: [u16; 2048],
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetFileInformationByHandle(h: *mut c_void, kind: u32, buf: *mut c_void, len: u32) -> i32;
}
pub(crate) fn retain(file: &File, dir: &Path, name: &str) -> io::Result<()> {
    if !name.starts_with("retained-")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut info = Rename {
        replace: 0,
        parent: std::ptr::null_mut(),
        bytes: 0,
        name: [0; 2048],
    };
    use std::os::windows::ffi::OsStrExt;
    let dest = dir.join(name);
    let wide = dest.as_os_str().encode_wide();
    let out = info
        .name
        .get_mut(..wide.clone().count())
        .ok_or(io::ErrorKind::InvalidInput)?;
    for (x, y) in out.iter_mut().zip(wide) {
        *x = y;
    }
    info.bytes =
        u32::try_from(std::mem::size_of_val(out)).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: the checked file handle stays open. FileRenameInfo (3) uses a repr(C)
    // buffer with a checked UTF-16 byte length and ReplaceIfExists false.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            3,
            (&raw mut info).cast(),
            std::mem::size_of::<Rename>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
pub(crate) fn pending(path: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .write(true)
        .read(true)
        .create_new(true)
        .access_mode(0xc0010000)
        .share_mode(1)
        .open(path)?;
    f.sync_all()?;
    Ok(f)
}
