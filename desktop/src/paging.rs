//! UI holds a contiguous window of at most three materialized batches.
//! Selection and scroll offsets always use ranks in the full snapshot.
use super::*;
use std::collections::VecDeque;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
const TIMEOUT: f64 = 10.;
#[derive(Default)]
pub(super) struct Paging {
    pub base: usize,
    pub anchor: Option<(ClickTarget, f32)>,
    pub reset_motion: bool,
    chunks: VecDeque<usize>,
    pub pin: Option<(usize, engine::Hit)>,
    pub goal: Option<usize>,
    pub restore_focus: bool,
    pub waiting: Option<(usize, f64)>,
    cancel: Option<Arc<AtomicBool>>,
    previous: Option<usize>,
    forward: Option<bool>,
    pub failed: Option<usize>,
}
impl Paging {
    pub fn interrupt(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.store(true, Ordering::Release);
        }
        self.waiting = None;
    }

    // A small movement near a boundary can follow a much larger jump.
    // Keep the travel direction while a batch is loading. Prefetch at
    // most the adjacent interval, never another one from a stationary list.
    fn leads(&mut self, row: usize) -> (usize, usize) {
        const NEAR: usize = 24;
        let old = self.previous.replace(row);
        if let Some(previous) = old
            && previous != row
        {
            self.forward = Some(row > previous);
        }
        match self.forward {
            // Leave the first viewport as a reversal buffer. A single
            // step across a boundary must not evict the preceding batch.
            Some(true) => (NEAR, atlas::locations::BATCH - NEAR),
            // On a reversal, start rechecking the preceding interval while
            // the last complete resident batch still buffers the viewport.
            Some(false) => (atlas::locations::BATCH + NEAR, NEAR),
            None => (NEAR, NEAR),
        }
    }
    pub fn begin(&mut self, n: usize, focus: bool) {
        self.chunks.push_back(n);
        self.restore_focus = focus;
    }
}
impl App {
    // A refreshed first viewport can stop just before the current selection.
    // Request its continuation in the same event turn, with only a path and
    // identity as the restore key. No stale Hit remains actionable.
    pub(super) fn resume_selection(&mut self, ctx: &Context) {
        if self.locations.restore.is_some() && self.more() && self.paging.goal.is_none() {
            self.ask(ctx, self.known());
        }
    }
    // A user can scroll far from the selected result without moving focus.
    // Track that viewport independently when a new snapshot replaces the list.
    pub(super) fn viewport_target(&mut self) -> Option<(ClickTarget, f32)> {
        if let Some(saved) = self.paging.anchor.take() {
            return Some(saved);
        }
        if self.page.batch.is_none() || self.focus_row || self.paging.goal.is_some() {
            return None;
        }
        // The signed delta preserves the selected row's actual screen
        // position, including a partially visible first or last row.
        let first = (self.top / ROW).floor() as usize;
        let row = self
            .selected
            .filter(|&i| {
                let y = i as f32 * ROW;
                y < self.top + self.visible && y + ROW > self.top
            })
            .or_else(|| (first > 0).then_some(first))?;
        let hit = self.loaded(row)?;
        Some((
            ClickTarget {
                id: hit.id.clone(),
                path: hit.path.clone(),
            },
            self.top - row as f32 * ROW,
        ))
    }
    pub(super) fn restore_viewport(&mut self) {
        if let Some((target, delta)) = self.paging.anchor.take() {
            if let Some(i) = self
                .page
                .hits
                .iter()
                .position(|h| target.matches(h) && self.page.unique_path(h))
            {
                let y = ((self.paging.base + i) as f32 * ROW + delta).max(0.);
                let limit = (self.known() as f32 * ROW - self.visible).max(0.);
                self.scroll = Some(y.min(limit));
                self.paging.reset_motion = true;
                if y > limit && self.more() {
                    self.paging.anchor = Some((target, delta));
                }
            } else if self.more() && !self.page.hits.iter().any(|h| h.path == target.path) {
                self.paging.anchor = Some((target, delta));
            }
        }
    }
    pub(super) fn known(&self) -> usize {
        self.page.batch.map_or(self.page.hits.len(), |b| b.shown)
    }
    pub(super) fn more(&self) -> bool {
        self.page.batch.is_some_and(|b| b.more)
    }
    pub(super) fn loaded(&self, i: usize) -> Option<&engine::Hit> {
        self.page.hits.get(i.checked_sub(self.paging.base)?)
    }
    pub(super) fn ask(&mut self, ctx: &Context, offset: usize) {
        let Some(b) = self.page.batch else { return };
        if self.pending_query
            || self.paging.waiting.is_some()
            || self.deferred.is_some()
            || (offset >= b.shown && !b.more)
        {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        if self.client.send(Action::Fetch {
            cancel: cancel.clone(),
            revision: self.client.current(),
            generation: b.generation,
            offset: offset.min(b.shown),
        }) {
            self.paging.cancel = Some(cancel);
            self.paging.failed = None;
            self.paging.waiting = Some((offset.min(b.shown), ctx.input(|i| i.time) + TIMEOUT));
            ctx.request_repaint_after(std::time::Duration::from_secs(10));
        } else {
            self.paging.failed = Some(offset);
        }
    }
    pub(super) fn prefetch(&mut self, ctx: &Context, visible: std::ops::Range<usize>) {
        if self.pending_query || self.page.batch.is_none() {
            return;
        }
        let now = ctx.input(|i| i.time);
        let start = self.paging.base;
        let end = start + self.page.hits.len();
        let restore = self.locations.restore.is_some() || self.paging.anchor.is_some();
        let demand = self.paging.goal.or_else(|| {
            (!restore && (visible.start < start || visible.start >= end)).then_some(visible.start)
        });
        // Only one useful fetch at a time. Keep an aligned request, but
        // interrupt speculative work if navigation needs a different range.
        if let Some(target) = demand {
            let needed = target.min(self.known());
            let group = |i: usize| (i / atlas::locations::BATCH, i < engine::VIEWPORT);
            if let Some((offset, _)) = self.paging.waiting
                && group(offset) != group(needed)
            {
                self.paging.interrupt();
            }
            if self.paging.failed.is_some_and(|i| i != needed) {
                self.paging.failed = None;
            }
        }
        let (before, after) = self.paging.leads(visible.start);
        if let Some((offset, deadline)) = self.paging.waiting
            && now >= deadline
        {
            self.paging.failed = Some(offset);
            self.paging.interrupt();
        }
        if self.paging.failed.is_some() || self.paging.waiting.is_some() {
            return;
        }
        if let Some(goal) = self.paging.goal {
            self.ask(ctx, goal);
        } else if restore && self.more() {
            self.ask(ctx, self.known());
        } else if visible.start < start || visible.start >= end {
            self.ask(ctx, visible.start);
        } else if visible.end + after >= end
            && (end < self.known() || self.more())
            && (self.paging.chunks.len() < 3
                || self
                    .paging
                    .chunks
                    .front()
                    .is_some_and(|n| start + n <= visible.start))
        {
            self.ask(ctx, end);
        } else if start > 0
            && visible.start < start + before
            && (self.paging.chunks.len() < 3
                || self
                    .paging
                    .chunks
                    .back()
                    .is_some_and(|n| end - n >= visible.end))
        {
            self.ask(ctx, start - 1);
        }
    }
    pub(super) fn integrate(&mut self, ctx: &Context, mut next: Page) {
        let (Some(current), Some(batch), Some((offset, _))) =
            (self.page.batch, next.batch, self.paging.waiting)
        else {
            return;
        };
        let start = batch.start;
        let len = next.hits.len();
        if batch.generation != current.generation
            || !(start..start + len).contains(&offset)
            || batch.shown < current.shown
        {
            return;
        }
        let pin = self.selected.zip(self.selected_hit().cloned());
        let p = &mut self.paging;

        p.waiting = None;
        p.cancel = None;
        p.failed = None;
        let front = start + len == p.base;
        if front {
            p.base = start;
            p.chunks.push_front(len);
            next.hits.append(&mut self.page.hits);
        } else {
            if start == p.base + self.page.hits.len() {
                self.page.hits.append(&mut next.hits);
                next.hits = std::mem::take(&mut self.page.hits);
            } else {
                p.chunks.clear();
                p.base = start;
            }
            p.chunks.push_back(len);
        }
        if p.chunks.len() > 3 {
            if front {
                if let Some(n) = p.chunks.pop_back() {
                    next.hits.truncate(next.hits.len() - n);
                }
            } else if let Some(n) = p.chunks.pop_front() {
                p.base += n;
                next.hits.drain(..n);
            }
        }
        self.status = next.status.clone();
        self.page = next;
        self.paging.pin = None;
        if let Some((i, old)) = pin {
            if let Some(h) = self.loaded(i) {
                if h.id != old.id || h.path != old.path {
                    self.lose_selection(ctx);
                    self.replaced = true;
                }
            } else {
                self.paging.pin = Some((i, old));
            }
        }
        if let Some(target) = self.locations.restore.as_ref() {
            if let Some(i) = self
                .page
                .hits
                .iter()
                .position(|h| target.matches(h) && self.page.unique_path(h))
            {
                self.locations.restore = None;
                self.selected = Some(self.paging.base + i);
                self.focus_row = self.paging.restore_focus && ctx.memory(|m| m.focused().is_none());
                self.ensure_visible();
            } else if self
                .page
                .hits
                .iter()
                .any(|h| h.path == target.path && h.id != target.id)
            {
                self.replaced = true;
                self.locations.restore = None;
            } else if !self.more() && !self.locations.info.scanning {
                self.locations.restore = None;
            }
        }
        self.restore_viewport();
        self.resume_selection(ctx);
        if let Some(i) = self.paging.goal {
            let goal = if self.more() {
                i
            } else {
                i.min(self.known().saturating_sub(1))
            };
            if self.loaded(goal).is_some() {
                self.select_rank(goal);
            }
        }
        ctx.request_repaint();
    }
    pub(super) fn select_rank(&mut self, next: usize) {
        self.paging.goal = None;
        self.paging.pin = None;
        self.selected = Some(next);
        self.replaced = false;
        self.show_details = false;
        self.first_click = None;
        self.ensure_visible();
        self.focus_row = true;
    }
}
