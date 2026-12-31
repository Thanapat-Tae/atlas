#![windows_subsystem = "windows"]
#![deny(unsafe_code)]
// DIST-1. Windows Installer owns file transactions, shortcut, ARP and rollback.
// This helper only preflights the planned paths and offers post-commit cleanup.
#[allow(unsafe_code)]
#[path = "../windows/maintenance.rs"]
mod windows;
use std::{
    fs,
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    process::ExitCode,
};

const PAYLOAD: [&str; 4] = [
    "Atlas.exe",
    "atlas-cli.exe",
    "README.txt",
    "THIRD-PARTY.txt",
];
const MENU: &str = "Atlas Filename Finder.lnk";
fn refuse() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
fn safe_attributes(attributes: u32) -> bool {
    attributes & (0x400 | 0x1000 | 0x40000 | 0x400000) == 0
}
fn ordinary(path: &Path, directory: bool) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta)
            if safe_attributes(meta.file_attributes())
                && if directory {
                    meta.is_dir()
                } else {
                    meta.is_file()
                } =>
        {
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(refuse()),
    }
}
fn chain(dir: &Path) -> io::Result<()> {
    use std::path::{Component, Prefix};
    if !matches!(dir.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        || !dir.is_absolute()
        || dir.components().any(|c| c == Component::ParentDir)
    {
        return Err(refuse());
    }
    for path in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        ordinary(path, true)?;
    }
    Ok(())
}
fn read_exclusive(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    if !ordinary(path, false)? {
        return Err(refuse());
    }
    let mut buf = Vec::new();
    // Request write access without writing. Reject mapped or in-use images.
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(0x0030_0000)
        .open(path)?
        .take(limit + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(refuse());
    }
    Ok(buf)
}
fn check(
    local: &Path,
    programs: &Path,
    install: &Path,
    menu: &Path,
    existing: bool,
) -> io::Result<()> {
    if install != local.join("Programs").join("Atlas") || menu != programs {
        return Err(refuse());
    }
    chain(install)?;
    chain(menu)?;
    let link = menu.join(MENU);
    let sums = install.join("SHA256SUMS.txt");
    if !existing {
        for name in PAYLOAD {
            if ordinary(&install.join(name), false)? {
                return Err(refuse());
            }
        }
        if ordinary(&link, false)? || ordinary(&sums, false)? {
            return Err(refuse());
        }
        return Ok(());
    }
    let raw = read_exclusive(&sums, 1024)?;
    let records = std::str::from_utf8(&raw).map_err(|_| refuse())?;
    if records.lines().count() != 4 {
        return Err(refuse());
    }
    for name in PAYLOAD {
        let bytes = read_exclusive(&install.join(name), 128 * 1024 * 1024)?;
        let digest = windows::hash(&bytes)?;
        if !records.lines().any(|r| r == format!("{digest}  {name}")) {
            return Err(refuse());
        }
    }
    if ordinary(&link, false)? {
        let bytes = read_exclusive(&link, 1024 * 1024)?;
        let target = install.join("Atlas.exe");
        let s = target.to_str().ok_or_else(refuse)?;
        let wide: Vec<_> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        if !bytes.windows(wide.len()).any(|v| v == wide)
            && !bytes.windows(s.len()).any(|v| v == s.as_bytes())
        {
            return Err(refuse());
        }
    }
    Ok(())
}
fn run() -> io::Result<bool> {
    let args: Vec<_> = std::env::args_os().skip(1).take(8).collect();
    let local = windows::folder(&windows::LOCAL)?;
    match args.as_slice() {
        [remove] if remove == "remove" => {
            let dir = local.join("AtlasAlpha-v1");
            chain(&dir)?;
            if ordinary(&dir, true)?
                && windows::prompt(
                    "Also remove the saved Atlas filename index, locations and exclusions?\n\nPortable and installed copies share this data. Original files and preferences will stay on disk.\n\nChoose No to keep locations and index data.",
                    true,
                )
                && atlas::session::forget(&dir).is_err()
            {
                windows::prompt(
                    "Atlas was removed. Some index data could not be safely removed. Use the portable copy to check Settings.",
                    false,
                );
            }
            Ok(true)
        }
        [op, dir, menu, known, level, removing] if op == "check" => {
            let programs = windows::folder(&windows::MENU)?;
            check(
                &local,
                &programs,
                Path::new(dir),
                Path::new(menu),
                known != "x",
            )?;
            Ok(removing != "x"
                || level == "2"
                || windows::prompt(
                    "Install Atlas Filename Finder for this user? Close other copies first. Your saved locations, index and preferences will be kept.",
                    true,
                ))
        }
        _ => Err(refuse()),
    }
}
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(_) => {
            if std::env::args_os().nth(5).is_some_and(|level| level == "2") {
                return ExitCode::FAILURE;
            }
            windows::prompt(
                "Atlas could not verify its installation or data locations. Close Atlas, check for changed files or redirected folders, and try again. No files were approved for removal.",
                false,
            );
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dist_1_clean_conflicts_running_upgrade_and_removal() -> io::Result<()> {
        let local = std::env::temp_dir().join(format!("atlas-plan-{}", std::process::id()));
        fs::create_dir(&local)?;
        let app = local.join("Programs").join("Atlas");
        let menu = local.join("Start");
        check(&local, &menu, &app, &menu, false)?;
        assert!(check(&local, &menu, &local, &menu, false).is_err());
        assert!(check(&local, &menu, &app, &local, false).is_err());
        assert!(chain(&local.join("..").join("other")).is_err());
        fs::create_dir_all(&app)?;
        fs::create_dir(&menu)?;
        let link = menu.join(MENU);
        fs::write(&link, b"different target")?;
        assert!(check(&local, &menu, &app, &menu, false).is_err());
        fs::remove_file(&link)?;
        let mut rows = Vec::new();
        for name in PAYLOAD {
            fs::write(app.join(name), name.as_bytes())?;
            rows.push(format!("{}  {name}", windows::hash(name.as_bytes())?));
        }
        assert!(check(&local, &menu, &app, &menu, false).is_err());
        assert!(check(&local, &menu, &app, &menu, true).is_err());
        fs::write(app.join("SHA256SUMS.txt"), rows.join("\r\n"))?;
        fs::write(app.join("mine.txt"), b"keep")?;
        let exe = app.join("Atlas.exe");
        fs::write(&link, exe.to_string_lossy().as_bytes())?;
        check(&local, &menu, &app, &menu, true)?;
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&exe)?;
        assert!(check(&local, &menu, &app, &menu, true).is_err());
        drop(held);
        fs::write(&link, b"unrelated target")?;
        assert!(check(&local, &menu, &app, &menu, true).is_err());
        fs::remove_file(&link)?;
        fs::write(&exe, b"unexpected content")?;
        assert!(check(&local, &menu, &app, &menu, true).is_err());
        assert_eq!(fs::read(app.join("mine.txt"))?, b"keep");
        fs::remove_dir_all(local)
    }
    #[test]
    fn dist_1_do_not_open_redirected_or_offline_payloads() {
        assert!(safe_attributes(0x80));
        for flag in [0x400, 0x1000, 0x40000, 0x400000] {
            assert!(!safe_attributes(flag | 0x10));
        }
    }
}
