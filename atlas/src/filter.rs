//! Chosen-folder SRCH-3 predicates. Dates compare UTC calendar days.
use super::*;
enum Compare {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
}
impl Compare {
    fn parse(s: &str) -> (Self, &str) {
        for (op, c) in [
            (">=", Self::Ge),
            ("<=", Self::Le),
            (">", Self::Gt),
            ("<", Self::Lt),
            ("=", Self::Eq),
        ] {
            if let Some(value) = s.strip_prefix(op) {
                return (c, value);
            }
        }
        (Self::Eq, s)
    }
    fn matches(&self, x: i128, y: i128) -> bool {
        match self {
            Self::Lt => x < y,
            Self::Le => x <= y,
            Self::Eq => x == y,
            Self::Ge => x >= y,
            Self::Gt => x > y,
        }
    }
}
fn size(s: &str) -> Option<i128> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, suffix) = s.split_at(end);
    let factor = match suffix {
        "" | "b" => 1,
        "kb" => 1000,
        "mb" => 1_000_000,
        "gb" => 1_000_000_000,
        "kib" => 1024,
        "mib" => 1 << 20,
        "gib" => 1 << 30,
        _ => return None,
    };
    num.parse::<u64>().ok()?.checked_mul(factor).map(i128::from)
}
fn day(s: &str) -> Option<i128> {
    if s.len() != 10 || !s.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return None;
    }
    let mut fields = s.split('-');
    let (a, b, c) = (fields.next()?, fields.next()?, fields.next()?);
    if (a.len(), b.len(), c.len()) != (4, 2, 2) || fields.next().is_some() {
        return None;
    }
    let y = a.parse::<i128>().ok()?;
    let m = b.parse::<usize>().ok()?;
    let d = c.parse::<i128>().ok()?;
    if y < 1601 || m == 0 || d == 0 {
        return None;
    }
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let months = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if d > *months.get(m - 1)? {
        return None;
    }
    let year = y - 1;
    Some(
        365 * year + year / 4 - year / 100
            + year / 400
            + months.get(..m - 1)?.iter().sum::<i128>()
            + d
            - 719163,
    )
}
enum Rule {
    Folder(String),
    Size(Compare, i128),
    Date(Compare, i128),
}
pub(super) struct Filter {
    negative: bool,
    rule: Rule,
}
impl Filter {
    pub(super) fn parse(s: &str, negative: bool) -> Result<Option<Self>, Error> {
        let rule = if let Some(value) = s.strip_prefix("folder:") {
            if value.is_empty() {
                return Err(Error::Metadata);
            }
            Rule::Folder(value.replace('/', r"\"))
        } else if let Some(v) = s.strip_prefix("size:") {
            let (op, s) = Compare::parse(v);
            Rule::Size(op, size(s).ok_or(Error::Metadata)?)
        } else if let Some(v) = s.strip_prefix("modified:") {
            let (op, s) = Compare::parse(v);
            Rule::Date(op, day(s).ok_or(Error::Metadata)?)
        } else {
            return Ok(None);
        };
        Ok(Some(Self { negative, rule }))
    }
    pub(super) fn matches(
        &self,
        path: &Path,
        root: &Path,
        meta: &mut Option<fs::Metadata>,
    ) -> Option<bool> {
        let result = match &self.rule {
            Rule::Folder(fragment) => fold(
                path.parent()?
                    .strip_prefix(root.parent().unwrap_or(root))
                    .ok()?
                    .to_str()?,
            )
            .contains(fragment),
            rule => {
                if meta.is_none() {
                    *meta = path.symlink_metadata().ok();
                }
                let data = meta.as_ref().filter(|m| m.is_file() && !skip(m))?;
                match rule {
                    Rule::Size(op, n) => op.matches(data.len().into(), *n),
                    Rule::Date(op, n) => {
                        let stamp = data.modified().ok()?;
                        let seconds = stamp
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| i128::from(d.as_secs()))
                            .unwrap_or_else(|e| {
                                -i128::from(e.duration().as_secs())
                                    - i128::from(e.duration().subsec_nanos() != 0)
                            });
                        op.matches(seconds.div_euclid(86400), *n)
                    }
                    _ => return None,
                }
            }
        };
        Some(result != self.negative)
    }
}
#[test]
fn srch_3_utc_and_malformed() {
    assert_eq!(day("1970-01-01"), Some(0));
    assert_eq!(day("1969-12-31"), Some(-1));
    assert_eq!(day("2024-02-29"), Some(19782));
    assert_eq!(day("2100-02-29"), None);
    let mut seed = 42u32;
    for _ in 0..5000 {
        let mut s = String::new();
        for _ in 0..24 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            if let Some(c) = "1a-:<>泰文中\" 0".chars().nth((seed % 13) as usize) {
                s.push(c);
            }
        }
        for field in ["folder:", "type:", "modified:", "size:"] {
            let _ = Query::parse(&format!("{field}{s}"));
        }
    }
}
