//! Only the newest replaceable state is meaningful on resume. Keep commands,
//! errors, clipboard responses and requested continuations in FIFO order.
//! Backpressure applies to solicited responses, never routine idle updates.
use super::*;
use std::{
    collections::VecDeque,
    sync::{Condvar, mpsc::TryRecvError},
};

#[derive(Default)]
struct Pending {
    events: VecDeque<News>,
    closed: bool,
}
#[derive(Default)]
pub(crate) struct Queue {
    pending: Mutex<Pending>,
    space: Condvar,
}

fn supersedes(next: &News, old: &News) -> bool {
    match (next, old) {
        (News::View(_, p), News::View(..)) => !p.batch.is_some_and(|b| b.continuation),
        (News::Scope(_) | News::Forgotten, News::View(..) | News::Locations(_)) => true,
        (News::Locations(n), News::Locations(o)) => o.error.is_empty() || o.error == n.error,
        (News::Scan(_), News::Scan(_) | News::Walked) | (News::Walked, News::Walked) => true,
        _ => false,
    }
}
fn replaceable(event: &News) -> bool {
    match event {
        News::View(_, p) => !p.batch.is_some_and(|b| b.continuation),
        News::Locations(info) => info.error.is_empty(),
        News::Scan(_) | News::Walked => true,
        _ => false,
    }
}
pub(super) enum Replies {
    Live(Arc<Queue>),
    #[cfg(test)]
    Fake(SyncSender<News>),
}
#[cfg(test)]
impl From<SyncSender<News>> for Replies {
    fn from(value: SyncSender<News>) -> Self {
        Self::Fake(value)
    }
}
pub(crate) enum Inbox {
    Live(Arc<Queue>),
    #[cfg(test)]
    Fake(Receiver<News>),
}
pub(super) fn channel() -> (Replies, Inbox) {
    let shared = Arc::new(Queue::default());
    (Replies::Live(shared.clone()), Inbox::Live(shared))
}
impl Replies {
    pub(super) fn send(&self, event: News) -> Result<(), ()> {
        let q = match self {
            Self::Live(q) => q,
            #[cfg(test)]
            Self::Fake(tx) => return tx.send(event).map_err(|_| ()),
        };
        let mut p = q.pending.lock().map_err(|_| ())?;
        p.events.retain(|old| !supersedes(&event, old));
        while !p.closed && p.events.len() >= 16 && !replaceable(&event) {
            p = q.space.wait(p).map_err(|_| ())?;
        }
        if p.closed {
            return Err(());
        }
        p.events.push_back(event);
        Ok(())
    }
}
impl Inbox {
    pub(crate) fn try_recv(&self) -> Result<News, TryRecvError> {
        let q = match self {
            Self::Live(q) => q,
            #[cfg(test)]
            Self::Fake(rx) => return rx.try_recv(),
        };
        let mut p = q.pending.lock().map_err(|_| TryRecvError::Disconnected)?;
        let n = p.events.pop_front().ok_or(TryRecvError::Empty)?;
        q.space.notify_one();
        Ok(n)
    }
    #[cfg(test)]
    pub(crate) fn try_iter(&self) -> impl Iterator<Item = News> + '_ {
        std::iter::from_fn(|| self.try_recv().ok())
    }
}
impl Drop for Inbox {
    fn drop(&mut self) {
        match self {
            Self::Live(q) => {
                if let Ok(mut p) = q.pending.lock() {
                    p.closed = true;
                    q.space.notify_all();
                }
            }
            #[cfg(test)]
            Self::Fake(_) => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unread_progress_collapses_but_control_order_survives() {
        let (tx, rx) = channel();
        assert!(tx.send(News::State("blocked".into())).is_ok());
        for i in 0..100 {
            assert!(tx.send(News::Scan(i)).is_ok());
            assert!(tx.send(News::Locations(Box::default())).is_ok());
            assert!(tx.send(News::Walked).is_ok());
            assert!(
                tx.send(News::View(
                    7,
                    Page {
                        indexed: i,
                        ..Default::default()
                    }
                ))
                .is_ok()
            );
            if i == 30 {
                assert!(tx.send(News::Copy(7, "expected".into())).is_ok());
            }
        }
        let actual: Vec<_> = rx.try_iter().collect();
        assert!(
            matches!(actual.as_slice(),[News::State(_), News::Copy(7,_), News::Scan(99),News::Locations(_),News::Walked,News::View(7,p)] if p.indexed==99)
        );
    }
    #[test]
    fn forgotten_scope_retracts_queued_rows_and_disconnect_wakes_sender() {
        let (tx, rx) = channel();
        assert!(tx.send(News::View(0, Page::default())).is_ok());
        assert!(tx.send(News::Forgotten).is_ok());
        assert!(matches!(rx.try_recv(), Ok(News::Forgotten)));
        assert!(rx.try_recv().is_err());
        for _ in 0..16 {
            assert!(tx.send(News::Theme(1)).is_ok());
        }
        let t = std::thread::spawn(move || tx.send(News::Theme(2)));
        drop(rx);
        assert!(matches!(t.join(), Ok(Err(()))));
    }
}
