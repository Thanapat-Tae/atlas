//! HKCU only. No shell execution, expansion, arguments, RunOnce or machine writes.
// https://learn.microsoft.com/windows/win32/setupapi/run-and-runonce-registry-keys
use super::*;
use crate::availability::{Field, Store};

const HKCU: Handle = -2147483647isize as Handle;
const NOT_FOUND: i32 = 2;
#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        root: Handle,
        key: *const u16,
        flags: u32,
        access: u32,
        out: *mut Handle,
    ) -> i32;
    fn RegCreateKeyExW(
        root: Handle,
        key: *const u16,
        reserved: u32,
        class: *mut u16,
        flags: u32,
        access: u32,
        security: Handle,
        out: *mut Handle,
        disposition: *mut u32,
    ) -> i32;
    fn RegQueryValueExW(
        key: Handle,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        len: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        key: Handle,
        name: *const u16,
        reserved: u32,
        kind: u32,
        data: *const u8,
        len: u32,
    ) -> i32;
    fn RegDeleteValueW(key: Handle, name: *const u16) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
}
pub struct Registry;
struct Key(Handle);
impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: only successfully opened keys are owned here.
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn names(field: Field) -> (Vec<u16>, Vec<u16>) {
    const APP: &str = r"Software\Atlas\Desktop";
    let (key, value) = match field {
        Field::Run => (
            r"Software\Microsoft\Windows\CurrentVersion\Run",
            "Atlas.FileSearch.17E06B41",
        ),
        Field::Owned => (APP, "StartupCommand"),
        Field::Tray => (APP, "CloseToTray"),
    };
    (wide(key), wide(value))
}
impl Store for Registry {
    fn read(&self, field: Field) -> Result<Option<Vec<u16>>, ()> {
        let (key, name) = names(field);
        let mut h = null_mut();
        let mut data = [0u16; 260];
        let mut kind = 0;
        let mut len = size_of_val(&data) as u32;
        // SAFETY: query only, key/name terminated. RegQueryValueEx takes a
        // byte count. Reject truncation and malformed or unterminated REG_SZ.
        unsafe {
            match RegOpenKeyExW(HKCU, key.as_ptr(), 0, 1, &mut h) {
                0 => (),
                NOT_FOUND => return Ok(None),
                _ => return Err(()),
            }
            let k = Key(h);
            match RegQueryValueExW(
                k.0,
                name.as_ptr(),
                null_mut(),
                &mut kind,
                data.as_mut_ptr().cast(),
                &mut len,
            ) {
                0 if kind == 1 && len.is_multiple_of(2) && (2..=520).contains(&len) => {
                    let value = &data[..len as usize / 2];
                    if value.last() != Some(&0) || value[..value.len() - 1].contains(&0) {
                        return Err(());
                    }
                    Ok(Some(value.to_vec()))
                }
                NOT_FOUND => Ok(None),
                _ => Err(()),
            }
        }
    }
    fn write(&mut self, field: Field, value: Option<&[u16]>) -> Result<(), ()> {
        let (key, name) = names(field);
        let mut h = null_mut();
        // SAFETY: KEY_SET_VALUE only. All buffers live until the calls return.
        let result = unsafe {
            if let Some(value) = value {
                if RegCreateKeyExW(
                    HKCU,
                    key.as_ptr(),
                    0,
                    null_mut(),
                    0,
                    2,
                    null_mut(),
                    &mut h,
                    null_mut(),
                ) != 0
                {
                    return Err(());
                }
                let k = Key(h);
                RegSetValueExW(
                    k.0,
                    name.as_ptr(),
                    0,
                    1,
                    value.as_ptr().cast(),
                    size_of_val(value) as u32,
                )
            } else {
                match RegOpenKeyExW(HKCU, key.as_ptr(), 0, 2, &mut h) {
                    0 => (),
                    NOT_FOUND => return Ok(()),
                    _ => return Err(()),
                }
                let k = Key(h);
                RegDeleteValueW(k.0, name.as_ptr())
            }
        };
        if result == 0 || (result == NOT_FOUND && value.is_none()) {
            Ok(())
        } else {
            Err(())
        }
    }
}
