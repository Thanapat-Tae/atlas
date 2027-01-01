//! IDX-2, IDX-7, IDX-9, IDX-10, SEC-7. A root is an explicit grant to one
//! directory identity. Proposals are never grants. Unknown physical scope fails closed.
use crate::{Index, MAX_DEPTH, MAX_ENTRIES, MAX_STORAGE, folder, session, windows};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};
pub const MAX_LOCATIONS: usize = 32;
pub const COMMON: [&str; 6] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Pictures",
    "Music",
    "Videos",
];
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Everywhere,
    Specific,
    Custom,
    Pc,
}
impl Mode {
    pub const ALL: [Self; 4] = [Self::Everywhere, Self::Specific, Self::Custom, Self::Pc];
    pub fn name(self) -> &'static str {
        match self {
            Self::Everywhere => "Everywhere",
            Self::Specific => "Specific folder",
            Self::Custom => "Custom locations",
            Self::Pc => "This PC",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub path: PathBuf,
    pub id: String,
    pub origin: String,
    pub enabled: bool,
}
impl Grant {
    pub fn drive(&self) -> bool {
        self.origin == "Drive"
    }
    pub fn custom(&self) -> bool {
        self.origin == "Folder"
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    pub mode: Mode,
    pub specific: Option<Grant>,
    pub locations: Vec<Grant>,
    pub excluded: Vec<PathBuf>,
    // Older path-only records stay unbound until explicitly confirmed.
    pub exclusion_ids: std::collections::BTreeMap<PathBuf, String>,
}
fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
pub fn under(path: &Path, root: &Path) -> bool {
    if path.starts_with(root) {
        return true;
    }
    let mut parts = path.components();
    root.components().all(|b| {
        parts.next().is_some_and(|a| {
            let (a, b) = (a.as_os_str(), b.as_os_str());
            a.eq_ignore_ascii_case(b)
                || a.to_str()
                    .zip(b.to_str())
                    .is_some_and(|(a, b)| !a.is_ascii() && a.to_lowercase() == b.to_lowercase())
        })
    })
}
pub fn same(a: &Path, b: &Path) -> bool {
    under(a, b) && under(b, a)
}
fn canonical(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute()
        || path.components().any(|c| matches!(c, Component::ParentDir))
        || !windows::locations::fixed(path)
    {
        return Err(denied());
    }
    let p = fs::canonicalize(folder(path)?)?;
    let s = p.to_str().ok_or_else(denied)?;
    let normalized = PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(s));
    if !windows::locations::fixed(&normalized)
        || normalized
            .to_str()
            .is_none_or(|v| v.contains(['\n', '\r', '\t', '"']))
    {
        return Err(denied());
    }
    Ok(normalized)
}
#[derive(Clone, Debug)]
pub struct Policy {
    cache: PathBuf,
    users: PathBuf,
    me: PathBuf,
    protected: Vec<PathBuf>,
}
impl Policy {
    pub fn new(
        cache: PathBuf,
        users: PathBuf,
        me: PathBuf,
        mut protected: Vec<PathBuf>,
    ) -> io::Result<Self> {
        if !under(&me, &users) || same(&me, &users) || !under(&cache, &me) || !users.is_absolute() {
            return Err(denied());
        }
        protected.push(me.join("AppData"));
        protected.push(cache.clone());
        Ok(Self {
            cache,
            users,
            me,
            protected,
        })
    }
    fn private(&self, p: &Path) -> bool {
        // A second Windows installation may be visible through a normal
        // folder grant too. Only the known profile tree may expose Users.
        if let Some(first) = p.components().nth(2) {
            if first.as_os_str().eq_ignore_ascii_case("Windows.old") {
                return true;
            }
            if first.as_os_str().eq_ignore_ascii_case("Users")
                && (p.components().next() != self.users.components().next()
                    || !self
                        .users
                        .components()
                        .nth(2)
                        .is_some_and(|c| c.as_os_str().eq_ignore_ascii_case("Users")))
            {
                return true;
            }
        }
        (under(p, &self.users) && !same(p, &self.users) && !under(p, &self.me))
            || self.protected.iter().any(|v| under(p, v))
            || p.components()
                .any(|c| c.as_os_str().eq_ignore_ascii_case("AtlasAlpha-v1"))
    }
    pub fn grant(&self, path: &Path, origin: &str) -> io::Result<Grant> {
        let path = canonical(path)?;
        if self.private(&path)
            || origin != "Drive"
                && (path.parent().is_none()
                    || session::overlaps(&path, &self.cache)
                    || under(&self.users, &path))
        {
            return Err(denied());
        }
        let id = windows::identity(&path)?;
        Ok(Grant {
            path,
            id,
            origin: origin.into(),
            enabled: true,
        })
    }
    pub fn catalog(
        &self,
        common: impl IntoIterator<Item = (&'static str, PathBuf)>,
        drives: impl IntoIterator<Item = PathBuf>,
    ) -> Catalog {
        let mut out = Catalog::default();
        for (label, path) in common {
            if COMMON.contains(&label)
                && let Ok(g) = self.grant(&path, label)
                && under(&g.path, &self.me)
                && !out
                    .common
                    .iter()
                    .any(|v| v.id == g.id || same(&v.path, &g.path))
            {
                out.common.push(g);
            }
        }
        for path in drives {
            if let Ok(mut drive) = self.grant(&path, "Drive") {
                drive.enabled = false;
                out.drives.push(drive);
            }
        }
        out
    }
    pub fn discover(cache: &Path) -> io::Result<(Self, Catalog)> {
        use windows::locations::{drives, known};
        let get = |name| canonical(&known(name).ok_or_else(denied)?);
        let policy = Self::new(
            canonical(cache)?,
            get("UserProfiles")?,
            get("Profile")?,
            vec![get("Windows")?, get("ProgramData")?, get("LocalAppData")?],
        )?;
        let common = COMMON.into_iter().filter_map(|n| known(n).map(|p| (n, p)));
        let catalog = policy.catalog(common, drives());
        Ok((policy, catalog))
    }
}
#[derive(Clone, Default, Debug)]
pub struct Catalog {
    pub common: Vec<Grant>,
    pub drives: Vec<Grant>,
}
impl Profile {
    pub fn add(&mut self, g: Grant) -> io::Result<()> {
        if let Some(old) = self
            .locations
            .iter_mut()
            .find(|v| same(&v.path, &g.path) || v.id == g.id)
        {
            if old.id != g.id || old.drive() != g.drive() {
                return Err(denied());
            }
            old.enabled = g.enabled;
            return Ok(());
        }
        if self.locations.len() >= MAX_LOCATIONS {
            return Err(denied());
        }
        self.locations.push(g);
        Ok(())
    }
    pub fn exclude(&mut self, p: &Path) -> io::Result<()> {
        let p = canonical(p)?;
        let id = windows::identity(&p)?;
        self.exclude_grant(p, id)
    }
    pub fn exclude_grant(&mut self, p: PathBuf, id: String) -> io::Result<()> {
        if self.excluded.len() >= MAX_LOCATIONS {
            return Err(denied());
        }
        if !self.excluded.iter().any(|v| same(&p, v)) {
            self.exclusion_ids.insert(p.clone(), id);
            self.excluded.push(p)
        }
        Ok(())
    }
    pub fn selected(&self) -> impl Iterator<Item = &Grant> {
        self.specific
            .iter()
            .filter(|_| self.mode == Mode::Specific)
            .chain(self.locations.iter().filter(|g| {
                g.enabled
                    && match self.mode {
                        Mode::Everywhere => !g.drive(),
                        Mode::Custom => g.custom(),
                        Mode::Pc => g.drive(),
                        Mode::Specific => false,
                    }
            }))
    }
}
impl Policy {
    pub fn plan(&self, saved: &Profile, catalog: &Catalog) -> Plan {
        let mut denied_paths = saved.excluded.clone();
        // Disabling a child also closes it beneath an enabled ancestor. Explicit
        // Specific folder grants are still subject to the global exclusion list.
        if saved.mode != Mode::Specific {
            denied_paths.extend(
                saved
                    .locations
                    .iter()
                    .filter(|g| !g.enabled && !g.drive())
                    .map(|g| g.path.clone()),
            );
        }
        let mut plan = Plan {
            roots: Vec::new(),
            blocked: Vec::new(),
            excluded: denied_paths,
            bindings: Vec::new(),
            policy: self.clone(),
        };
        // Both the original path and the current directory identity deny
        // access. Never promote a replacement at the old path into the rule.
        let mut uncertain = false;
        // A disabled child of a selected ancestor also needs an identity
        // binding. Renaming it must not silently reopen the former grant.
        let disabled = saved.locations.iter().filter(|g| {
            !g.enabled
                && !g.drive()
                && saved.mode != Mode::Specific
                && saved.selected().any(|a| under(&g.path, &a.path))
                && !saved.excluded.iter().any(|p| same(p, &g.path))
        });
        let rules = saved
            .excluded
            .iter()
            .map(|p| (p, saved.exclusion_ids.get(p)))
            .chain(disabled.map(|g| (&g.path, Some(&g.id))));
        for (p, identity) in rules {
            let binding = identity.and_then(|id| {
                let here = || {
                    canonical(p).ok().filter(|v| {
                        same(v, p) && windows::identity(v).is_ok_and(|current| &current == id)
                    })
                };
                let current = here().or_else(|| {
                    let moved = windows::locations::by_id(p, id).ok()?;
                    if !saved.selected().any(|g| under(&moved, &g.path)) || self.private(&moved) {
                        return None;
                    }
                    let verified = canonical(&moved).ok()?;
                    (same(&verified, &moved)
                        && windows::identity(&verified).ok().as_ref() == Some(id))
                    .then_some(verified)
                })?;
                Some((current, id.clone()))
            });
            if let Some((current, id)) = binding {
                if !same(&current, p) {
                    plan.excluded.push(current.clone());
                }
                plan.bindings.push((current, id));
            } else {
                plan.blocked
                    .push((p.clone(), "Unverified exclusion. Reconfirm in Locations."));
                uncertain = true;
            }
        }
        let mut active: Vec<_> = saved.selected().collect();
        active.sort_by_key(|g| g.path.components().count());
        for g in active {
            if uncertain {
                plan.blocked
                    .push((g.path.clone(), "Paused until exclusions are verified"));
                continue;
            }
            let verified = if g.drive() {
                catalog
                    .drives
                    .iter()
                    .any(|v| v.id == g.id && same(&v.path, &g.path))
            } else if g.custom() {
                true
            } else {
                catalog
                    .common
                    .iter()
                    .any(|v| v.origin == g.origin && v.id == g.id && same(&v.path, &g.path))
            };
            if !verified
                || !self
                    .grant(&g.path, &g.origin)
                    .is_ok_and(|v| v.id == g.id && same(&v.path, &g.path))
            {
                plan.excluded.push(g.path.clone());
                plan.blocked
                    .push((g.path.clone(), "Unavailable or replaced"));
                continue;
            }
            if plan.excluded.iter().any(|p| under(&g.path, p)) {
                plan.blocked.push((g.path.clone(), "Excluded"));
                continue;
            }
            if !plan
                .roots
                .iter()
                .any(|r| under(&g.path, &r.path) || r.id == g.id)
            {
                plan.roots.push(g.clone())
            }
        }
        plan
    }
}
#[derive(Clone, Debug)]
pub struct Plan {
    pub roots: Vec<Grant>,
    pub blocked: Vec<(PathBuf, &'static str)>,
    excluded: Vec<PathBuf>,
    bindings: Vec<(PathBuf, String)>,
    policy: Policy,
}
impl Plan {
    pub fn same_coverage(&self, other: &Self) -> bool {
        self.roots == other.roots
            && self.blocked == other.blocked
            && self.excluded == other.excluded
            && self.bindings == other.bindings
    }
    pub fn verified_exclusions(&self) -> bool {
        self.bindings.iter().all(|(path, id)| {
            folder(path).is_ok() && windows::identity(path).is_ok_and(|current| &current == id)
        })
    }
    // In a normal folder with no policy boundaries below it, permission
    // checks for siblings have a common prefix. Never cache this decision
    // across loads. Drive grants retain all per-component volume checks.
    pub(crate) fn plain_children(&self, root: &Grant, parent: &Path) -> bool {
        !root.drive()
            && parent.parent().is_some()
            && self.allows(root, parent)
            && !same(parent, &self.policy.users)
            && !self
                .excluded
                .iter()
                .chain(&self.policy.protected)
                .any(|p| under(p, parent))
    }
    pub(crate) fn allows(&self, root: &Grant, p: &Path) -> bool {
        if !under(p, &root.path) || self.excluded.iter().any(|x| under(p, x)) {
            return false;
        }
        if self.policy.private(p) {
            return false;
        }
        if !root.drive() {
            return true;
        }
        // A drive-root name can identify a system tree even on a secondary disk.
        // A project subfolder with the same name cannot. Known protected paths
        // and profile boundaries were checked above, regardless of depth.
        const VOLUME_ONLY: [&str; 14] = [
            "Windows",
            "ProgramData",
            "Program Files",
            "Program Files (x86)",
            "Recovery",
            "Config.Msi",
            "Boot",
            "PerfLogs",
            "AppData",
            "Cache",
            "Caches",
            "pagefile.sys",
            "hiberfil.sys",
            "swapfile.sys",
        ];
        const RESERVED: [&str; 5] = [
            "$Recycle.Bin",
            "System Volume Information",
            "$WinREAgent",
            "Windows.old",
            "$Extend",
        ];
        if p.components()
            .skip(root.path.components().count())
            .enumerate()
            .any(|(depth, c)| {
                let matches = |n: &&str| c.as_os_str().eq_ignore_ascii_case(n);
                (depth == 0 && VOLUME_ONLY.iter().any(matches)) || RESERVED.iter().any(matches)
            })
        {
            return false;
        }
        // Other volumes can carry a previous Windows installation.
        if under(p, &root.path.join("Users"))
            && !under(p, &self.policy.me)
            && !same(p, &self.policy.users)
        {
            return false;
        }
        true
    }
    pub fn scan(
        &self,
        n: usize,
        limit: usize,
        keep: impl FnMut(usize) -> bool,
    ) -> io::Result<Index> {
        let count = self.roots.len().max(1);
        let share = |total: usize| total / count + usize::from(n < total % count);
        self.scan_budget(n, share(MAX_ENTRIES.min(limit)), share(MAX_STORAGE), keep)
    }
    pub fn scan_budget(
        &self,
        n: usize,
        limit: usize,
        bytes: usize,
        keep: impl FnMut(usize) -> bool,
    ) -> io::Result<Index> {
        let g = self.roots.get(n).ok_or_else(denied)?;
        if !self.valid(n) {
            return Err(denied());
        }
        // Use the same sibling policy proof as the hint reader. Only the
        // lexical decision is shared, never access, identity or metadata.
        let mut parent = PathBuf::new();
        let mut plain = false;
        let idx = Index::walk_filtered(
            &g.path,
            limit.min(MAX_ENTRIES),
            bytes.min(MAX_STORAGE),
            MAX_DEPTH,
            keep,
            |p| {
                let Some(dir) = p.parent() else { return false };
                if parent.as_os_str() != dir.as_os_str() {
                    plain = self.plain_children(g, dir);
                    parent = dir.to_owned();
                }
                if plain {
                    p.file_name()
                        .is_some_and(|v| !v.eq_ignore_ascii_case("AtlasAlpha-v1"))
                } else {
                    self.allows(g, p)
                }
            },
        )?;
        if idx.identity != g.id || !self.valid(n) {
            return Err(denied());
        }
        Ok(idx)
    }
    pub fn valid(&self, n: usize) -> bool {
        self.roots.get(n).is_some_and(|g| {
            self.verified_exclusions()
                && windows::locations::fixed(&g.path)
                && folder(&g.path).is_ok()
                && windows::identity(&g.path).is_ok_and(|id| g.id == id)
        })
    }
    pub fn contains(&self, n: usize, idx: &Index, path: &Path) -> bool {
        self.roots
            .get(n)
            .is_some_and(|root| root.id == idx.identity && self.allows(root, path))
            && self.valid(n)
            && idx.has_path(path)
            && crate::accessible(path)
    }
}

// Only retain a cursor for each sorted snapshot. Globally merge before the
// response budget. Check permissions per path, including separate hard links.
pub fn search<'a>(
    indexes: &[&'a Index],
    q: &crate::Query,
    limit: usize,
    cancelled: impl Fn() -> bool,
) -> Option<crate::Results<'a>> {
    cursor::limited(indexes, q, limit, cancelled)
}
#[path = "cursor.rs"]
mod cursor;
pub use cursor::{BATCH, Cursor};

#[cfg(test)]
mod privacy {
    use super::*;

    #[test]
    fn sec_7_other_windows_profiles_are_private_even_for_specific_folders() -> io::Result<()> {
        let policy = Policy::new(
            r"C:\Users\Tester\AppData\Local\AtlasAlpha-v1".into(),
            r"C:\Users".into(),
            r"C:\Users\Tester".into(),
            vec![],
        )?;
        assert!(!policy.private(Path::new(r"C:\Users\Tester\Downloads")));
        assert!(policy.private(Path::new(r"C:\Users\SomeoneElse\Pictures")));
        assert!(policy.private(Path::new(r"D:\USERS\SomeoneElse\Documents")));
        assert!(policy.private(Path::new(r"D:\Windows.old\Users\Tester\Documents")));
        assert!(!policy.private(Path::new(r"D:\Projects\Users\Documentation")));
        Ok(())
    }
}

#[path = "incremental.rs"]
mod incremental;
