//! One outstanding overlapped read per local grant. The kernel accumulates
//! subsequent changes on that handle until the next read. A failed or empty
//! completion is a gap. Never publish a partial list in that case.
//! https://learn.microsoft.com/windows/win32/api/winbase/nf-winbase-readdirectorychangesw
use super::{WaitForSingleObject, identity_of};
use std::{
    cell::UnsafeCell,
    ffi::{OsString, c_void},
    fs::{File, OpenOptions},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};

const BUFFER: usize = 64 * 1024;
const FILTER: u32 = 1 | 2 | 4 | 8 | 16 | 0x100; // names, attributes, size, last write, security
pub(crate) const MAX_BATCH: usize = 1024;
pub(crate) const MAX_NAMES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Add,
    Remove,
    Modify,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub kind: ChangeKind,
}

#[repr(C)]
struct Overlapped {
    internal: [usize; 2],
    offset: [u32; 2],
    event: RawHandle,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(sa: *const c_void, manual: i32, initial: i32, name: *const u16) -> RawHandle;
    fn ResetEvent(handle: RawHandle) -> i32;
    fn ReadDirectoryChangesW(
        dir: RawHandle,
        buf: *mut c_void,
        len: u32,
        tree: i32,
        filter: u32,
        count: *mut u32,
        op: *mut Overlapped,
        callback: *const c_void,
    ) -> i32;
    fn GetOverlappedResult(dir: RawHandle, op: *mut Overlapped, count: *mut u32, wait: i32) -> i32;
    fn CancelIoEx(dir: RawHandle, op: *mut Overlapped) -> i32;
}

pub struct Watcher {
    root: PathBuf,
    identity: String,
    filter: u32,
    dir: File,
    event: OwnedHandle,
    // Stable, DWORD-aligned storage. Only Windows touches either allocation
    // between arm and completion. No thread, callback or borrowed stack data.
    buffer: Box<UnsafeCell<[u32; BUFFER / 4]>>,
    operation: Box<UnsafeCell<Overlapped>>,
    pending: bool,
}

fn gap() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

impl Watcher {
    pub(crate) fn watches(&self, root: &Path, identity: &str) -> bool {
        self.root == root && self.identity == identity
    }

    pub fn start(root: &Path) -> io::Result<Self> {
        Self::with_filter(root, FILTER)
    }

    /// The CLI's single invalidation includes security changes but excludes
    /// ordinary writes. A Modify from this filter is a security change.
    pub(crate) fn start_cli(root: &Path) -> io::Result<Self> {
        Self::with_filter(root, 1 | 2 | 0x100)
    }

    fn with_filter(root: &Path, filter: u32) -> io::Result<Self> {
        let root = crate::folder(root)?;
        // List + read attributes, with backup semantics, open reparse point,
        // no recall and overlapped I/O. Do not follow a replaced leaf.
        let dir = OpenOptions::new()
            .read(true)
            .access_mode(1 | 0x80)
            .custom_flags(0x4200_0000 | 0x0020_0000 | 0x0010_0000)
            .open(&root)?;
        let meta = dir.metadata()?;
        let identity = identity_of(dir.try_clone()?)?;
        if !meta.is_dir() || crate::skip(&meta) || identity != super::identity(&root)? {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // SAFETY: unnamed, manual-reset event with default security.
        let raw = unsafe { CreateEventW(null(), 1, 0, null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the sole owner of this newly created event.
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut watcher = Self {
            root,
            identity,
            filter,
            dir,
            event,
            buffer: Box::new(UnsafeCell::new([0; BUFFER / 4])),
            operation: Box::new(UnsafeCell::new(Overlapped {
                internal: [0; 2],
                offset: [0; 2],
                event: raw,
            })),
            pending: false,
        };
        watcher.arm()?;
        Ok(watcher)
    }

    fn arm(&mut self) -> io::Result<()> {
        debug_assert!(!self.pending);
        let raw = self.event.as_raw_handle();
        *self.operation.get_mut() = Overlapped {
            internal: [0; 2],
            offset: [0; 2],
            event: raw,
        };
        // SAFETY: unique non-pending request, both allocations and handles
        // stay alive through completion (including cancellation in Drop).
        unsafe {
            if ResetEvent(raw) == 0
                || ReadDirectoryChangesW(
                    self.dir.as_raw_handle(),
                    self.buffer.get().cast(),
                    BUFFER as u32,
                    1,
                    self.filter,
                    null_mut(),
                    self.operation.get(),
                    null(),
                ) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        self.pending = true;
        Ok(())
    }

    /// Empty means timeout. Any error requires a new watcher and reconciliation.
    pub fn changes(&mut self, ms: u32) -> io::Result<Vec<Change>> {
        if !self.pending {
            return Err(gap());
        }
        // SAFETY: our event belongs to the one outstanding read.
        match unsafe { WaitForSingleObject(self.event.as_raw_handle(), ms) } {
            258 => return Ok(Vec::new()),
            0 => {}
            _ => return Err(io::Error::last_os_error()),
        }
        let mut count = 0;
        // SAFETY: signalled completion of our live request. The transfer
        // count is valid only on success, never on cancellation or loss.
        if unsafe {
            GetOverlappedResult(
                self.dir.as_raw_handle(),
                self.operation.get(),
                &mut count,
                0,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        self.pending = false;
        if count == 0 || count as usize > BUFFER {
            return Err(gap());
        }
        // SAFETY: completed request, initialized allocation, checked length.
        let bytes =
            unsafe { std::slice::from_raw_parts(self.buffer.get().cast::<u8>(), count as usize) };
        let batch = decode(&self.root, bytes)?;
        self.arm()?;
        Ok(batch)
    }

    /// Ignore ordinary write bursts for callers only watching for name changes.
    pub fn wait(&mut self, ms: u32) -> io::Result<bool> {
        if self.filter != FILTER {
            return self.changes(ms).map(|batch| !batch.is_empty());
        }
        let start = Instant::now();
        let timeout = Duration::from_millis(ms.into());
        loop {
            let remaining = timeout.saturating_sub(start.elapsed());
            let batch = self.changes(remaining.as_millis() as u32)?;
            if batch.iter().any(|change| change.kind != ChangeKind::Modify) {
                return Ok(true);
            }
            if batch.is_empty() || start.elapsed() >= timeout {
                return Ok(false);
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if self.pending {
            // SAFETY: cancellation can race success. Drain either completion
            // before Windows loses access to the event, buffer and operation.
            // https://learn.microsoft.com/windows/win32/api/ioapiset/nf-ioapiset-cancelioex
            unsafe {
                let dir = self.dir.as_raw_handle();
                CancelIoEx(dir, self.operation.get());
                GetOverlappedResult(dir, self.operation.get(), &mut 0, 1);
            }
        }
    }
}

// FILE_NOTIFY_INFORMATION has a 12-byte header and a counted, unterminated
// UTF-16 relative name. Rename halves are independent: one may leave scope.
// https://learn.microsoft.com/windows/win32/api/winnt/ns-winnt-file_notify_information
fn decode(root: &Path, mut bytes: &[u8]) -> io::Result<Vec<Change>> {
    let mut result = Vec::new();
    let mut used = 0;
    loop {
        let header = bytes.get(..12).ok_or_else(gap)?;
        let word = |i| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
        let next = word(0) as usize;
        let kind = match word(4) {
            1 | 5 => ChangeKind::Add,
            2 | 4 => ChangeKind::Remove,
            3 => ChangeKind::Modify,
            _ => return Err(gap()),
        };
        let len = word(8) as usize;
        if len == 0 || !len.is_multiple_of(2) || result.len() >= MAX_BATCH {
            return Err(gap());
        }
        let raw = bytes[12..].get(..len).ok_or_else(gap)?;
        let units: Vec<_> = raw
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        if units.split(|&u| u == 92).any(|part| {
            part.is_empty()
                || matches!(part.last(), Some(46 | 32))
                || part.iter().any(|&c| matches!(c, 0 | 47 | 58))
        }) {
            return Err(gap());
        }
        let path = root.join(OsString::from_wide(&units));
        used += path.as_os_str().len();
        if used > MAX_NAMES {
            return Err(gap());
        }
        result.push(Change { path, kind });
        if next == 0 {
            if bytes.len() > 12 + len + 3 {
                return Err(gap());
            }
            return Ok(result);
        }
        if !next.is_multiple_of(4) || next < 12 + len {
            return Err(gap());
        }
        bytes = bytes.get(next..).ok_or_else(gap)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(next: u32, action: u32, name: &str) -> Vec<u8> {
        let units: Vec<_> = name.encode_utf16().collect();
        [next, action, 2 * units.len() as u32]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .chain(units.into_iter().flat_map(u16::to_le_bytes))
            .collect()
    }

    #[test]
    fn overflow_truncated_unsafe_and_unknown_are_gaps() {
        let root = Path::new(r"C:\Fixture");
        for bad in [
            vec![],
            vec![0; 8],
            record(0, 0, "x"),
            record(12, 1, "ab"),
            record(20, 1, "ab"),
            record(0, 1, ""),
            record(0, 1, ".."),
            record(0, 1, r"..\other"),
            record(0, 2, r"C:\other"),
            record(0, 3, r"\other"),
            record(0, 3, "x:stream"),
            record(0, 1, "ab\0d"),
            record(0, 1, "x."),
            record(0, 1, "foo")[..15].to_vec(),
        ] {
            assert!(decode(root, &bad).is_err());
        }
    }

    #[test]
    fn paired_names_keep_case_and_unicode() -> io::Result<()> {
        let root = Path::new(r"C:\Fixture");
        let mut data = record(16, 4, "ab");
        data.extend(record(0, 5, r"dir\Aaé"));
        assert_eq!(
            decode(root, &data)?,
            vec![
                Change {
                    path: root.join("ab"),
                    kind: ChangeKind::Remove
                },
                Change {
                    path: root.join(r"dir\Aaé"),
                    kind: ChangeKind::Add
                },
            ]
        );
        Ok(())
    }
}
