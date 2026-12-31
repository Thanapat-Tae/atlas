#![forbid(unsafe_code)]
use crate as atlas;
use atlas::{Index, MAX_CHARS, MAX_RESULTS, Query};
use std::{
    io::{self, BufRead, Write},
    path::Path,
    process::ExitCode,
};

fn string(out: &mut impl Write, value: &str) -> io::Result<()> {
    write!(out, "\"")?;
    for ch in value.chars() {
        match ch {
            '"' => write!(out, "\\\"")?,
            '\\' => write!(out, "\\\\")?,
            '\0'..='\u{1f}' => write!(out, "\\u{:04x}", ch as u32)?,
            _ => write!(out, "{ch}")?,
        }
    }
    write!(out, "\"")
}

fn respond(
    out: &mut impl Write,
    idx: &Index,
    raw: &str,
    limit: usize,
    json: bool,
    cancelled: impl Fn() -> bool,
) -> io::Result<u8> {
    let query = match Query::parse(raw) {
        Ok(q) => q,
        Err(e) => {
            if e == atlas::Error::Content {
                if json {
                    writeln!(
                        out,
                        "{{\"version\":1,\"error\":\"CONTENTS_UNAVAILABLE\",\"reason\":\"SANDBOX_UNVERIFIED\",\"retryable\":false}}"
                    )?;
                } else {
                    eprintln!(
                        "Atlas: CONTENTS_UNAVAILABLE. Document isolation has not been verified. Search filenames instead."
                    );
                }
                return Ok(2);
            }
            if json {
                writeln!(out, "{{\"version\":1,\"error\":\"{}\"}}", e.code())?;
            } else {
                eprintln!("Atlas: {}", e.code());
            }
            return Ok(2);
        }
    };
    let Some(result) = idx.search_until(&query, limit, cancelled) else {
        writeln!(out, "{{\"version\":1,\"error\":\"CANCELLED\"}}")?;
        return Ok(4);
    };
    if idx.offline() {
        if json {
            writeln!(out, "{{\"version\":1,\"error\":\"FOLDER_UNAVAILABLE\"}}")?;
        } else {
            eprintln!("Atlas: FOLDER_UNAVAILABLE");
        }
        return Ok(3);
    }
    let skipped = idx.skipped + result.unavailable;
    let partial = skipped != 0 || idx.capped || result.message_limit || result.lower_bound;
    if json {
        write!(
            out,
            "{{\"version\":1,\"indexed\":{},\"empty\":{},\"total\":{},\"skipped\":{},\"capped\":{},\"unknown_filter\":{},\"incomplete\":{},\"lower_bound\":{},\"message_limit\":{},\"truncated\":{},\"paths\":[",
            if raw.trim().is_empty() && !result.lower_bound {
                result.total.to_string()
            } else {
                "null".into()
            },
            idx.count() == 0 && skipped == 0 && !idx.capped,
            result.total,
            skipped,
            idx.capped,
            query.unknown_filter,
            partial,
            result.lower_bound,
            result.message_limit,
            result.paths.len() < result.total
        )?;
        for (i, p) in result.paths.iter().enumerate() {
            if i > 0 {
                write!(out, ",")?;
            }
            string(out, &atlas::display_name(p.as_os_str()))?;
        }
        write!(out, "],\"name_ranges\":[")?;
        for (i, spans) in result.name_ranges.iter().enumerate() {
            if i != 0 {
                write!(out, ",")?;
            }
            write!(out, "[")?;
            for (n, [start, end]) in spans.iter().enumerate() {
                if n != 0 {
                    write!(out, ",")?;
                }
                write!(out, "[{start},{end}]")?;
            }
            write!(out, "]")?;
        }
        writeln!(
            out,
            "],\"source\":\"name\",\"content_state\":\"skipped\",\"content_reason\":\"SANDBOX_UNVERIFIED\"}}"
        )?;
    } else {
        for path in &result.paths {
            writeln!(out, "{}", atlas::display_name(path.as_os_str()))?;
        }
        if query.unknown_filter {
            eprintln!("Atlas: UNKNOWN_FILTER treated as plain text");
        }
        if partial {
            eprintln!(
                "Atlas: PARTIAL skipped={skipped} capped={} lower_bound={} message_limit={}",
                idx.capped, result.lower_bound, result.message_limit
            );
        }
        if result.total > limit {
            eprintln!(
                "Atlas: showing {} of {} snapshot matches",
                result.paths.len(),
                result.total
            );
        }
    }
    Ok(if partial {
        4
    } else if result.total == 0 {
        1
    } else {
        0
    })
}

const CAP: usize = 4 * MAX_CHARS + 2;
type Frame = Result<String, &'static str>;

fn frame(input: &mut impl BufRead) -> io::Result<Option<Frame>> {
    let mut line = Vec::with_capacity(CAP + 3);
    let mut over = false;
    loop {
        let part = input.fill_buf()?;
        if part.is_empty() {
            if line.is_empty() && !over {
                return Ok(None);
            }
            break;
        }
        let end = part.iter().position(|v| *v == b'\n');
        let n = end.unwrap_or(part.len());
        over |= n > CAP + 3 - line.len();
        if !over {
            line.extend(part.iter().take(n));
        }
        input.consume(n + usize::from(end.is_some()));
        if end.is_some() {
            break;
        }
    }
    over |= line.len() > CAP && !line.starts_with(b"\xef\xbb\xbf");
    Ok(Some(if over {
        Err("QUERY_TOO_LONG")
    } else {
        String::from_utf8(line).map_err(|_| "INVALID_UTF8")
    }))
}

// The streamed CLI keeps one ordered reply per input. In live mode only,
// a newer request invalidates the preceding search even while it is scanning.
fn serve(idx: &Index, limit: usize, live: bool) -> io::Result<u8> {
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::sync_channel,
    };
    let latest = Arc::new(AtomicU64::new(0));
    let serial = Arc::clone(&latest);
    let (tx, rx) = sync_channel(1);
    std::thread::spawn(move || {
        let mut input = io::stdin().lock();
        loop {
            let next = frame(&mut input);
            if matches!(next, Ok(None)) {
                break;
            }
            let failed = next.is_err();
            let id = serial.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            if tx.send((id, next)).is_err() || failed {
                break;
            }
        }
    });
    for (id, next) in rx {
        let mut out = io::stdout().lock();
        match next? {
            Some(Ok(s)) => {
                let s = if id == 1 {
                    s.strip_prefix('\u{feff}').unwrap_or(&s)
                } else {
                    &s
                };
                respond(&mut out, idx, s.trim_end_matches('\r'), limit, true, || {
                    live && latest.load(Ordering::Relaxed) != id
                })?;
            }
            Some(Err(code)) => writeln!(out, "{{\"version\":1,\"error\":\"{code}\"}}")?,
            None => break,
        }
        out.flush()?;
    }
    Ok(0)
}
fn usage() -> u8 {
    eprintln!(
        "Atlas • local file and folder names\n  atlas doctor [--json]\n  atlas search <folder> <query> [--limit 1..500] [--json]\n  atlas serve <folder> [--live] [--limit 1..500]\nUse name: or quotes for filenames, plain words for names and folders, -draft to exclude, ext:pdf,docx or type:pdf, folder:North, size:>=2mb and modified:>=2025-01-01 (UTC)."
    );
    2
}
fn run() -> io::Result<u8> {
    let mut args = std::env::args_os().skip(1);
    let Some(op) = args.next() else {
        return Ok(usage());
    };
    if op == "--version" {
        writeln!(io::stdout().lock(), "Atlas {}", atlas::version())?;
        return Ok(0);
    }
    if op == "doctor" {
        if args.next().as_deref() == Some(std::ffi::OsStr::new("--json")) {
            writeln!(
                io::stdout().lock(),
                "{{\"version\":1,\"method\":\"folder_walk\",\"content\":\"skipped\",\"reason\":\"SANDBOX_UNVERIFIED\",\"journal\":false}}"
            )?;
        } else {
            eprintln!(
                "Atlas uses a local filename walk. No journal. SANDBOX_UNVERIFIED: text, PDF and Office contents are disabled until worker isolation is verified."
            );
        }
        return Ok(4);
    }
    if op == "--help" || op == "-h" {
        usage();
        return Ok(0);
    }
    #[cfg(windows)]
    if op == "recall" {
        let Ok(path) = atlas::session::recall() else {
            return Ok(3);
        };
        writeln!(io::stdout().lock(), "{}", path.display())?;
        return Ok(0);
    }
    if op == "access" {
        return Ok(
            if args
                .next()
                .is_some_and(|p| atlas::accessible(Path::new(&p)))
            {
                0
            } else {
                3
            },
        );
    }
    if op != "search" && op != "serve" {
        return Ok(usage());
    }
    let Some(dir) = args.next() else {
        return Ok(usage());
    };
    let mut terms = Vec::new();
    let mut limit = 50;
    let mut json = false;
    #[cfg(windows)]
    let (mut remember, mut watch, mut resume) = (false, false, false);
    let mut live = false;
    let mut options = true;
    let mut bytes = 0;
    while let Some(arg) = args.next() {
        let Ok(s) = arg.into_string() else {
            return Ok(usage());
        };
        match s.as_str() {
            "--" if options => options = false,
            "--limit" if options => {
                let Some(n) = args
                    .next()
                    .and_then(|s| s.into_string().ok())
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| (1..=MAX_RESULTS).contains(n))
                else {
                    return Ok(usage());
                };
                limit = n;
            }
            #[cfg(windows)]
            "--remember" if op == "serve" && options => remember = true,
            #[cfg(windows)]
            "--resume" if op == "serve" && options => resume = true,
            #[cfg(windows)]
            "--watch" if op == "serve" && options => watch = true,
            "--live" if op == "serve" && options => live = true,
            "--json" if options => json = true,
            "--names-only" if options => {}
            s if op == "serve" || options && s.starts_with("--") => return Ok(usage()),
            _ => {
                bytes += s.len() + 1;
                if bytes <= 4 * MAX_CHARS + 1 {
                    terms.push(s);
                }
            }
        }
    }
    if bytes > 4 * MAX_CHARS + 1 {
        if json {
            writeln!(
                io::stdout().lock(),
                "{{\"version\":1,\"error\":\"QUERY_TOO_LONG\"}}"
            )?;
        } else {
            eprintln!("Atlas: QUERY_TOO_LONG");
        }
        return Ok(2);
    }
    if op == "search" && terms.is_empty() {
        return Ok(usage());
    }
    #[cfg(windows)]
    if resume && !atlas::session::recall().is_ok_and(|p| p == Path::new(&dir)) {
        return Ok(3);
    }
    #[cfg(windows)]
    if watch {
        let scope = dir.clone();
        let (ready, armed) = std::sync::mpsc::sync_channel(0);
        std::thread::spawn(move || {
            let mut watcher = atlas::Watcher::start_cli(Path::new(&scope));
            let _ = ready.send(());
            let reason = if watcher
                .as_mut()
                .is_ok_and(|w| w.wait(u32::MAX).is_ok_and(|v| v))
            {
                "changed"
            } else {
                "unavailable"
            };
            let _ = writeln!(
                io::stdout().lock(),
                "{{\"version\":1,\"watch\":\"{reason}\"}}"
            );
        });
        armed.recv().map_err(|_| io::Error::other("WATCH_START"))?;
    }
    let Ok(idx) = Index::scan(Path::new(&dir)) else {
        if json {
            writeln!(
                io::stdout().lock(),
                "{{\"version\":1,\"error\":\"FOLDER_UNAVAILABLE\"}}"
            )?;
        } else {
            eprintln!("Atlas: FOLDER_UNAVAILABLE");
        }
        return Ok(3);
    };
    #[cfg(windows)]
    if remember && atlas::session::remember(Path::new(&dir), &idx).is_err() {
        eprintln!("Atlas: STATE_UNAVAILABLE");
        return Ok(3);
    }
    if op == "serve" {
        serve(&idx, limit, live)
    } else {
        respond(
            &mut io::stdout().lock(),
            &idx,
            &terms.join(" "),
            limit,
            json,
            || false,
        )
    }
}
pub fn execute() -> ExitCode {
    ExitCode::from(run().unwrap_or(5))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srch_4_stream_resynchronizes_after_malformed_input() -> io::Result<()> {
        let mut raw = vec![b'x'; CAP + 1];
        raw.extend_from_slice(b"\n\xff\nok\r\n");
        let mut input = raw.as_slice();
        assert_eq!(frame(&mut input)?, Some(Err("QUERY_TOO_LONG")));
        assert_eq!(frame(&mut input)?, Some(Err("INVALID_UTF8")));
        assert_eq!(frame(&mut input)?, Some(Ok("ok\r".to_owned())));
        assert!(frame(&mut input)?.is_none());
        Ok(())
    }
    #[test]
    fn srch_4_json_escaping() -> io::Result<()> {
        let mut bytes = vec![];
        string(&mut bytes, "a\\b\"\t预算")?;
        assert_eq!(bytes, "\"a\\\\b\\\"\\u0009预算\"".as_bytes());
        Ok(())
    }
}
