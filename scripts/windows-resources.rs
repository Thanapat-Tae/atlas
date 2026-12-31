//! Build a Win32 .res directly for the pinned rust-lld. No SDK, rc.exe or
//! post-link executable edits. Both packages use the same version and .ico.
use std::{env, fs, path::PathBuf};

fn word(out: &mut Vec<u8>, value: u16) {
    out.extend(value.to_le_bytes());
}

fn dword(out: &mut Vec<u8>, value: u32) {
    out.extend(value.to_le_bytes());
}

fn wide(out: &mut Vec<u8>, text: &str) {
    for unit in text.encode_utf16().chain([0]) {
        word(out, unit);
    }
}

fn align(out: &mut Vec<u8>) {
    out.resize(out.len().next_multiple_of(4), 0);
}

// VS_VERSIONINFO and its children are length-prefixed, DWORD-aligned blocks.
// Text lengths count UTF-16 code units, binary lengths count bytes.
fn block(out: &mut Vec<u8>, key: &str, size: u16, text: bool, body: impl FnOnce(&mut Vec<u8>)) {
    align(out);
    let start = out.len();
    word(out, 0);
    word(out, size);
    word(out, u16::from(text));
    wide(out, key);
    align(out);
    body(out);
    let len = u16::try_from(out.len() - start).unwrap();
    out[start..start + 2].copy_from_slice(&len.to_le_bytes());
}

fn version(file: &str, description: &str) -> Vec<u8> {
    let display = include_str!("../VERSION").trim();
    assert_eq!(display, env!("CARGO_PKG_VERSION"));
    let number: Vec<u16> = display.split('.').map(|v| v.parse().unwrap()).collect();
    let [major, minor, patch] = number[..] else {
        panic!("expected major.minor.patch");
    };
    let ms = u32::from(major) << 16 | u32::from(minor);
    let ls = u32::from(patch) << 16;
    let mut data = Vec::new();
    block(&mut data, "VS_VERSION_INFO", 52, false, |out| {
        // VS_FIXEDFILEINFO: Windows NT, VFT_APP, no prerelease flags.
        for value in [
            0xfeef04bd, 0x10000, ms, ls, ms, ls, 0x3f, 0, 0x40004, 1, 0, 0, 0,
        ] {
            dword(out, value);
        }
        block(out, "StringFileInfo", 0, true, |out| {
            block(out, "040904B0", 0, true, |out| {
                for (key, value) in [
                    ("ProductName", "Atlas"),
                    ("ProductVersion", display),
                    ("FileVersion", display),
                    ("FileDescription", description),
                    ("InternalName", file.trim_end_matches(".exe")),
                    ("OriginalFilename", file),
                ] {
                    let units = u16::try_from(value.encode_utf16().count() + 1).unwrap();
                    block(out, key, units, true, |out| wide(out, value));
                }
            });
        });
        block(out, "VarFileInfo", 0, true, |out| {
            block(out, "Translation", 4, false, |out| {
                word(out, 0x409);
                word(out, 1200);
            });
        });
    });
    data
}

// Fixed-size RESOURCEHEADER with numeric type and name.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    dword(out, data.len().try_into().unwrap());
    dword(out, 32);
    for value in [0xffff, kind, 0xffff, id, 0, 0] {
        word(out, value);
    }
    word(out, if kind == 0 { 0 } else { 0x30 });
    word(out, if kind == 0 { 0 } else { 0x409 });
    dword(out, 0);
    dword(out, 0);
    out.extend(data);
    align(out);
}

fn main() {
    println!("cargo::rerun-if-changed=../VERSION");
    println!("cargo::rerun-if-changed=../docs/atlas.ico");
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    let (bin, file, description) = match env!("CARGO_PKG_NAME") {
        "atlas-desktop" => ("atlas-desktop", "Atlas.exe", "Atlas"),
        "atlas" => ("atlas", "atlas-cli.exe", "Atlas command line"),
        _ => unreachable!(),
    };
    let dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut out = Vec::new();
    resource(&mut out, 0, 0, &[]);
    resource(&mut out, 16, 1, &version(file, description));

    // RT_GROUP_ICON mirrors the ICO directory, replacing offsets with
    // IDs of RT_ICON resources. Reuse the same 64px PNG in egui.
    let ico = include_bytes!("../docs/atlas.ico");
    assert_eq!(&ico[..6], &[0, 0, 1, 0, 7, 0]);
    let mut group = ico[..6].to_vec();
    for (i, size) in [16, 24, 32, 48, 64, 128, 0].into_iter().enumerate() {
        let start = 6 + i * 16;
        let entry = &ico[start..start + 16];
        assert_eq!(entry[..2], [size, size]);
        let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(entry[12..].try_into().unwrap()) as usize;
        let png = &ico[offset..offset + len];
        let id = i as u16 + 1;
        resource(&mut out, 3, id, png);
        group.extend(&entry[..12]);
        word(&mut group, id);
        if size == 64 {
            fs::write(dir.join("atlas.png"), png).unwrap();
        }
    }
    resource(&mut out, 14, 1, &group);
    let res = dir.join("atlas.res");
    fs::write(&res, out).unwrap();
    println!("cargo::rustc-link-arg-bin={bin}={}", res.display());
}
