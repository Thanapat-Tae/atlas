use atlas::{Index, Query, Watcher, session};
use eframe::egui;
mod mail;
#[cfg(test)]
#[path = "traversal.rs"]
mod traversal;
mod worker;

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    time::{Duration, Instant},
};
pub use worker::{Edit, Overview};

#[derive(Clone, PartialEq)]
pub struct Hit {
    pub path: PathBuf,
    pub name: String,
    pub id: String,
    pub spans: Vec<[usize; 2]>,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}
#[derive(Default, Clone)]
pub struct Page {
    pub batch: Option<Batch>,
    pub hits: Vec<Hit>,
    pub status: String,
    pub indexed: usize,
    pub message: String,
}
#[derive(Clone, Copy, Default)]
pub struct Batch {
    pub generation: u64,
    pub start: usize,
    pub shown: usize,
    pub more: bool,
    pub continuation: bool,
}
pub enum Action {
    Fetch {
        revision: u64,
        generation: u64,
        offset: usize,
        cancel: Arc<AtomicBool>,
    },
    StartSession,
    Folder(PathBuf),
    Configure(Edit),
    Refresh,
    Forget(PathBuf),
    Preference(u8),
    Open(Hit, bool, u64),
    Pause(bool),
    Limit(bool),
}
pub enum News {
    Forgotten,
    Scope(PathBuf),
    Theme(u8),
    State(String),
    View(u64, Page),
    Locations(Box<Overview>),
    Copy(u64, String),
    Walked,
    Scan(usize),
}
// Field order matters: close both channels before joining the worker.
// A worker waiting to publish a page is released by the receiver drop.
struct Worker(Option<std::thread::JoinHandle<()>>);
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(thread) = self.0.take() {
            let _ = thread.join();
        }
    }
}
pub struct Client {
    pub rx: mail::Inbox,
    tx: SyncSender<Option<Action>>,
    query: Arc<Mutex<String>>,
    revision: Arc<AtomicU64>,
    pending: Arc<AtomicU64>,
    notified: Arc<AtomicBool>,
    _worker: Worker,
}
impl Client {
    #[cfg(test)]
    pub(super) fn isolated() -> (Self, Receiver<Option<Action>>, SyncSender<News>) {
        let (tx, requests) = mpsc::sync_channel(16);
        let (reply, rx) = mpsc::sync_channel(16);
        (
            Self {
                rx: mail::Inbox::Fake(rx),
                tx,
                query: Arc::new(Mutex::new(String::new())),
                revision: Arc::new(AtomicU64::new(0)),
                pending: Arc::new(AtomicU64::new(0)),
                notified: Arc::new(AtomicBool::new(false)),
                _worker: Worker(None),
            },
            requests,
            reply,
        )
    }
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, requests) = mpsc::sync_channel(16);
        let (reply, rx) = mail::channel();
        let query = Arc::new(Mutex::new(String::new()));
        let revision = Arc::new(AtomicU64::new(0));
        let pending = Arc::new(AtomicU64::new(0));
        let notified = Arc::new(AtomicBool::new(false));
        let core = Core {
            notified: notified.clone(),
            pending: pending.clone(),
            ctx,
            reply,
            query: query.clone(),
            rev: revision.clone(),
        };
        let thread = std::thread::spawn(move || core.run(requests));
        Self {
            rx,
            tx,
            query,
            revision,
            pending,
            notified,
            _worker: Worker(Some(thread)),
        }
    }
    pub fn search(&self, q: &str) {
        if let Ok(mut slot) = self.query.lock() {
            *slot = q.into();
        }
        // The slot holds the newest edit. One queued notification is enough,
        // leaving capacity for a control command during a long folder walk.
        self.revision.fetch_add(1, Ordering::Release);
        if !self.notified.swap(true, Ordering::AcqRel) && self.tx.try_send(None).is_err() {
            self.notified.store(false, Ordering::Release);
        }
    }
    pub fn current(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }
    pub fn send(&self, action: Action) -> bool {
        let invalidate = matches!(
            action,
            Action::Folder(_) | Action::Configure(_) | Action::Forget(_)
        );
        if invalidate {
            self.pending.fetch_add(1, Ordering::SeqCst);
            self.revision.fetch_add(1, Ordering::Release);
        }
        let ok = self.tx.try_send(Some(action)).is_ok();
        if invalidate && !ok {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
        ok
    }
}
struct Core {
    ctx: egui::Context,
    reply: mail::Replies,
    query: Arc<Mutex<String>>,
    rev: Arc<AtomicU64>,
    pending: Arc<AtomicU64>,
    notified: Arc<AtomicBool>,
}
const MINUTE: Duration = Duration::from_secs(60);
fn notice(s: &str) -> Page {
    Page {
        message: s.into(),
        ..Default::default()
    }
}
fn describe(
    browse: &mut Option<Browse>,
    indexes: &[&Index],
    query: &str,
    stop: impl Fn() -> bool + Sync,
) -> Option<Page> {
    *browse = None;
    let q = match Query::parse(query) {
        Ok(q) => q,
        Err(atlas::Error::Content) => {
            return Some(notice(
                "SANDBOX_UNVERIFIED · Content search is disabled. Search by filename.",
            ));
        }
        Err(e) => {
            return Some(notice(&format!(
                "{} · Edit your search to continue.",
                e.code().replace('_', " ")
            )));
        }
    };
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut active = Browse {
        generation: NEXT.fetch_add(1, Ordering::Relaxed),
        query: q,
        cursor: Default::default(),
        starts: vec![],
    };
    let page = active.fetch(indexes, 0, stop)?;
    *browse = Some(active);
    Some(page)
}
// Enough for the initial desktop viewport at common window sizes.
// The next delivery completes the same 200-row interval.
pub(super) const VIEWPORT: usize = 24;
struct Browse {
    generation: u64,
    query: Query,
    cursor: atlas::locations::Cursor,
    starts: Vec<usize>,
}
impl Browse {
    fn fetch(
        &mut self,
        indexes: &[&Index],
        offset: usize,
        stop: impl Fn() -> bool + Sync,
    ) -> Option<Page> {
        let continuation = !self.starts.is_empty();
        let start = if offset == self.cursor.shown() {
            offset
        } else {
            *self.starts.get(
                self.starts
                    .partition_point(|&n| n <= offset)
                    .checked_sub(1)?,
            )?
        };
        let q = &self.query;
        let forward = offset == self.cursor.shown();
        let limit = if start < VIEWPORT {
            VIEWPORT - start
        } else {
            atlas::locations::BATCH - start % atlas::locations::BATCH
        };
        let (r, details) = self.cursor.deliver(indexes, q, start, limit, &stop)?;
        if forward {
            self.starts.push(offset);
        }
        let skipped = r.unavailable + indexes.iter().map(|i| i.skipped).sum::<usize>();
        let indexed = indexes.iter().map(|i| i.count()).sum();
        let mut page = Page {
            indexed,
            batch: Some(Batch {
                generation: self.generation,
                start,
                shown: r.total,
                more: r.lower_bound,
                continuation,
            }),
            ..Default::default()
        };
        for ((path, spans), (id, meta)) in r.paths.into_iter().zip(r.name_ranges).zip(details) {
            if stop() {
                return None;
            }

            let name = atlas::display_name(path.file_name()?);
            page.hits.push(Hit {
                path: path.to_owned(),
                name: name.into(),
                id,
                spans,
                size: meta.len(),
                modified: meta.modified().ok(),
            });
        }
        let shown = r.total;
        let capped = indexes.iter().any(|i| i.capped);
        let mut s = if r.lower_bound {
            format!("{shown} shown   ·   More available")
        } else if skipped > 0 || capped {
            format!("{shown} shown")
        } else if shown == 1 {
            "1 match".into()
        } else {
            format!("{shown} matches")
        };
        if skipped > 0 {
            s.push_str(&format!("   ·   Partial · {skipped} skipped"));
        }
        if capped {
            s.push_str("   ·   Partial · Limit reached");
        }

        if q.unknown_filter {
            s.push_str("   ·   Unknown filter treated as text");
        }
        if shown == 0 {
            page.message = if indexed == 0 && skipped == 0 {
                "This folder is empty. Choose another folder or rescan."
            } else {
                "No matches."
            }
            .into();
        }
        page.status = s;
        Some(page)
    }
}
pub(super) fn copy_path(hit: &Hit) -> String {
    hit.path.display().to_string()
}
fn verified(hit: &Hit) -> bool {
    atlas::file_identity(&hit.path).is_ok_and(|id| id == hit.id)
}
impl Core {
    fn post(&self, n: News) {
        if self.reply.send(n).is_ok() {
            self.ctx.request_repaint();
        }
    }
    fn state(&self, s: &str) {
        self.post(News::State(s.into()));
    }
}
#[test]
fn srch_5_burst_leaves_room_for_control_actions() {
    let (client, rx, _reply) = Client::isolated();
    for n in 0..1024 {
        client.search(&n.to_string());
    }
    assert_eq!(client.current(), 1024);
    assert!(client.send(Action::Refresh));
    assert_eq!(rx.try_iter().count(), 2);
    assert!(client.query.lock().is_ok_and(|s| s.as_str() == "1023"));
}
