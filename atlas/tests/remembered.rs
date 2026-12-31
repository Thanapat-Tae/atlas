#![cfg(windows)]
use atlas::{Index, Query, locations::Cursor};
use std::{fs, io, path::Path};

#[test]
fn folder_clues_are_original_components_within_the_grant() {
    let root = Path::new(r"C:\Outer\Ｃａｆé");
    let file = root.join(r"Acme\東京\Acme\contract.txt");
    let query = Query::parse("東京 café acme acme contract").unwrap();
    assert_eq!(
        query.matched_folders(&file, root),
        ["Ｃａｆé", "東京", "Acme"]
    );
    let inaccessible = Query::parse("outer").unwrap();
    assert!(inaccessible.matched_folders(&file, root).is_empty());
    assert!(
        inaccessible
            .matched_folders(&file, Path::new(""))
            .is_empty()
    );
    let repeated = Query::parse("contract acme").unwrap();
    assert!(
        repeated
            .matched_folders(&file, Path::new(r"C:\Other"))
            .is_empty()
    );
    assert!(
        repeated
            .matched_folders(&root.join("contract acme.txt"), root)
            .is_empty()
    );
}

#[test]
fn malformed_queries_keep_their_errors() {
    use atlas::Error;
    for (text, error) in [
        ("acme \"contract", Error::Quote),
        ("acme \"\"", Error::Empty),
        ("acme name:", Error::Empty),
        ("contract acme content:secret", Error::Content),
        ("contract acme folder:", Error::Metadata),
        ("acme ext:x,", Error::Filter),
        ("acme type:", Error::Filter),
        ("contract size:unknown", Error::Metadata),
        ("contract modified:2025-02-29", Error::Metadata),
    ] {
        assert_eq!(Query::parse(text).err(), Some(error));
    }
}

#[test]
fn folder_hits_cross_batches_and_discard_renamed_lookahead() -> io::Result<()> {
    let root = std::env::temp_dir().join(format!("atlas-tiers-{}", std::process::id()));
    fs::create_dir(&root)?;
    let a = root.join("Acme A");
    let z = root.join("Acme Z");
    fs::create_dir(&a)?;
    fs::create_dir(&z)?;
    for dir in [&a, &z] {
        fs::write(dir.join("contract acme.txt"), [])?;
        fs::write(dir.join("contract.txt"), [])?;
        fs::create_dir(dir.join("Contract"))?;
        fs::write(dir.join("Contract/notes.txt"), [])?;
    }
    let q = Query::parse("contract acme").unwrap();
    let first = Index::scan(&a)?;
    let second = Index::scan(&z)?;
    let expected = [
        a.join("contract acme.txt"),
        z.join("contract acme.txt"),
        a.join("contract.txt"),
        z.join("contract.txt"),
        a.join("Contract/notes.txt"),
        z.join("Contract/notes.txt"),
    ];
    assert_eq!(
        first.search(&q, 10).paths,
        [&expected[0], &expected[2], &expected[4]]
    );
    let roots = [&second, &first];
    let mut cursor = Cursor::default();
    for offset in [0, 2, 4, 2, 0] {
        let (page, _) = cursor.deliver(&roots, &q, offset, 2, || false).unwrap();
        assert_eq!(page.paths, expected[offset..offset + 2]);
    }
    let mut cursor = Cursor::default();
    cursor.deliver(&roots, &q, 0, 2, || false).unwrap();
    fs::rename(&expected[2], a.join("old.txt"))?;
    assert!(cursor.deliver(&roots, &q, 2, 2, || false).is_none());
    fs::remove_dir_all(root)
}

// Stable IDs A..Q. No dependency on the temp folder's name or timestamps.
const FILES: &[&str] = &[
    "Acme/contract.docx",           // A
    "Acme/contract draft.pdf",      // B
    "Other/contract acme.txt",      // C
    "Acme/Contract/notes.txt",      // D
    "Acme/Contract/Acme/record.md", // E
    "Other/contract.docx",          // F
    "Other/acme contract.txt",      // G
    "Other/acme.pdf",               // H
    "Other/contractor.txt",         // I
    "Ｃａｆé/東京/請求書.pdf",      // J
    "C++/v1.2/build-42.log",        // K
    "Other/Final Report.txt",       // L
    "Final Report/notes.md",        // M
    "Other/-draft.txt",             // N
    "Other/Banana.txt",             // O
    "Other/Report.zip",             // P
    "Acme/notes.md",                // Q
];

// Filename hits retain their old rank. Mixed and folder hits use name/path order.
const EXPECTED: &[(&str, &str)] = &[
    ("contract acme", "CGBADE"),
    ("acme contract", "GCBADE"),
    ("acme", "HGCBAQDE"),
    ("contract", "AFCBIGDE"),
    ("contract contract acme", "CGBADE"),
    ("contract acme acme", "CGBADE"),
    ("contract acme ext:docx", "A"),
    ("contract acme type:pdf", "B"),
    ("contract acme ext:txt,md", "CGDE"),
    ("contract acme -draft", "CGADE"),
    ("contract acme -ext:txt", "BAE"),
    ("contract acme -folder:acme", "CG"),
    ("folder:Acme contract", "ABDE"),
    ("folder:acme/contract", "DE"),
    ("name:contract acme", "CGBA"),
    ("name:acme contract", "GC"),
    ("\"acme\" contract", "GC"),
    ("\"contract acme\"", "C"),
    ("\"acme contract\"", "G"),
    ("\"contract\" acme", "CGBA"),
    ("cont\"ract\" acme", "CGBA"),
    ("contract -acme", "AFBIDE"),
    ("contract acme size:0", "CGBADE"),
    ("contract acme size:>0", ""),
    ("contract acme modified:>=1970-01-01", "CGBADE"),
    ("contract acme modified:<1970-01-01", ""),
    ("東京 café", "J"),
    ("請求 café", "J"),
    ("CAFE\u{301} ext:pdf", "J"),
    ("東京 \"請求書\"", "J"),
    ("\"東京\"", ""),
    ("c++ 42", "K"),
    ("v1.2 c++", "K"),
    ("v1.2 -build", ""),
    ("final report", "LM"),
    ("report", "PLM"),
    ("\"final report\"", "L"),
    ("name:\"final report\"", "L"),
    ("folder:\"final report\"", "M"),
    ("\"-draft\"", "N"),
    ("ana ana", "O"),
    ("zip", "P"),
    ("report folder:other", "PL"),
    ("unknown:value", ""),
    ("acme/contract", ""),
    ("ungranted", ""),
    ("absent", ""),
    ("notes acme", "QD"),
];

#[test]
fn remembered_folder_order() -> io::Result<()> {
    let sandbox = std::env::temp_dir().join(format!("ungranted-{}", std::process::id()));
    fs::create_dir(&sandbox)?;
    let root = sandbox.join("library");
    for item in FILES {
        let file = root.join(item);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, [])?;
    }
    let index = Index::scan(&root)?;
    let mut misses = Vec::new();
    for &(text, expected) in EXPECTED {
        let q = Query::parse(text).unwrap();
        let rows = Cursor::default().batch(&[&index], &q, 0, || false).unwrap();
        let order: String = rows
            .paths
            .iter()
            .map(|file| {
                let n = FILES
                    .iter()
                    .position(|item| file.strip_prefix(&root).unwrap() == Path::new(item))
                    .unwrap();
                char::from(b'A' + u8::try_from(n).unwrap())
            })
            .collect();
        println!("ORDER\t{text}\t{order}\t{expected}");
        if expected != order {
            misses.push(text);
        }
    }
    fs::remove_dir_all(sandbox)?;
    assert!(misses.is_empty(), "{misses:?}");
    Ok(())
}
