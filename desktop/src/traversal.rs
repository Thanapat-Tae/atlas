use super::*;
use std::fs;
#[test]
fn srch_6_exact_before_fragment_and_no_ceiling() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("atlas-order-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let other = dir.join("other");
    fs::create_dir(&other)?;
    for i in 0..260 {
        fs::File::create_new(dir.join(format!("a report {i:03}.txt")))?;
    }
    let exact = dir.join("report.txt");
    fs::File::create_new(&exact)?;
    let one = Index::scan(&dir)?;
    let two = Index::scan(&other)?;
    let mut observed = vec![];
    for roots in [vec![&one], vec![&one, &two]] {
        let mut browse = None;
        let page = describe(&mut browse, &roots, "report", || false)
            .ok_or(std::io::ErrorKind::InvalidData)?;
        let first = page.hits.first().is_some_and(|h| h.path == exact);
        println!(
            "roots={} rows={} exact first={first} status={}",
            roots.len(),
            page.hits.len(),
            page.status
        );
        let mut count = page.hits.len();
        let mut current = page;
        while current.batch.is_some_and(|b| b.more) {
            current = browse
                .as_mut()
                .and_then(|b| b.fetch(&roots, count, || false))
                .ok_or(std::io::ErrorKind::InvalidData)?;
            count += current.hits.len();
        }
        observed.push((first, count));
    }
    fs::remove_dir_all(dir)?;
    assert_eq!(observed, vec![(true, 261), (true, 261)]);
    Ok(())
}

// SRCH-6. Build the expected order directly from the fixture recipe, outside
// the matcher. Equal folded names in different roots straddle batch edges.
#[test]
fn srch_6_ordered_traversal_matrix() -> std::io::Result<()> {
    use std::io::ErrorKind::InvalidData;
    let dir = std::env::temp_dir().join(format!("atlas-matrix-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for n in [0, 1, 199, 200, 201, 400, 500, 501, 10001] {
        let a = dir.join(format!("{n}-a"));
        let z = dir.join(format!("{n}-z"));
        fs::create_dir(&a)?;
        fs::create_dir(&z)?;
        let mut expected = vec![];
        for i in 0..n {
            let root = if i % 3 == 1 { &z } else { &a };
            let num = i - i32::from(i % 3 == 1);
            let (tier, name) = match num {
                0 => (0, "report.txt".to_owned()),
                2..=202 => (1, format!("report {num:05}.txt")),
                _ => (2, format!("a report {num:05}.txt")),
            };
            let path = root.join(&name);
            // The two exact matches share an identity. Both distinct paths
            // must keep their positions even when the snapshot order is reversed.
            if i == 1 {
                fs::hard_link(a.join(&name), &path)?;
            } else {
                fs::File::create_new(&path)?;
            }
            expected.push((tier, name, path));
        }
        fs::File::create_new(z.join("report omit.txt"))?;
        fs::File::create_new(a.join("report.pdf"))?;
        expected.sort();
        let left = Index::scan(&a)?;
        let right = Index::scan(&z)?;
        let roots = [&right, &left];
        let mut state = None;
        let mut page =
            describe(&mut state, &roots, "report -omit ext:txt", || false).ok_or(InvalidData)?;
        let mut pos = 0;
        loop {
            assert!(page.hits.len() <= 200);
            let b = page.batch.ok_or(InvalidData)?;
            assert_eq!(b.start, pos);
            for h in &page.hits {
                assert_eq!(Some(&h.path), expected.get(pos).map(|(_, _, p)| p));
                pos += 1;
            }
            assert_eq!(pos, b.shown);
            assert_eq!(b.more, pos < expected.len());
            if !b.more {
                break;
            }
            assert!(!page.hits.is_empty());
            page = state
                .as_mut()
                .and_then(|s| s.fetch(&roots, pos, || false))
                .ok_or(InvalidData)?;
        }
        assert_eq!(pos, expected.len());
        println!("ordered {pos} rows · {}", page.status);
        while pos > 0 {
            let back = state
                .as_mut()
                .and_then(|s| s.fetch(&roots, pos - 1, || false))
                .ok_or(InvalidData)?;
            let batch = back.batch.ok_or(InvalidData)?;
            assert_eq!(batch.shown, expected.len());
            assert_eq!(batch.start + back.hits.len(), pos);
            assert!(batch.start < pos);
            for h in back.hits.iter().rev() {
                pos -= 1;
                assert_eq!(Some(&h.path), expected.get(pos).map(|(_, _, p)| p));
            }
        }
        if n == 501 {
            let active = state.as_mut().ok_or(InvalidData)?;
            let back = active.fetch(&roots, 199, || false).ok_or(InvalidData)?;
            // The first 200 are now split at the viewport. Load both
            // pieces backwards and verify all 200 positions, including zero.
            let head = active.fetch(&roots, 0, || false).ok_or(InvalidData)?;
            assert_eq!(head.batch.ok_or(InvalidData)?.start, 0);
            assert_eq!(back.batch.ok_or(InvalidData)?.start, head.hits.len());
            assert_eq!(head.hits.len() + back.hits.len(), 200);
            for (i, h) in head.hits.iter().chain(&back.hits).enumerate() {
                assert_eq!(Some(&h.path), expected.get(i).map(|(_, _, p)| p));
            }
            assert_eq!(
                back.hits.last().map(|h| &h.path),
                expected.get(199).map(|(_, _, p)| p)
            );
            let removed = expected.get(200).ok_or(InvalidData)?;
            fs::remove_file(&removed.2)?;
            assert!(active.fetch(&roots, 200, || false).is_none());
        }
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn ui_1_srch_5_first_viewport_then_complete_window() -> std::io::Result<()> {
    use std::io::ErrorKind::InvalidData;
    let dir = std::env::temp_dir().join(format!("atlas-viewport-{}", std::process::id()));
    fs::create_dir(&dir)?;
    for i in 0..401 {
        fs::File::create_new(dir.join(format!("report {i:04}.txt")))?;
    }
    let idx = Index::scan(&dir)?;
    let indexes = [&idx];
    let mut state = None;
    let first = describe(&mut state, &indexes, "report", || false).ok_or(InvalidData)?;
    let n = first.hits.len();
    let mut cursor = state.ok_or(InvalidData)?;
    let second = cursor.fetch(&indexes, n, || false).ok_or(InvalidData)?;
    let total = n + second.hits.len();
    fs::remove_dir_all(dir)?;
    assert_eq!(n, 24);
    assert_eq!(total, 200);
    assert_eq!(second.batch.ok_or(InvalidData)?.start, n);
    assert!(second.status.starts_with("200 shown"));
    Ok(())
}
