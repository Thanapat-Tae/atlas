#[cfg(test)]
#[path = "reliability.rs"]
mod reliability;
#[cfg(test)]
#[path = "typing.rs"]
mod typing;
use super::*;
use atlas::locations::{Catalog, Grant, Mode, Plan, Policy, Profile, same, under};
use std::{collections::VecDeque, io, path::Path};

#[derive(Clone, Default)]
pub struct Overview {
    pub profile: Profile,
    pub catalog: Catalog,
    pub saved: bool,
    // Only the worker can establish freshness. Session grants must never be
    // the starting point for a persistent edit.
    pub fresh: bool,
    pub session: Vec<Grant>,
    // Immutable first-keystroke authority, never copied to saved grants.
    pub(crate) temporary: Vec<Grant>,
    pub recovery: bool,
    pub coverage: Vec<(PathBuf, String)>,
    pub scanning: bool,
    pub error: String,
}
impl Overview {
    pub fn root(&self) -> PathBuf {
        self.session
            .first()
            .or_else(|| self.profile.selected().next())
            .map(|g| g.path.clone())
            .unwrap_or_default()
    }
    pub fn count(&self) -> usize {
        self.session.len() + self.profile.selected().count()
    }
}
pub enum Edit {
    Common(Vec<Grant>),
    Mode(Mode),
    Add(PathBuf),
    Include(Grant),
    Toggle(Grant),
    Remove(Grant),
    Exclude(PathBuf),
    Restore(PathBuf),
    ConfirmExclusion(PathBuf),
    #[cfg(test)]
    TestRoots(Vec<PathBuf>),
}
fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
impl Overview {
    fn change(&self, policy: &Policy, edit: Edit) -> io::Result<Profile> {
        let mut p = self.profile.clone();
        match edit {
            Edit::Mode(m) => p.mode = m,
            Edit::Common(roots) => {
                if roots.is_empty() || roots != self.catalog.common {
                    return Err(denied());
                }
                for v in roots {
                    if p.excluded.iter().any(|path| under(&v.path, path)) {
                        continue;
                    }
                    p.add(v)?
                }
                p.mode = Mode::Everywhere;
            }
            Edit::Add(path) => {
                let g = policy.grant(&path, "Folder")?;
                p.add(g)?;
                p.mode = Mode::Everywhere;
            }
            Edit::Include(mut g) => {
                if g.drive() {
                    if !self.catalog.drives.contains(&g) {
                        return Err(denied());
                    }
                    p.mode = Mode::Pc;
                } else {
                    if !self.catalog.common.contains(&g) {
                        return Err(denied());
                    }
                    p.mode = Mode::Everywhere;
                }
                g.enabled = true;
                p.add(g)?;
            }
            Edit::Toggle(g) => {
                let found = p
                    .locations
                    .iter_mut()
                    .find(|v| **v == g)
                    .ok_or_else(denied)?;
                found.enabled = !found.enabled;
                if !found.enabled && p.specific.as_ref().is_some_and(|s| under(&s.path, &g.path)) {
                    p.specific = None
                }
            }
            Edit::Remove(g) => {
                let n = p
                    .locations
                    .iter()
                    .position(|v| *v == g)
                    .ok_or_else(denied)?;
                p.locations.remove(n);
                if p.specific.as_ref().is_some_and(|s| under(&s.path, &g.path)) {
                    p.specific = None
                }
                // Removing a child must not silently re-enable it via an ancestor.
                if !g.drive()
                    && p.locations.iter().any(|v| under(&g.path, &v.path))
                    && !p.excluded.iter().any(|v| same(v, &g.path))
                {
                    p.exclude_grant(g.path, g.id)?;
                }
            }
            Edit::Exclude(path) => {
                let g = policy.grant(&path, "Folder")?;
                p.exclude_grant(g.path, g.id)?;
            }
            Edit::ConfirmExclusion(path) => {
                if !p.excluded.contains(&path) || p.exclusion_ids.contains_key(&path) {
                    return Err(denied());
                }
                let g = policy.grant(&path, "Folder")?;
                if !same(&g.path, &path) {
                    return Err(denied());
                }
                p.exclusion_ids.insert(path, g.id);
            }
            Edit::Restore(path) => {
                let n = p
                    .excluded
                    .iter()
                    .position(|v| *v == path)
                    .ok_or_else(denied)?;
                p.excluded.remove(n);
                p.exclusion_ids.remove(&path);
            }
            #[cfg(test)]
            Edit::TestRoots(dirs) => {
                for d in dirs {
                    p.add(policy.grant(&d, "Folder")?)?
                }
                p.mode = Mode::Everywhere;
            }
        }
        Ok(p)
    }
}
struct Done {
    stop: Arc<AtomicBool>,
    index: usize,
    result: io::Result<Index>,
}
struct Slot {
    snapshot: Option<Index>,
    watcher: Option<Watcher>,
    status: String,
    earliest: Instant,
    batch: Vec<atlas::Change>,
    flush: Option<Instant>,
    write_after: Instant,
    reserved: (usize, usize),
    expanded: bool,
    restored: bool,
    due: Option<Instant>,
    catchup: Option<Instant>,
    retry: Option<Instant>,
    active: bool,
    missed: bool,
    slicing: bool,
    quantum: usize,
    slow: u8,
    last_repair: Option<Instant>,
}

const SLICE: usize = 256;
const COALESCE: Duration = Duration::from_millis(100);
const GAP: Duration = Duration::from_secs(20);
impl Slot {
    // A reservation belongs to one outstanding scan. Every terminal path
    // charges only the surviving snapshot, including cancellation and loss.
    fn account(&mut self) {
        self.reserved = self
            .snapshot
            .as_ref()
            .map_or((0, 0), |idx| (idx.count(), idx.storage_bytes()));
    }
    fn finish(&mut self) {
        self.active = false;
        self.account();
    }
    fn defer(&mut self, now: Instant) {
        self.finish();
        self.flush = None;
        self.restored = self.snapshot.is_some();
        self.status = "Updates interrupted · Checking changes".into();
        let deadline = *self.catchup.get_or_insert(now + GAP);
        self.retry = Some((now + Duration::from_secs(1)).min(deadline));
        // Redeliver through live validation once the new read is armed,
        // even if a replacement happened entirely within the gap.
        self.due = Some(now);
    }
    fn observe(&mut self, events: io::Result<Vec<atlas::Change>>, now: Instant) {
        use atlas::ChangeKind::{Modify, Remove};
        if matches!(&events,Ok(v) if v.is_empty()) {
            return;
        }
        let mut used = self
            .batch
            .iter()
            .map(|e| e.path.as_os_str().len())
            .sum::<usize>();
        let fits = events.is_ok_and(|events| {
            if events.len() > 1024 {
                return false;
            }
            for event in events {
                // Fold a write into an earlier create or write for this exact
                // spelling. Never cross a removal or collapse rename halves.
                if event.kind == Modify
                    && self
                        .batch
                        .iter()
                        .rev()
                        .find(|old| old.path.as_os_str() == event.path.as_os_str())
                        .is_some_and(|old| old.kind != Remove)
                {
                    continue;
                }
                used += event.path.as_os_str().len();
                if self.batch.len() >= 1024 || used > 1024 * 1024 {
                    return false;
                }
                self.batch.push(event);
            }
            true
        });
        if !fits {
            self.batch.clear();
            self.watcher = None;
            self.status = "Live updates interrupted · Rechecking".into();
            self.missed = true;
        }
        if let Some(deadline) = self.catchup {
            self.retry = Some((now + Duration::from_secs(1)).min(deadline));
        }
        self.due.get_or_insert((now + COALESCE).max(self.earliest));
    }
}
struct Set {
    last_poll: Instant,
    wall: std::time::SystemTime,
    validate_at: Instant,
    plan: Arc<Plan>,
    stop: Arc<AtomicBool>,
    slots: Vec<Slot>,
    todo: VecDeque<usize>,
    hints: Option<session::Hints>,
    waiting: usize,
    browse: Option<Browse>,
    request: Option<(u64, usize)>,
    cancel: Option<Arc<AtomicBool>>,
}
impl Drop for Set {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}
impl Set {
    fn new(plan: Plan) -> Self {
        let slots = plan
            .roots
            .iter()
            .map(|_| Slot {
                snapshot: None,
                watcher: None,
                status: "Waiting".into(),
                earliest: Instant::now(),
                batch: Vec::new(),
                flush: None,
                write_after: Instant::now(),
                reserved: (0, 0),
                expanded: false,
                restored: false,
                due: None,
                catchup: None,
                retry: None,
                active: false,
                missed: false,
                slicing: false,
                quantum: SLICE,
                slow: 0,
                last_repair: None,
            })
            .collect();
        Self {
            plan: Arc::new(plan),
            last_poll: Instant::now(),
            wall: std::time::SystemTime::now(),
            validate_at: Instant::now(),
            stop: Arc::new(AtomicBool::new(false)),
            slots,
            todo: VecDeque::new(),
            hints: None,
            waiting: 0,
            browse: None,
            request: None,
            cancel: None,
        }
    }
    // Reservations replace the cost of the same slot. Allocate a fair
    // first pass to outstanding work; then lend unused capacity to capped
    // roots once. Published snapshots never exceed either global ceiling.
    fn budget(&self, n: usize, limit: usize) -> (usize, usize) {
        let mut free = (limit.min(atlas::MAX_ENTRIES), atlas::MAX_STORAGE);
        for (i, s) in self.slots.iter().enumerate() {
            if i != n {
                free.0 = free.0.saturating_sub(s.reserved.0);
                free.1 = free.1.saturating_sub(s.reserved.1);
            }
        }
        free
    }
    fn allocation(&self, n: usize, limit: usize) -> (usize, usize) {
        let available = self.budget(n, limit);
        let peers = 1 + self
            .todo
            .iter()
            .filter(|&&i| self.slots[i].snapshot.is_none())
            .count();
        let own = self.slots[n].reserved;
        // While refreshing one root, leave headroom for already indexed
        // peers. The final expansion pass may borrow unused shares.
        let peers = if self.slots[n].expanded {
            peers
        } else {
            peers
                + self
                    .slots
                    .iter()
                    .enumerate()
                    .filter(|(i, s)| *i != n && s.snapshot.is_some() && !s.active)
                    .count()
        };
        let share = |free: usize, held: usize| held + free.saturating_sub(held).div_ceil(peers);
        (share(available.0, own.0), share(available.1, own.1))
    }
    fn expand(&mut self, limit: usize) {
        let free = self.budget(usize::MAX, limit);
        if free.0 == 0 || free.1 < 64 {
            return;
        }
        let mut ids = Vec::new();
        for (i, s) in self.slots.iter_mut().enumerate() {
            if !s.expanded && s.snapshot.as_ref().is_some_and(|idx| idx.capped) {
                s.expanded = true;
                ids.push(i);
            }
        }
        self.queue(ids);
    }
    fn warm(&mut self, hints: session::Hints, limit: usize) {
        for n in 0..self.slots.len() {
            let (max, bytes) = self.budget(n, limit);
            if let Ok(idx) = hints.load(&self.plan, n, max, bytes) {
                self.slots[n].reserved = (idx.count(), idx.storage_bytes());
                self.slots[n].snapshot = Some(idx);
                self.slots[n].restored = true;
            }
        }
        self.hints = Some(hints);
    }
    fn busy(&self) -> bool {
        !self.todo.is_empty() || self.waiting > 0
    }
    fn queue(&mut self, ids: impl IntoIterator<Item = usize>) {
        for i in ids {
            if let Some(s) = self.slots.get_mut(i) {
                if s.active || self.todo.contains(&i) {
                    continue;
                }
                s.slicing = false;
                s.retry = None;
                s.missed = false;
                s.quantum = SLICE;
                s.slow = 0;
                s.status = if s.snapshot.is_some() {
                    "Checking saved results"
                } else {
                    "Indexing"
                }
                .into();
                s.due = None;
                s.catchup = None;
                s.batch.clear();
                s.flush = None;
                self.todo.push_back(i);
            }
        }
    }
    fn invalidate(&mut self) -> bool {
        let mut changed = false;
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.snapshot.is_some() && !self.plan.valid(i) {
                s.status = "Unavailable or replaced".into();
                if !s.active {
                    s.reserved = (0, 0);
                }
                s.snapshot = None;
                s.watcher = None;
                changed = true;
            }
        }
        changed
    }
    // An old spelling can still open on a case-insensitive filesystem
    // after a case-only rename. Check the final spelling for warm rows.
    fn current_name(hit: &Hit) -> bool {
        std::fs::canonicalize(&hit.path).is_ok_and(|p| {
            p.to_str()
                .is_some_and(|s| Path::new(s.strip_prefix(r"\\?\").unwrap_or(s)) == hit.path)
        })
    }
    fn authorize(&self, hit: &Hit) -> bool {
        self.slots.iter().enumerate().any(|(i, s)| {
            s.snapshot
                .as_ref()
                .is_some_and(|idx| self.plan.contains(i, idx, &hit.path))
                && (!(s.restored || s.slicing || s.active) || Self::current_name(hit))
        }) && verified(hit)
    }
    fn checking(&self) -> bool {
        self.busy() || self.slots.iter().any(|s| s.catchup.is_some() || s.slicing)
    }
    fn summarize(&self, info: &mut Overview) {
        info.scanning = self.checking();
        info.coverage = self
            .slots
            .iter()
            .zip(&self.plan.roots)
            .map(|(s, g)| (g.path.clone(), s.status.clone()))
            .chain(
                self.plan
                    .blocked
                    .iter()
                    .map(|(p, s)| (p.clone(), s.to_string())),
            )
            .collect();
    }
    fn page(&mut self, q: &str, stop: impl Fn() -> bool + Sync) -> Option<Page> {
        let offset = self.request.take().map(|(_, n)| n);
        let indexes: Vec<_> = self
            .slots
            .iter()
            .filter_map(|s| s.snapshot.as_ref())
            .collect();
        let complete = indexes.len();
        let total = self.slots.len() + self.plan.blocked.len();
        let mut page = if complete == 0 {
            if self.checking() {
                return None;
            }
            notice("Folder unavailable or excluded. Open Locations to review access.")
        } else {
            if let Some(offset) = offset
                && let Some(browse) = self.browse.as_mut()
                && let Some(page) = browse.fetch(&indexes, offset, &stop)
            {
                page
            } else {
                if stop() {
                    return None;
                }
                describe(&mut self.browse, &indexes, q, &stop)
                    .or_else(|| (!stop()).then(|| notice("Results changed. Rescan to refresh.")))?
            }
        };
        if self
            .slots
            .iter()
            .any(|s| s.restored || s.active || s.slicing)
        {
            // A renamed neighbour must not erase an independently verified
            // selection. Do not page across a stale rank boundary.
            let count = page.hits.len();
            page.hits.retain(|hit| self.authorize(hit));
            if count != page.hits.len() {
                self.browse = None;
                page.batch = None;
                page.status = "Partial · Checking changed names".into();
                if page.hits.is_empty() {
                    page.message = "Names changed. Checking live locations.".into();
                }
            }
        }
        if self.checking() || complete != total {
            page.status = page
                .status
                .replacen(" matches", " shown", 1)
                .replacen(" match", " shown", 1);
            page.status.push_str(&format!(
                "   ·   Partial · {complete}/{total} ready · {}",
                if self.checking() {
                    "Indexing"
                } else {
                    "Unavailable or excluded"
                }
            ));
        }
        Some(page)
    }
    fn poll(&mut self, now: Instant) -> Vec<usize> {
        let mut dirty = Vec::new();
        for (i, s) in self.slots.iter_mut().enumerate() {
            // Keep reads armed while another root (or this root) enumerates.
            // A bounded number of completions keeps hot handles fair.
            if s.catchup.is_some() && s.watcher.is_none() && self.plan.valid(i) {
                s.watcher = Watcher::start(&self.plan.roots[i].path).ok();
            }
            for _ in 0..8 {
                let Some(w) = &mut s.watcher else { break };
                let changes = self.plan.changes(i, w, 0);
                if matches!(&changes,Ok(v) if v.is_empty()) {
                    break;
                }
                s.observe(changes, now);
            }
            if s.active || self.todo.contains(&i) {
                continue;
            }
            if s.retry.is_some_and(|v| v <= now) || s.due.is_some_and(|t| t <= now) {
                dirty.push(i)
            }
        }
        dirty
    }
    fn apply_slice(
        &mut self,
        n: usize,
        limit: usize,
        now: Instant,
        keep: impl FnMut() -> bool,
        elapsed: impl FnOnce() -> Duration,
    ) -> io::Result<bool> {
        let (max, bytes) = self.budget(n, limit);
        let slot = &mut self.slots[n];
        slot.due = None;
        if slot.retry.is_some_and(|v| v <= now) || (slot.missed && slot.catchup.is_none()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if slot.batch.is_empty() {
            return Ok(slot.catchup.is_some());
        }
        let idx = slot.snapshot.as_mut().ok_or_else(denied)?;
        let count = slot.batch.len().min(slot.quantum);
        // Plan::update is transactional. Retire precisely the committed prefix,
        // retaining the current batch and newer events when the budget expires.
        let changed = match self
            .plan
            .update(n, idx, &slot.batch[..count], max, bytes, keep)
        {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                slot.quantum = count.div_ceil(2);
                slot.due = Some(now);
                slot.slicing = true;
                if count == 1 {
                    slot.slow += 1;
                    if slot.slow >= 3 {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                }
                return Err(e);
            }
            result => result?,
        };
        slot.slow = 0;
        slot.batch.drain(..count);
        slot.slicing = !slot.batch.is_empty();
        if slot.slicing {
            // A full prefix committed. Tiny retries still pay the fixed cost
            // of checking scope and publishing a page. Regain throughput even
            // if new arrivals never let the queue empty. Leave headroom for
            // jitter and probe more gently near the deadline.
            let spent = elapsed();
            let step = if spent <= COALESCE * 2 / 5 {
                count
            } else if spent <= COALESCE * 3 / 5 {
                count.div_ceil(2)
            } else {
                count.div_ceil(8)
            };
            slot.quantum = (count + step).min(SLICE);
            slot.due = Some(now)
        } else {
            slot.quantum = SLICE;
        }
        if changed {
            slot.reserved = (idx.count(), idx.storage_bytes());
            slot.status = idx.coverage_status(false);
            slot.flush = Some((now + Duration::from_secs(3)).max(slot.write_after));
        }
        if !slot.slicing && slot.catchup.is_none() {
            slot.restored = false;
        }
        Ok(changed)
    }
    fn check_elapsed(&mut self, now: Instant, wall: std::time::SystemTime) -> bool {
        // Windows clocks may disagree across sleep. Treat clock reversal,
        // suspension or an unexplained gap as lost notification coverage.
        let gap = now.saturating_duration_since(self.last_poll) > GAP
            || !matches!(wall.duration_since(self.wall),Ok(dt) if dt<=GAP);
        self.last_poll = now;
        self.wall = wall;
        gap
    }
    fn flush_one(&mut self, now: Instant) {
        let Some(h) = &self.hints else { return };
        for (i, s) in self.slots.iter_mut().enumerate() {
            if s.flush.is_some_and(|d| d <= now)
                && s.due.is_none()
                && !s.active
                && s.catchup.is_none()
            {
                s.flush = None;
                s.write_after = now + MINUTE;
                if let Some(idx) = &s.snapshot
                    && h.store(&self.plan, i, idx).is_err()
                {
                    s.status.push_str(" · Cache not saved");
                }
                return;
            }
        }
    }
}

// Two scans across the entire desktop, including any cancelled job still
// unwinding. Each owns its budget share and can complete independently.
struct Runner<'a> {
    core: &'a Core,
    cache: Option<PathBuf>,
    records: Option<session::Records>,
    policy: Option<Policy>,
    info: Overview,
    set: Option<Set>,
    limit: bool,
    paused: bool,
    dirty: bool,
    last: u64,
    scans: usize,
    next: Instant,
    running: usize,
    tx: SyncSender<Done>,
    rx: Receiver<Done>,
}
#[cfg(test)]
#[path = "refusal.rs"]
mod refusal;
impl Core {
    pub(super) fn run(self, commands: Receiver<Option<Action>>) {
        let cache = session::desktop_dir().ok();
        let (tx, rx) = mpsc::sync_channel(2);
        let mut runner = Runner {
            core: &self,
            cache,
            records: None,
            policy: None,
            info: Overview::default(),
            set: None,
            limit: false,
            paused: false,
            dirty: false,
            last: 0,
            scans: 0,
            next: Instant::now() + MINUTE,
            running: 0,
            tx,
            rx,
        };
        runner.restore();
        loop {
            let delay = if runner.running > 0
                || runner
                    .set
                    .as_ref()
                    .is_some_and(|s| s.slots.iter().any(|v| v.slicing))
            {
                Duration::from_millis(8)
            } else if runner.set.is_some() {
                Duration::from_millis(150)
            } else {
                MINUTE
            };
            match commands.recv_timeout(delay) {
                Err(RecvTimeoutError::Disconnected) => {
                    // Drop the set to cancel walks and close outstanding native
                    // requests. A late completion cannot publish a snapshot.
                    runner.set = None;
                    drop(runner.tx);
                    while runner.rx.recv().is_ok() {}
                    return;
                }
                Ok(None) => self.notified.store(false, Ordering::Release),
                Ok(Some(a)) => runner.command(a),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.pending.load(Ordering::SeqCst) == 0 {
                runner.update()
            }
        }
    }
}
#[cfg(not(test))]
fn discover(cache: &Path) -> io::Result<(Policy, Catalog)> {
    Policy::discover(cache)
}
#[cfg(test)]
fn discover(cache: &Path) -> io::Result<(Policy, Catalog)> {
    // Synthetic profiles only. Tests never query the host's known folders or drives.
    let me = cache.parent().ok_or_else(denied)?.to_owned();
    let users = me.parent().ok_or_else(denied)?.to_owned();
    // Keep the fixture outside the test profile tree.
    Ok((
        Policy::new(cache.to_owned(), users, me, vec![])?,
        Catalog::default(),
    ))
}
impl Runner<'_> {
    fn restore(&mut self) {
        let Some(dir) = &self.cache else {
            self.fail("Private storage unavailable. Restore local app data and retry.");
            return;
        };
        if let Ok(mode) = session::preference(dir) {
            self.core.post(News::Theme(mode));
        }
        let Ok((policy, catalog)) = discover(dir) else {
            self.fail("Cannot verify local folders. Check profile access and rescan.");
            return;
        };
        self.policy = Some(policy);
        self.info.catalog = catalog;
        self.records = session::Records::inspect(dir).ok();
        let state = self
            .records
            .as_mut()
            .ok_or_else(denied)
            .and_then(|r| r.resume(dir));
        if !self.unchanged() {
            self.freeze("Saved data changed or is unsafe. Close other copies and restart.");
            return;
        }
        self.info.fresh = false;
        self.info.session.clear();
        self.info.temporary.clear();
        match state {
            Ok(Some(profile)) => {
                self.info.profile = profile;
                self.info.saved = true;
                self.begin(true);
            }
            Ok(None) => {
                self.info.saved = false;
                self.info.fresh = session::pristine(dir, false);
                self.announce();
                self.core
                    .state(if self.info.fresh && !self.info.catalog.common.is_empty() {
                        "Type to search · This session only"
                    } else {
                        "Choose locations to begin"
                    });
            }
            Err(_) => {
                self.info.saved = true;
                self.info.recovery = true;
                self.fail("Damaged saved data. Open Settings and choose Recover saved locations.");
            }
        }
    }
    fn unchanged(&self) -> bool {
        self.cache
            .as_ref()
            .zip(self.records.as_ref())
            .is_some_and(|(dir, r)| {
                if self.info.profile.mode == Mode::Specific
                    && self.info.profile.excluded.is_empty()
                    && !self.info.recovery
                {
                    r.check_live(dir).is_ok()
                } else {
                    r.check(dir).is_ok()
                }
            })
    }
    fn freeze(&mut self, message: &str) {
        self.set = None;
        self.records = None;
        self.info.session.clear();
        self.info.temporary.clear();
        self.info.fresh = false;
        self.info.profile = Profile::default();
        self.info.saved = false;
        self.info.recovery = false;
        self.core.post(News::Scope(PathBuf::new()));
        self.fail(message);
    }
    fn announce(&mut self) {
        if let Some(set) = &self.set {
            set.summarize(&mut self.info);
        } else {
            self.info.scanning = false;
            self.info.coverage.clear();
        }
        self.core.post(News::Locations(Box::new(self.info.clone())));
    }
    fn fail(&mut self, msg: &str) {
        self.info.error = msg.into();
        self.announce();
        self.core.state(msg);
    }
    fn begin(&mut self, changed: bool) {
        self.prepare(changed, false)
    }
    fn prepare(&mut self, changed: bool, health: bool) {
        if changed {
            self.core.post(News::Scope(self.info.root()));
            self.set = None;
        }
        if self.info.recovery || self.records.is_none() {
            return;
        }
        self.next = Instant::now() + MINUTE;
        let Some(policy) = &self.policy else { return };
        let plan = if self.info.session.is_empty() {
            policy.plan(&self.info.profile, &self.info.catalog)
        } else {
            let transient = Profile {
                locations: self.info.session.clone(),
                excluded: self.info.profile.excluded.clone(),
                exclusion_ids: self.info.profile.exclusion_ids.clone(),
                mode: Mode::Everywhere,
                ..Profile::default()
            };
            policy.plan(&transient, &self.info.catalog)
        };
        let replaced = self
            .set
            .as_ref()
            .is_none_or(|s| !s.plan.same_coverage(&plan));
        if replaced {
            if self.set.is_some() {
                self.core.post(News::View(
                    self.core.rev.load(Ordering::Acquire),
                    notice("Location coverage changed. Checking access."),
                ));
            }
            let mut set = Set::new(plan);
            if self.info.saved
                && self.info.session.is_empty()
                && !set.slots.is_empty()
                && let Some(dir) = &self.cache
                && let Ok(hints) = session::Hints::bind(dir, &self.info.profile)
            {
                set.warm(
                    hints,
                    if self.limit {
                        25_000
                    } else {
                        atlas::MAX_ENTRIES
                    },
                );
                if !self.unchanged() {
                    self.freeze("Saved folder changed. Restart Atlas.");
                    return;
                }
            }
            self.set = Some(set);
            self.dirty = true;
        }
        let Some(set) = &mut self.set else { return };
        if !set.busy() && !self.paused {
            for slot in &mut set.slots {
                slot.expanded = false;
            }
            if health && !replaced {
                let mut retry = Vec::new();
                for (i, slot) in set.slots.iter_mut().enumerate() {
                    if slot.watcher.is_none()
                        && set.plan.valid(i)
                        && let Ok(w) = Watcher::start(&set.plan.roots[i].path)
                    {
                        slot.watcher = Some(w);
                        retry.push(i);
                    }
                }
                if retry.is_empty() {
                    return;
                }
                set.queue(retry);
            } else {
                set.queue(0..set.slots.len());
            }
            if set.busy() {
                self.scans += 1;
                self.core.post(News::Scan(self.scans));
            }
        }
        if set.slots.is_empty() {
            self.core.state(if self.info.count() == 0 {
                "No active locations. Choose Locations to add a folder."
            } else {
                "Folder unavailable or excluded. Review Locations."
            });
        }
        self.announce();
    }
    // A proposal invalidates the displayed revision, not the authorized scan.
    // Publish a fresh page through update's normal access and revision checks.
    fn refuse(&mut self, action: &str, reason: &str) {
        self.dirty = true;
        self.fail(&format!("{action} refused. {reason}"));
    }

    fn apply(&mut self, action: &str, profile: io::Result<Profile>) {
        let profile = match profile {
            Ok(p) if p.excluded.len() <= atlas::locations::MAX_LOCATIONS => p,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return self.refuse(
                    action,
                    "Folder missing. Check the path or choose another folder.",
                );
            }
            _ => {
                return self.refuse(
                    action,
                    "Use an accessible local folder outside other profiles and exclusions. Check the 32-location limit.",
                );
            }
        };
        if self
            .cache
            .as_ref()
            .is_none_or(|d| session::save_locations(d, &profile).is_err())
        {
            self.freeze("Unable to save locations. Check storage and restart Atlas.");
            return;
        }
        self.records = self
            .cache
            .as_ref()
            .and_then(|d| session::Records::inspect(d).ok());
        if !self.unchanged()
            || !self.cache.as_ref().is_some_and(|d| {
                session::load_locations(d).is_ok_and(|v| v.as_ref() == Some(&profile))
            })
        {
            self.freeze("Unable to verify saved locations. Restart Atlas.");
            return;
        }
        self.info.saved = true;
        // Refilter the original session only for exclusion changes. Never
        // substitute a newly discovered root or a replacement directory.
        if profile.locations.is_empty()
            && profile.specific.is_none()
            && profile.excluded != self.info.profile.excluded
        {
            self.info.temporary.retain(|g| {
                g.enabled
                    && self.info.catalog.common.contains(g)
                    && self.policy.as_ref().is_some_and(|policy| {
                        policy.grant(&g.path, &g.origin).is_ok_and(|v| &v == g)
                    })
            });
            self.info.session = self
                .info
                .temporary
                .iter()
                .filter(|g| !profile.excluded.iter().any(|p| under(&g.path, p)))
                .cloned()
                .collect();
        } else {
            self.info.session.clear();
            self.info.temporary.clear();
        }
        self.info.fresh = false;
        self.info.error.clear();
        self.info.profile = profile;
        self.paused = false;
        self.begin(true);
    }
    fn command(&mut self, action: Action) {
        if matches!(
            action,
            Action::Folder(_) | Action::Configure(_) | Action::Forget(_)
        ) {
            if self.core.pending.fetch_sub(1, Ordering::SeqCst) > 1 {
                return;
            }
        } else if self.core.pending.load(Ordering::SeqCst) > 0
            && !matches!(action, Action::Preference(_))
        {
            return;
        }
        if matches!(
            action,
            Action::StartSession
                | Action::Folder(_)
                | Action::Configure(_)
                | Action::Forget(_)
                | Action::Fetch { .. }
                | Action::Open(..)
                | Action::Refresh
                | Action::Limit(_)
                | Action::Pause(false)
        ) {
            if !self.unchanged() {
                self.freeze("Saved folder changed or unsafe. Close other copies and restart.");
                return;
            }
            if self.info.recovery && !matches!(action, Action::Forget(_)) {
                self.fail("Damaged saved data. Open Settings and choose Recover saved locations.");
                return;
            }
        }
        match action {
            Action::StartSession => {
                // Discovery is a proposal. Require a live edit and recheck the
                // committed state before starting the existing bounded walkers.
                if !self.info.fresh
                    || self.paused
                    || self.info.saved
                    || self.info.catalog.common.is_empty()
                    || !self.core.query.lock().is_ok_and(|q| !q.trim().is_empty())
                    || self.core.pending.load(Ordering::SeqCst) != 0
                {
                    return;
                }
                self.info.fresh = false;
                if !self
                    .cache
                    .as_deref()
                    .is_some_and(|dir| session::pristine(dir, true))
                {
                    self.freeze("Saved folder changed. Restart Atlas.");
                    return;
                }
                self.info.session = self.info.catalog.common.clone();
                self.info.temporary = self.info.session.clone();
                self.info.error.clear();
                self.begin(true);
            }
            Action::Folder(path) => {
                if self
                    .cache
                    .as_ref()
                    .is_some_and(|d| session::overlaps(&path, d))
                {
                    self.refuse(
                        "Choose folder",
                        "CACHE_INSIDE_SCOPE · Choose a narrower folder outside Atlas data.",
                    );
                    return;
                }
                let result = self.policy.as_ref().ok_or_else(denied).and_then(|policy| {
                    let g = policy.grant(&path, "Folder")?;
                    if self.info.profile.excluded.iter().any(|p| under(&g.path, p)) {
                        return Err(denied());
                    }
                    Ok(Profile {
                        specific: Some(g),
                        mode: Mode::Specific,
                        ..self.info.profile.clone()
                    })
                });
                self.apply("Choose folder", result)
            }
            Action::Configure(edit) => {
                let action = match &edit {
                    Edit::Add(_) => "Add folder",
                    Edit::Exclude(_) => "Exclude folder",
                    _ => "Location change",
                };
                if let Edit::Add(path) | Edit::Exclude(path) = &edit
                    && self
                        .cache
                        .as_ref()
                        .is_some_and(|d| session::overlaps(path, d))
                {
                    return self.refuse(action, "Overlaps Atlas data. Choose a narrower folder.");
                }
                let result = self
                    .policy
                    .as_ref()
                    .ok_or_else(denied)
                    .and_then(|p| self.info.change(p, edit));
                self.apply(action, result)
            }
            Action::Preference(mode) => {
                if self
                    .cache
                    .as_ref()
                    .is_none_or(|d| session::set_preference(d, mode).is_err())
                {
                    self.core.state("Appearance changed for this session only.");
                }
            }
            Action::Forget(expected) => {
                if expected != self.info.root()
                    || (!self.info.saved && self.info.session.is_empty())
                {
                    self.core.state(
                        "Saved folder changed or unavailable. Check the folder and try again.",
                    );
                    return;
                }
                // Reject a stale confirmation if another instance has changed the preference.
                let Some(dir) = self.cache.as_ref() else {
                    self.core.state("Unable to remove saved locations.");
                    return;
                };
                let recovering = self.info.recovery;
                let result = if recovering {
                    self.records
                        .as_ref()
                        .ok_or_else(denied)
                        .and_then(|r| r.recover(dir))
                } else if session::load_locations(dir)
                    .is_ok_and(|p| p.as_ref() == self.info.saved.then_some(&self.info.profile))
                    && self.unchanged()
                {
                    self.records
                        .as_ref()
                        .ok_or_else(denied)
                        .and_then(|r| r.forget_search(dir))
                } else {
                    Err(denied())
                };
                if result.is_err() {
                    self.freeze("Unable to remove saved data. Records may remain. Close other copies and restart.");
                    return;
                }
                self.set = None;
                self.records = session::Records::inspect(dir).ok();
                self.info.recovery = false;
                self.info.fresh = false;
                self.info.session.clear();
                self.info.temporary.clear();
                self.info.profile = Profile::default();
                self.info.saved = false;
                self.info.error.clear();
                self.paused = false;
                self.core.post(News::Forgotten);
                self.announce();
                self.core.state(if recovering{
                    "Locations reset. Previous records retained in AtlasAlpha-v1. Choose folders to begin."
                }else{"Folder forgotten · All locations removed. Choose folders to begin."});
            }
            Action::Limit(on) => {
                self.limit = on;
                self.set = None;
                self.begin(true);
            }
            Action::Pause(on) => {
                self.paused = on;
                if on {
                    if let Some(s) = &mut self.set {
                        s.stop.store(true, Ordering::Release);
                        s.stop = Arc::new(AtomicBool::new(false));
                        s.todo.clear();
                        s.waiting = 0;
                        for v in &mut s.slots {
                            v.watcher = None;
                            v.finish();
                            v.batch.clear();
                            v.due = None;
                            v.catchup = None;
                            v.retry = None;
                            v.slicing = false;
                            v.status = "Paused".into();
                        }
                    }
                    self.announce();
                    self.core
                        .state("Paused · Results may be stale. Resume to refresh.");
                } else {
                    self.begin(false);
                }
            }
            Action::Refresh => {
                if self.set.is_some() {
                    self.info.error.clear();
                }
                if self.policy.is_none() {
                    self.restore()
                } else if !self.paused {
                    self.reconcile(false)
                }
            }
            Action::Fetch {
                revision,
                generation,
                offset,
                cancel,
            } => {
                if let Some(s) = &mut self.set
                    && self.last == revision
                    && s.browse
                        .as_ref()
                        .is_some_and(|b| b.generation == generation && offset <= b.cursor.shown())
                {
                    s.request = Some((revision, offset));
                    s.cancel = Some(cancel);
                }
            }
            Action::Open(hit, copy, rev) => {
                if rev != self.core.rev.load(Ordering::Acquire) {
                    return;
                }
                if self.set.as_ref().is_some_and(|s| s.authorize(&hit))
                    && self.core.pending.load(Ordering::SeqCst) == 0
                {
                    // Authorization itself may have waited on the filesystem.
                    if rev != self.core.rev.load(Ordering::Acquire) {
                        return;
                    }
                    if copy && hit.path.to_str().is_none() {
                        self.core
                            .state("This path cannot be copied as text. Use Show in Explorer.")
                    } else if copy {
                        self.core.post(News::Copy(rev, copy_path(&hit)))
                    } else if !reveal(&hit.path) {
                        self.core.state("Could not open Explorer. Try Copy path.")
                    }
                } else {
                    self.core
                        .state("Stale or inaccessible result. Rescan to refresh.");
                    self.dirty = true;
                }
            }
        }
    }
    fn reconcile(&mut self, health: bool) {
        if !self.unchanged() {
            self.freeze("Saved folder changed. Restart Atlas.");
            return;
        }
        if let Some(dir) = &self.cache {
            match discover(dir) {
                Ok((policy, catalog)) => {
                    self.info.catalog = catalog;
                    self.policy = Some(policy);
                }
                Err(_) => {
                    self.set = None;
                    self.policy = None;
                    self.core.post(News::Scope(PathBuf::new()));
                    self.fail("Location verification failed. Check profile access and rescan.");
                    return;
                }
            }
        }
        self.prepare(false, health);
    }
    fn launch(&mut self) {
        let Some(s) = &mut self.set else { return };
        while self.running < 2 && !self.paused {
            let Some(n) = s.todo.pop_front() else { return };
            let budget = s.allocation(
                n,
                if self.limit {
                    25_000
                } else {
                    atlas::MAX_ENTRIES
                },
            );
            let Some(slot) = s.slots.get_mut(n) else {
                continue;
            };
            let Some(g) = s.plan.roots.get(n) else {
                continue;
            };
            if slot.watcher.is_none() {
                slot.watcher = Watcher::start(&g.path).ok();
            }
            slot.active = true;
            slot.reserved = budget;
            let plan = s.plan.clone();
            let token = s.stop.clone();
            let tx = self.tx.clone();
            if std::thread::Builder::new()
                .spawn(move || {
                    let result =
                        plan.scan_budget(n, budget.0, budget.1, |_| !token.load(Ordering::Acquire));
                    let _ = tx.send(Done {
                        stop: token,
                        index: n,
                        result,
                    });
                })
                .is_err()
            {
                slot.status = "Worker unavailable".into();
                slot.snapshot = None;
                slot.finish();
                self.dirty = true;
                continue;
            }
            self.running += 1;
            s.waiting += 1;
        }
    }
    fn update(&mut self) {
        let now = Instant::now();
        let mut notify = false;
        while let Ok(done) = self.rx.try_recv() {
            self.running -= 1;
            let Some(set) = &mut self.set else { continue };
            if !Arc::ptr_eq(&set.stop, &done.stop) {
                continue;
            }
            set.waiting -= 1;
            let Some(slot) = set.slots.get_mut(done.index) else {
                continue;
            };
            slot.earliest = now;
            // Keep the watch armed through publication. The scan owns a
            // slot only until this matching generation completes. Deltas
            // collected during the walk remain queued for ordinary slices.
            if let Some(watch) = slot.watcher.as_mut() {
                let changes = set.plan.changes(done.index, watch, 0);
                slot.observe(changes, now);
            }
            let replay = slot.missed || !slot.batch.is_empty();
            match done.result {
                Ok(idx) => {
                    slot.status = idx
                        .coverage_status(slot.watcher.is_none())
                        .replace("periodic", "Live updates unavailable · F5 to rescan");
                    if !replay
                        && self.info.profile.mode == Mode::Specific
                        && self.info.profile.excluded.is_empty()
                        && let Some(dir) = &self.cache
                    {
                        const UNSAVED: &str =
                            "Index not saved. Search continues. Atlas will retry on the next scan.";
                        let Some(records) = &self.records else {
                            self.freeze("Unable to verify saved index. Restart Atlas.");
                            return;
                        };
                        if records.check_live(dir).is_err() {
                            self.freeze("Saved folder changed. Restart Atlas.");
                            return;
                        }
                        if session::remember_in(&self.info.root(), &idx, dir).is_err() {
                            if records.check_live(dir).is_err() || !set.plan.valid(done.index) {
                                self.freeze("Unable to verify saved folder. Restart Atlas.");
                                return;
                            }
                            self.info.error = UNSAVED.into();
                        } else {
                            self.records = records.after_snapshot(dir).ok();
                            if self.records.is_none() {
                                self.freeze("Unable to verify saved index. Restart Atlas.");
                                return;
                            }
                            if self.info.error == UNSAVED {
                                self.info.error.clear();
                            }
                        }
                    }
                    let pristine = std::mem::take(&mut slot.restored)
                        && slot
                            .snapshot
                            .as_ref()
                            .is_some_and(|old| old.same_snapshot(&idx));
                    if !replay
                        && !pristine
                        && let Some(h) = &set.hints
                        && h.store(&set.plan, done.index, &idx).is_err()
                    {
                        slot.status.push_str(" · Cache not saved");
                    }
                    slot.snapshot = Some(idx);
                    if slot.missed {
                        slot.defer(now)
                    } else {
                        slot.finish()
                    }
                    if replay {
                        slot.restored = true;

                        if !slot.batch.is_empty() {
                            slot.due = Some(now);
                            slot.slicing = true
                        }
                        slot.flush = Some(now + Duration::from_secs(3));
                    }
                }
                Err(_) => {
                    slot.snapshot = None;
                    slot.watcher = None;
                    slot.status = "Unavailable".into();
                    slot.batch.clear();
                    slot.due = None;
                    slot.finish();
                }
            }
            self.dirty = true;
            notify = true;
            if !set.busy() {
                set.expand(if self.limit {
                    25_000
                } else {
                    atlas::MAX_ENTRIES
                });
            }
            if !set.busy() {
                self.core.post(News::Walked);
                self.next = now + MINUTE;
            }
        }
        let gap = self
            .set
            .as_mut()
            .is_some_and(|s| s.check_elapsed(now, std::time::SystemTime::now()));
        if !self.paused && self.set.is_some() {
            let health = now >= self.next;
            let stale = self
                .set
                .as_ref()
                .is_some_and(|s| !s.plan.verified_exclusions());
            if (health || stale || gap) && self.set.as_ref().is_some_and(|s| !s.busy()) {
                self.reconcile(!gap && !stale);
            }
            if let Some(s) = self.set.as_mut() {
                let mut ids = s.poll(now);
                if health && !s.busy() {
                    for (i, slot) in s.slots.iter().enumerate() {
                        if slot.due.is_some() && slot.catchup.is_none() && !ids.contains(&i) {
                            ids.push(i)
                        }
                    }
                }
                let mut repair = Vec::new();
                for n in ids {
                    let limit = if self.limit {
                        25_000
                    } else {
                        atlas::MAX_ENTRIES
                    };
                    let start = Instant::now();
                    let prior = s.slots[n].reserved;
                    let updated = s.apply_slice(
                        n,
                        limit,
                        now,
                        || {
                            self.core.pending.load(Ordering::Acquire) == 0
                                && start.elapsed() < COALESCE
                        },
                        || start.elapsed(),
                    );
                    match updated {
                        Ok(false) => continue,
                        Ok(true) => {
                            let used = s.slots[n].reserved;
                            if used.0 < prior.0 || used.1 < prior.1 {
                                for peer in &mut s.slots {
                                    peer.expanded = false;
                                }
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                            // No prefix committed. Yield to the next root
                            // and retry a smaller transaction next turn.
                            self.dirty = true;
                            notify = true;
                            continue;
                        }
                        Err(_) => {
                            let slot = &mut s.slots[n];
                            // An incomplete delta is not evidence of lost access.
                            // Warm rows remain subject to live validation. A true
                            // revocation is handled by invalidate before delivery.
                            slot.restored = slot.snapshot.is_some();
                            slot.watcher = None;
                            slot.batch.clear();
                            slot.slicing = false;
                            // Even if the preceding scan completed cleanly, a
                            // second loss shortly afterwards is part of the
                            // same burst. Continue servicing the new watch,
                            // bounding full walks independently of new input.
                            if slot.catchup.is_none()
                                && slot
                                    .last_repair
                                    .is_some_and(|last| now.saturating_duration_since(last) < GAP)
                            {
                                slot.defer(now);
                            } else {
                                slot.last_repair = Some(now);
                                repair.push(n);
                            }
                        }
                    }
                    self.dirty = true;
                    notify = true;
                }
                if !s.busy() && notify {
                    s.expand(if self.limit {
                        25_000
                    } else {
                        atlas::MAX_ENTRIES
                    });
                }
                if !repair.is_empty() {
                    s.queue(repair);
                    self.scans += 1;
                    self.core.post(News::Scan(self.scans));
                    if s.slots.iter().all(|v| v.snapshot.is_none()) {
                        self.core.post(News::View(
                            self.core.rev.load(Ordering::Acquire),
                            notice("Updates interrupted. Rechecking access."),
                        ));
                    }
                } else {
                    if health
                        && !s.checking()
                        && self.info.profile.mode == Mode::Specific
                        && self.info.profile.excluded.is_empty()
                        && let Some(slot) = s.slots.first()
                        && (slot.flush.is_some() || self.info.error.starts_with("Index not saved"))
                        && let Some(idx) = &slot.snapshot
                        && let Some(dir) = &self.cache
                        && let Some(records) = &self.records
                    {
                        if records.check_live(dir).is_err() {
                            self.freeze("Saved folder changed. Restart Atlas.");
                            return;
                        }
                        if session::remember_in(&self.info.root(), idx, dir).is_err() {
                            self.info.error="Index not saved. Search continues. Atlas will retry on the next scan.".into();
                        } else {
                            self.records = records.after_snapshot(dir).ok();
                            if self.records.is_none() {
                                self.freeze("Saved folder changed. Restart Atlas.");
                                return;
                            }
                            if self.info.error.starts_with("Index not saved") {
                                self.info.error.clear();
                            }
                        }
                        notify = true;
                        self.dirty = true;
                    }
                    if !self.dirty
                        && self.last == self.core.rev.load(Ordering::Acquire)
                        && s.request.is_none()
                    {
                        s.flush_one(now);
                    }
                }
            }
        }
        self.launch();
        let id = self.core.rev.load(Ordering::Acquire);
        let Some(s) = &mut self.set else { return };
        let validate = self.dirty || self.last != id || s.request.is_some() || now >= s.validate_at;
        if validate {
            s.validate_at = now + Duration::from_secs(2);
        }
        if validate && s.invalidate() {
            if s.slots.iter().all(|v| v.snapshot.is_none()) {
                self.core.post(News::View(
                    id,
                    notice("Location unavailable. Checking remaining folders."),
                ));
            }
            self.dirty = true;
            notify = true;
        }
        if notify {
            self.announce()
        }
        let Some(s) = &mut self.set else { return };
        if self.dirty || self.last != id || s.request.is_some_and(|(rev, _)| rev != id) {
            s.request = None;
            s.cancel = None;
        }
        if self.dirty || self.last != id {
            s.browse = None;
        }
        if !self.dirty && id == self.last && s.request.is_none() {
            return;
        }
        self.last = id;
        self.dirty = false;
        if s.slots.is_empty() && self.info.count() == 0 {
            return;
        }
        let query = self
            .core
            .query
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        let cancel = s.cancel.take();
        let stopped = || {
            cancel.as_ref().is_some_and(|c| c.load(Ordering::Acquire))
                || self.core.pending.load(Ordering::SeqCst) != 0
                || self.core.rev.load(Ordering::Acquire) != id
        };
        if let Some(mut page) = s.page(&query, stopped)
            && !stopped()
        {
            if self.paused {
                page.status.push_str("   ·   Paused");
            }
            if !self.info.error.is_empty() && !self.info.error.contains(" refused.") {
                page.status.push_str(&format!("   ·   {}", self.info.error));
            }
            if self.info.saved && !self.unchanged() {
                self.freeze("Saved locations changed. Restart Atlas.");
                return;
            }
            if let Some(s) = &mut self.set
                && s.invalidate()
            {
                self.dirty = true;
                self.announce();
                self.core.post(News::View(
                    id,
                    notice("Location unavailable. Refreshing remaining folders."),
                ));
            } else if !stopped() {
                self.core.post(News::View(id, page));
            }
        }
    }
}
#[cfg(test)]
thread_local! {
    static REVEALED:std::cell::Cell<Option<PathBuf>>=const {std::cell::Cell::new(None)};
}
fn reveal(p: &Path) -> bool {
    #[cfg(test)]
    REVEALED.set(Some(p.to_owned()));
    !cfg!(test) && crate::windows::reveal(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srch_6_idx_2_late_root_and_revoked_boundary() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("atlas-late-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let a = root.join("a");
        let b = root.join("b");
        std::fs::create_dir(&a)?;
        std::fs::create_dir(&b)?;
        for n in 0..202 {
            std::fs::File::create_new(a.join(format!("a report {n:03}.txt")))?;
        }
        let exact = b.join("report.txt");
        std::fs::File::create_new(&exact)?;
        let me = root.join("Users").join("self");
        let p = Policy::new(me.join("AtlasAlpha-v1"), root.join("Users"), me, vec![])?;
        let profile = Overview::default().change(&p, Edit::TestRoots(vec![a.clone(), b]))?;
        let mut set = Set::new(p.plan(&profile, &Catalog::default()));
        set.queue(1..2);
        set.slots.first_mut().ok_or_else(denied)?.snapshot = Some(set.plan.scan(0, 300, |_| true)?);
        // The plan splits a shared budget, even while the second root waits.
        let head = set.page("report", || false).ok_or_else(denied)?;
        assert_eq!(head.hits.len(), VIEWPORT);
        set.request = Some((0, VIEWPORT));
        let limited = set.page("report", || false).ok_or_else(denied)?;
        assert_eq!(head.hits.len() + limited.hits.len(), 150);
        assert!(
            limited.status.starts_with("150 shown") && limited.status.contains("Limit reached")
        );
        set.slots.first_mut().ok_or_else(denied)?.snapshot = Some(set.plan.scan(0, 600, |_| true)?);
        let head = set.page("report", || false).ok_or_else(denied)?;
        assert_eq!(head.hits.len(), VIEWPORT);
        set.request = Some((0, VIEWPORT));
        let first = set.page("report", || false).ok_or_else(denied)?;
        assert!(first.status.contains("200 shown") && first.status.contains("Indexing"));
        let old = first.batch.ok_or_else(denied)?;
        set.slots.get_mut(1).ok_or_else(denied)?.snapshot = Some(set.plan.scan(1, 600, |_| true)?);
        set.todo.clear();
        let ready = set.page("report", || false).ok_or_else(denied)?;
        assert_eq!(ready.hits.first().map(|h| &h.path), Some(&exact));
        assert_ne!(ready.batch.ok_or_else(denied)?.generation, old.generation);
        set.request = Some((0, VIEWPORT));
        let rest = set.page("report", || false).ok_or_else(denied)?;
        assert_eq!(ready.hits.len() + rest.hits.len(), 200);
        set.request = Some((0, 200));
        let next = set.page("report", || false).ok_or_else(denied)?;
        let target = next.hits.first().ok_or_else(denied)?;
        assert_eq!(next.status, "203 matches");
        assert!(set.authorize(target));
        std::fs::rename(&a, root.join("revoked"))?;
        assert!(!set.authorize(target));
        assert!(set.invalidate());
        let reduced = set.page("report", || false).ok_or_else(denied)?;
        assert_eq!(reduced.hits.len(), 1);
        assert!(reduced.status.starts_with("1 shown") && reduced.status.contains("Unavailable"));
        drop(set);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn idx_2_bg_2_partial_ready_while_second_root_waits() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("atlas-ready-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let a = root.join("ready");
        let b = root.join("slow");
        std::fs::create_dir(&a)?;
        std::fs::create_dir(&b)?;
        let hit = a.join("Report.txt");
        std::fs::File::create_new(&hit)?;
        let me = root.join("Users").join("self");
        let cache = me.join("AtlasAlpha-v1");
        let p = Policy::new(cache, root.join("Users"), me, vec![])?;
        let info = Overview::default();
        let profile = info.change(&p, Edit::TestRoots(vec![a.clone(), b.clone()]))?;
        let mut s = Set::new(p.plan(&profile, &Catalog::default()));
        s.queue(0..2);
        let slot = s.slots.first_mut().ok_or_else(denied)?;
        slot.snapshot = Some(s.plan.scan(0, 100, |_| true)?);
        slot.status = "Ready".into();
        s.todo.pop_front();
        let page = s.page("report", || false).ok_or_else(denied)?;
        assert!(page.status.contains("1/2 ready"));
        let target = page.hits.first().ok_or_else(denied)?;
        assert!(s.authorize(target));
        assert!(s.page("report", || true).is_none());
        let now = Instant::now();
        let slot = s.slots.first_mut().ok_or_else(denied)?;
        slot.due = Some(now + Duration::from_secs(1));
        assert!(s.poll(now).is_empty());
        assert_eq!(s.poll(now + Duration::from_secs(1)), vec![0]);
        std::fs::rename(&a, root.join("gone"))?;
        assert!(!s.authorize(target) && s.invalidate());
        assert!(s.page("report", || false).is_none());
        let token = s.stop.clone();
        drop(s);
        assert!(token.load(Ordering::Acquire));
        std::fs::remove_dir_all(root)
    }
}

#[cfg(test)]
mod mode_tests {
    use super::*;
    #[test]
    fn idx_2_9_sec_7_four_modes_restart_and_revoke() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("atlas-modes-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let users = root.join("Users");
        let me = users.join("Synthetic");
        let cache = me.join("AtlasAlpha-v1");
        let docs = me.join("Documents");
        let other = root.join("Team");
        let disk = root.join("Fixed");
        for p in [&cache, &docs, &other, &disk] {
            std::fs::create_dir_all(p)?;
        }
        let policy = Policy::new(cache.clone(), users, me, vec![])?;
        let mut info = Overview {
            catalog: policy.catalog([("Documents", docs.clone())], [disk]),
            ..Overview::default()
        };
        assert_eq!(info.count(), 0);
        assert!(info.change(&policy, Edit::Common(vec![])).is_err());
        let common = info.catalog.common.clone();
        info.profile = info.change(&policy, Edit::Common(common))?;
        info.profile = info.change(&policy, Edit::Add(other.clone()))?;
        assert_eq!(info.count(), 2);
        info.profile.specific = Some(policy.grant(&other, "Folder")?);
        info.profile = info.change(&policy, Edit::Mode(Mode::Specific))?;
        assert_eq!(info.root(), other);
        info.profile = info.change(&policy, Edit::Mode(Mode::Custom))?;
        assert_eq!(info.count(), 1);
        assert_eq!(info.root(), other);
        info.profile = info.change(&policy, Edit::Mode(Mode::Pc))?;
        assert_eq!(info.count(), 0);
        let grant = info.catalog.drives.first().ok_or_else(denied)?.clone();
        info.profile = info.change(&policy, Edit::Include(grant))?;
        assert_eq!(info.count(), 1);
        info.profile = info.change(&policy, Edit::Mode(Mode::Everywhere))?;
        info.profile = info.change(&policy, Edit::Exclude(docs.clone()))?;
        assert_eq!(policy.plan(&info.profile, &info.catalog).roots.len(), 1);
        info.profile = info.change(&policy, Edit::Restore(docs))?;
        let first = info.profile.locations.first().ok_or_else(denied)?.clone();
        info.profile = info.change(&policy, Edit::Toggle(first))?;
        assert_eq!(info.count(), 1);
        let g = info.profile.locations.get(1).ok_or_else(denied)?.clone();
        info.profile = info.change(&policy, Edit::Remove(g))?;
        assert_eq!(info.count(), 0);
        assert!(info.profile.specific.is_none());
        session::save_locations(&cache, &info.profile)?;
        assert_eq!(session::load_locations(&cache)?, Some(info.profile));
        std::fs::remove_dir_all(root)
    }
}
