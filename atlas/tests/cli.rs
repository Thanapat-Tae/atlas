use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

struct Fixture(PathBuf);

impl Fixture {
    fn new(id: &str) -> io::Result<Self> {
        let root = std::env::temp_dir().join(format!("atlas-{}-{id}", std::process::id()));
        fs::create_dir(&root)?;
        let dir = Self(root);
        fs::create_dir(dir.0.join("Archive"))?;
        for name in [
            "Annual Financial Report.pdf",
            "Archive/Report on Finances.xlsx",
            "Draft Financial Report.docx",
            "東京 – Budget.txt",
            "รายงาน.txt",
            "预算.TXT",
            "Ｆｉｎａｌ.txt",
            "Résumé.txt",
        ] {
            fs::write(dir.0.join(name), b"needle-only-in-contents")?;
        }
        Ok(dir)
    }
    fn run(&self, query: &str) -> io::Result<Output> {
        Command::new(env!("CARGO_BIN_EXE_atlas"))
            .arg("search")
            .arg(&self.0)
            .arg(query)
            .arg("--json")
            .output()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn idx_2_srch_1_2_3_names_only() -> io::Result<()> {
    let root = Fixture::new("query")?;
    for (query, n) in [
        ("fin rep -draft", 2),
        ("\"financial report\" -draft", 1),
        ("ext:pdf,xlsx", 2),
        ("name:budget", 1),
        ("東京", 1),
        ("ราย", 1),
        ("预", 1),
        ("fin ext:txt", 1),
        ("rés", 1),
        ("resume", 0),
        ("needle-only-in-contents", 0),
        // A bare folder word now finds its file. Explicit names and phrases stay filename-only.
        ("name:archive", 0),
        ("\"archive\"", 0),
        ("archive", 1),
        ("archive finances", 1),
        ("archive -finances", 0),
    ] {
        let result = root.run(query)?;
        assert_eq!(
            result.status.code(),
            Some(i32::from(n == 0)),
            "case {query}"
        );
        if query == "archive" {
            assert!(String::from_utf8_lossy(&result.stdout).contains("Report on Finances.xlsx"));
        }
        let text = String::from_utf8_lossy(&result.stdout);
        assert!(
            text.contains(&format!("\"total\":{n},")),
            "case {query}: {text}"
        );
    }
    Ok(())
}
#[test]
fn srch_4_invalid_queries_are_private() -> io::Result<()> {
    let root = Fixture::new("errors")?;
    for q in [
        "\"unfinished",
        "content:private",
        "ext:",
        &"x".repeat(1025),
        &"x ".repeat(33),
    ] {
        let output = root.run(q)?;
        assert_eq!(output.status.code(), Some(2));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(q));
    }
    Ok(())
}
#[test]
fn srch_6_repeated_search_reuses_snapshot() -> io::Result<()> {
    let root = Fixture::new("repeat")?;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atlas"))
        .arg("serve")
        .arg(&root.0)
        .args(["--limit", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = cmd.stdin.take().ok_or_else(|| io::Error::other("pipe"))?;
    stdin.write_all(b"report\nreport\n")?;
    drop(stdin);
    let out = cmd.wait_with_output()?;
    assert!(out.status.success());
    let response = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<_> = response.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines.first(), lines.last());
    assert!(response.contains("\"total\":3,"));
    assert_eq!(response.matches("Annual Financial Report.pdf").count(), 2);
    Ok(())
}

#[test]
fn srch_5_live_unicode_and_bad_frames() -> io::Result<()> {
    let root = Fixture::new("live")?;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_atlas"))
        .arg("serve")
        .arg(&root.0)
        .arg("--live")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = cmd.stdin.take().ok_or_else(|| io::Error::other("stdin"))?;
    input.write_all(b"fin rep\n\xff\n")?;
    input.write_all(&vec![b'a'; 5000])?;
    input.write_all("\n東京\n".as_bytes())?;
    drop(input);
    let out = cmd.wait_with_output()?;
    assert!(out.status.success());
    let data = String::from_utf8_lossy(&out.stdout);
    assert_eq!(data.lines().count(), 4);
    assert!(
        data.lines()
            .last()
            .is_some_and(|s| s.contains("東京 – Budget.txt"))
    );
    Ok(())
}

#[test]
fn srch_2_4_6_7_alpha_examples() -> io::Result<()> {
    let root = Fixture::new("examples")?;
    for (q, count) in [
        ("fin rep", 3),
        ("\"financial report\"", 2),
        ("ext:pdf -draft", 1),
        ("預", 0),
        ("f", 4),
        ("rep fin", 3),
        ("FiN　rep -draft", 2),
        // Full-width Final.txt is a third positive alongside both reports.
        ("fin -\"draft financial\"", 3),
    ] {
        let run = root.run(q)?;
        let json = String::from_utf8_lossy(&run.stdout);
        assert!(json.contains(&format!("\"total\":{count},")), "{q} {json}");
        assert!(json.contains("\"incomplete\":false"));
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn bg_3_idx_7_9_restore_and_reconcile() -> io::Result<()> {
    let root = Fixture::new("snapshot")?;
    let cache = root.0.join("AtlasAlpha-v1");
    fs::create_dir(&cache)?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_atlas"))
            .env("ATLAS_STATE", &cache)
            .args(args)
            .output()
    };
    // Cache and scope must be disjoint.
    assert!(
        !run(&[
            "serve",
            root.0.to_str().ok_or(io::ErrorKind::InvalidData)?,
            "--remember"
        ])?
        .status
        .success()
    );
    let scope = root.0.join("Archive");
    let dir = scope.to_str().ok_or(io::ErrorKind::InvalidData)?;
    let scan = || run(&["serve", dir, "--remember"]);
    assert!(scan()?.status.success());
    let image = cache.join("names.v1");
    let initial = fs::read(&image)?;
    assert!(initial.windows(7).any(|s| s == b"Report "));
    fs::write(cache.join("names.1.pending"), b"partial")?;
    assert!(run(&["recall"])?.status.success());
    fs::rename(
        scope.join("Report on Finances.xlsx"),
        scope.join("Moved.xlsx"),
    )?;
    fs::create_dir(scope.join("nested"))?;
    fs::write(scope.join("nested/東京.txt"), b"")?;
    assert!(scan()?.status.success());
    assert_ne!(initial, fs::read(&image)?);
    fs::write(&image, b"truncated")?;
    assert!(scan()?.status.success());
    let recovered = fs::read(&image)?;
    assert!(recovered.windows(5).any(|s| s == b"Moved"));
    fs::rename(&scope, root.0.join("offline"))?;
    let absent = run(&["recall"])?;
    assert_eq!(absent.status.code(), Some(3));
    assert!(absent.stdout.is_empty());
    fs::create_dir(&scope)?;
    assert_eq!(run(&["recall"])?.status.code(), Some(3));
    assert_eq!(fs::read(&image)?, recovered);
    fs::remove_dir(&scope)?;
    fs::rename(root.0.join("offline"), &scope)?;
    assert!(run(&["recall"])?.status.success());
    fs::write(cache.join("scope.v1"), b"broken")?;
    assert!(run(&["recall"])?.status.success());
    fs::write(cache.join("scope.backup.v1"), b"broken")?;
    assert_eq!(run(&["recall"])?.status.code(), Some(3));
    Ok(())
}

#[cfg(windows)]
#[test]
fn sec_4_srch_8_access_lost_between_queries() -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let root = Fixture::new("revoke")?;
    let idx = atlas::Index::scan(&root.0)?;
    let query = atlas::Query::parse("budget").map_err(|_| io::Error::other("parse"))?;
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.0.join("東京 – Budget.txt"))?;
    let result = idx.search(&query, 20);
    assert!(result.paths.is_empty());
    assert_eq!(result.total, 0);
    drop(locked);
    assert_eq!(idx.search(&query, 20).total, 1);
    Ok(())
}

#[test]
fn idx_7_8_9_offline_and_links() -> io::Result<()> {
    let fixture = Fixture::new("links")?;
    let home = fixture.0.join("Archive");
    let mut deep = home.clone();
    for _ in 0..14 {
        deep.push("nested-folder-123456789");
    }
    fs::create_dir_all(&deep)?;
    fs::hard_link(home.join("Report on Finances.xlsx"), deep.join("東京.xlsx"))?;
    let q = atlas::Query::parse("").map_err(|_| io::Error::other("parse"))?;
    let idx = atlas::Index::scan(&home)?;
    assert_eq!(idx.search(&q, 20).total, 2);
    fs::rename(&home, fixture.0.join("Elsewhere"))?;
    assert!(idx.offline());
    fs::create_dir(&home)?;
    assert!(idx.offline());
    fs::write(home.join("Report on Finances.xlsx"), b"replacement")?;
    assert!(idx.search(&q, 20).paths.is_empty());
    Ok(())
}

#[test]
fn loc_6_original_filename_byte_ranges() -> io::Result<()> {
    let root = Fixture::new("spans")?;
    for (q, ranges) in [
        ("fin rep ext:pdf", "[[7,10],[17,20],[24,27]]"),
        ("\"financial report\" ext:pdf", "[[7,23],[24,27]]"),
        ("fin ext:txt", "[[0,9],[16,19]]"),
        ("budget", "[[11,17]]"),
        ("ราย", "[[0,9]]"),
        ("预", "[[0,3]]"),
    ] {
        let result = root.run(q)?;
        let json = String::from_utf8_lossy(&result.stdout);
        assert!(
            json.contains(&format!("\"name_ranges\":[{ranges}]")),
            "ranges for {q}"
        );
    }
    Ok(())
}

#[test]
fn sec_1_ext_1_4_5_content_fails_closed() -> io::Result<()> {
    let root = Fixture::new("blocked")?;
    for ext in ["txt", "pdf", "docx", "xlsx", "pptx"] {
        let f = root.0.join(format!("trap.{ext}"));
        fs::write(f, b"private-canary")?;
        let request = root.run(&format!("content:private-canary ext:{ext}"))?;
        let json = String::from_utf8_lossy(&request.stdout);
        assert_eq!(request.status.code(), Some(2));
        assert!(json.contains("CONTENTS_UNAVAILABLE") && json.contains("SANDBOX_UNVERIFIED"));
        assert!(!json.contains("private-canary"));
        assert_eq!(root.run("private-canary")?.status.code(), Some(1));
    }
    Ok(())
}

#[test]
fn srch_4_sec_6_json_folder_and_oversize_errors() -> io::Result<()> {
    let fixture = Fixture::new("bad-json")?;
    let missing = Command::new(env!("CARGO_BIN_EXE_atlas"))
        .arg("search")
        .arg(fixture.0.join("missing-secret"))
        .args(["secret", "--json"])
        .output()?;
    assert_eq!(missing.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&missing.stdout).contains("FOLDER_UNAVAILABLE"));
    let large = fixture.run(&"x".repeat(5000))?;
    assert_eq!(large.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&large.stdout).contains("QUERY_TOO_LONG"));
    for output in [large, missing] {
        assert!(!String::from_utf8_lossy(&output.stdout).contains("secret"));
        assert!(output.stderr.is_empty());
    }
    Ok(())
}

#[test]
fn f3_srch_4_initial_bom_only() -> io::Result<()> {
    let fixture = Fixture::new("bom")?;
    fs::write(fixture.0.join("\u{feff}Marked.txt"), b"")?;
    for initial in ["", "\u{feff}"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_atlas"))
            .arg("serve")
            .arg(&fixture.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut input = child.stdin.take().ok_or_else(|| io::Error::other("pipe"))?;
        write!(
            input,
            "{initial}budget\nbudget\n\u{feff}budget\n\u{feff}marked\n"
        )?;
        drop(input);
        let out = child.wait_with_output()?;
        let json = String::from_utf8_lossy(&out.stdout);
        assert_eq!(json.lines().count(), 4);
        for (line, n) in json.lines().zip([1, 1, 0, 1]) {
            assert!(line.contains(&format!("\"total\":{n},")));
        }
    }
    Ok(())
}
#[cfg(windows)]
#[test]
fn f5_loc_6_canonical_accents() -> io::Result<()> {
    let fixture = Fixture::new("accent")?;
    for s in ["café", "cafe\u{301}"] {
        fs::write(fixture.0.join(format!("{s}.txt")), b"")?;
    }
    for q in ["café", "cafe\u{301}"] {
        let result = fixture.run(q)?;
        let json = String::from_utf8_lossy(&result.stdout);
        assert!(json.contains("\"total\":2,") && json.contains("[0,5]") && json.contains("[0,6]"));
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn f2_f7_idx_4_arm_before_walk() -> io::Result<()> {
    let fixture = Fixture::new("watch")?;
    let mut watch = atlas::Watcher::start(&fixture.0)?;
    // No sleep. A change after registration and before enumeration must persist.
    let path = fixture.0.join("arrived.txt");
    fs::write(&path, b"test")?;
    assert!(watch.wait(5000)?);
    let file = fs::File::options().append(true).open(&path)?;
    for _ in 0..120 {
        writeln!(&file, "record")?;
    }
    file.set_modified(
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000),
    )?;
    drop(file);
    assert!(!watch.wait(250)?);
    let new = fixture.0.join("renamed.txt");
    let id = atlas::file_identity(&path)?;
    fs::rename(path, &new)?;
    assert!(watch.wait(5000)?);
    assert_eq!(id, atlas::file_identity(&new)?);
    fs::remove_file(new)?;
    assert!(watch.wait(5000)?);
    Ok(())
}
#[cfg(windows)]
#[test]
fn f7_idx_6_refresh_after_mid_walk_change_and_lost_notification() -> io::Result<()> {
    let fixture = Fixture::new("watch-burst")?;
    fs::write(fixture.0.join("seed.txt"), b"")?;
    let mut watcher = atlas::Watcher::start(&fixture.0)?;
    let late = fixture.0.join("late.txt");
    let mut inserted = None;
    let _snapshot = atlas::Index::scan_while(&fixture.0, |n| {
        if n > 0 && inserted.is_none() {
            inserted = Some(fs::write(&late, b""));
        }
        true
    })?;
    inserted.ok_or_else(|| io::Error::other("no in-walk callback"))??;
    assert!(watcher.wait(5000)?);
    let query = atlas::Query::parse("late").map_err(|_| io::Error::other("query"))?;
    assert_eq!(atlas::Index::scan(&fixture.0)?.search(&query, 200).total, 1);
    // Simulate loss of all hints. The periodic path must discard the old view
    // and rebuild from disk, including removals, without trusting event records.
    drop(watcher);
    fs::remove_file(&late)?;
    fs::write(fixture.0.join("after-gap.txt"), b"")?;
    let watch = atlas::Watcher::start(&fixture.0)?;
    let rebuilt = atlas::Index::scan(&fixture.0)?;
    assert_eq!(rebuilt.search(&query, 200).total, 0);
    assert_eq!(
        rebuilt
            .search(
                &atlas::Query::parse("after-gap").map_err(|_| io::Error::other("gap"))?,
                200
            )
            .total,
        1
    );
    drop(watch);
    Ok(())
}
