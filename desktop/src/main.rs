#![windows_subsystem = "windows"]
#![deny(unsafe_code)]
mod availability;
mod draw;
mod engine;
mod keyboard;
mod locations;
mod paging;
mod screen;
mod shortcut;
#[cfg(test)]
mod tests;
#[allow(unsafe_code)]
mod windows;
use draw::{Palette, ROW, rect};
use eframe::egui::{self, *};
use engine::{Action, Client, News, Page};
use std::{path::PathBuf, process::ExitCode, sync::mpsc::Receiver};

fn atlas_icon() -> IconData {
    eframe::icon_data::from_png_bytes(include_bytes!(concat!(env!("OUT_DIR"), "/atlas.png")))
        .expect("embedded Atlas icon")
}

fn main() -> ExitCode {
    if std::env::args_os().nth(1).is_some() {
        return atlas::cli::execute();
    }
    std::panic::set_hook(Box::new(|_| {}));
    let _instance = match windows::instance::acquire() {
        Ok(Some(guard)) => guard,
        Ok(None) => return ExitCode::SUCCESS,
        Err(()) => {
            windows::instance::unavailable();
            return ExitCode::from(3);
        }
    };
    let run = std::panic::catch_unwind(|| {
        let options = eframe::NativeOptions {
            viewport: ViewportBuilder::default()
                .with_title("Atlas")
                .with_icon(atlas_icon())
                .with_inner_size([1060., 694.])
                .with_min_inner_size([620., 432.]),
            centered: true,
            ..Default::default()
        };
        eframe::run_native(
            "Atlas",
            options,
            Box::new(|cc| {
                // Developer window test exercises eframe's real error path.
                #[cfg(debug_assertions)]
                if std::env::var_os("ATLAS_TEST_INIT_ERROR").is_some() {
                    return Err(std::io::Error::other("synthetic initialization failure").into());
                }
                Ok(Box::new(App::new(&cc.egui_ctx)))
            }),
        )
    });
    if matches!(run, Ok(Ok(()))) {
        ExitCode::SUCCESS
    } else {
        windows::failure();
        ExitCode::from(3)
    }
}
#[derive(PartialEq)]
struct ClickTarget {
    id: String,
    path: PathBuf,
}

impl ClickTarget {
    fn matches(&self, hit: &engine::Hit) -> bool {
        self.id == hit.id && self.path == hit.path
    }
}

impl Page {
    fn follow(&self, old: &engine::Hit, next: &Page) -> Option<usize> {
        if !self.unique_path(old) {
            return None;
        }
        if let Some((i, same)) = next
            .hits
            .iter()
            .enumerate()
            .find(|(_, h)| h.path == old.path)
        {
            // A replacement at the previous path is not a rename.
            return (same.id == old.id && next.unique_path(same)).then_some(i);
        }
        // With multiple hard links a surviving sibling isn't proof of a rename.
        if self.hits.iter().filter(|h| h.id == old.id).count() != 1 {
            return None;
        }
        let mut candidates = next.hits.iter().enumerate().filter(|(_, h)| h.id == old.id);
        let (i, renamed) = candidates.next()?;
        (candidates.next().is_none() && next.unique_path(renamed)).then_some(i)
    }

    fn unique_path(&self, hit: &engine::Hit) -> bool {
        !hit.id.is_empty()
            && !hit.path.as_os_str().is_empty()
            && self
                .hits
                .iter()
                .filter(|other| other.path == hit.path)
                .count()
                == 1
    }
    fn visual_move(&self, next: &Page) -> bool {
        !self.hits.is_empty()
            && self.hits.len() <= next.hits.len()
            && self
                .hits
                .iter()
                .zip(&next.hits)
                .any(|(a, b)| a.path != b.path)
            && self.hits.iter().all(|old| {
                self.unique_path(old)
                    && next
                        .hits
                        .iter()
                        .any(|new| old == new && next.unique_path(new))
            })
    }
    fn contains_target(&self, target: &ClickTarget) -> bool {
        self.hits
            .iter()
            .any(|h| target.matches(h) && self.unique_path(h))
    }
}

enum Editor {
    Search,
    Folder,
}

struct App {
    mark: TextureHandle,
    locations: locations::ScopeUi,
    shortcut: shortcut::Binding,
    availability: availability::Options,
    client: Client,
    contrast_on: bool,
    page: Page,
    root: PathBuf,
    location: String,
    folder_base: Option<String>,
    forget_scope: Option<PathBuf>,
    forgetting: bool,
    cancel_focus: bool,
    q: String,
    // A new query starts at row zero. None is a lost selection and remains
    // empty across background updates, even if the list fills up again.
    paging: paging::Paging,
    selected: Option<usize>,
    first_click: Option<ClickTarget>,
    pressed_row: Option<ClickTarget>,
    mode: u8,
    settings: bool,
    paused: bool,
    picker: Option<Receiver<windows::Choice>>,
    focus: bool,
    folder_focus: bool,
    scroll: Option<f32>,
    top: f32,
    visible: f32,
    scans: usize,
    limited: bool,
    last_walk: Option<std::time::SystemTime>,
    status: String,
    busy: bool,
    focus_row: bool,
    restore_row: bool,
    compact_paths: bool,
    show_details: bool,
    pending_query: bool,
    replaced: bool,
    list_rect: Rect,
    deferred: Option<(f64, Page)>,
}
impl App {
    fn new(ctx: &Context) -> Self {
        let mut app = Self::from_client(ctx, Client::start(ctx.clone()));
        app.start_shortcut(ctx);
        app
    }
    fn from_client(ctx: &Context, client: Client) -> Self {
        ctx.add_plugin(keyboard::Keyboard::default());
        ctx.all_styles_mut(|s| {
            s.animation_time = 0.;
            s.scroll_animation = egui::style::ScrollAnimation::none();
        });
        let icon = atlas_icon();
        let mark = ctx.load_texture(
            "Atlas",
            ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            TextureOptions::LINEAR,
        );
        Self {
            mark,
            client,
            locations: Default::default(),
            shortcut: Default::default(),
            availability: Default::default(),
            contrast_on: false,
            page: Page::default(),
            root: PathBuf::new(),
            location: String::new(),
            folder_base: None,
            forget_scope: None,
            forgetting: false,
            cancel_focus: false,
            q: String::new(),
            paging: Default::default(),
            selected: Some(0),
            first_click: None,
            pressed_row: None,
            mode: 0,
            settings: false,
            paused: false,
            picker: None,
            focus: true,
            folder_focus: false,
            scroll: None,
            top: 0.,
            visible: 300.,
            scans: 0,
            limited: false,
            last_walk: None,
            status: "Checking search locations…".into(),
            busy: false,
            focus_row: false,
            restore_row: false,
            compact_paths: false,
            show_details: false,
            pending_query: false,
            replaced: false,
            list_rect: Rect::NOTHING,
            deferred: None,
        }
    }
    fn action(&mut self, a: Action) {
        if !self.client.send(a) {
            self.status = "Busy · Retry this action".into();
        }
    }
    fn selected_hit(&self) -> Option<&engine::Hit> {
        if self.pending_query {
            return None;
        }
        let i = self.selected?;
        self.loaded(i).or_else(|| {
            self.paging
                .pin
                .as_ref()
                .filter(|(rank, _)| *rank == i)
                .map(|(_, h)| h)
        })
    }
    fn open(&mut self, copy: bool) {
        if self.paging.goal.is_some() {
            return;
        }
        if self.forgetting
            || self.locations.open
            || self.locations.changing
            || self.settings
            || self.forget_scope.is_some()
        {
            return;
        }
        if let Some(hit) = self
            .selected_hit()
            .filter(|h| {
                self.page.unique_path(h)
                    || self.paging.pin.as_ref().is_some_and(|(_, pin)| pin == *h)
            })
            .cloned()
        {
            // Let the worker validate this exact file before finishing a
            // speculative page. The next frame can resume the fetch.
            self.paging.interrupt();
            self.action(Action::Open(hit, copy, self.client.current()));
        }
    }
    fn choose(&mut self, dir: PathBuf) {
        self.locations.intent = false;
        if self.forgetting || self.forget_scope.is_some() || self.locations.changing {
            return;
        }
        if !self.client.send(Action::Folder(dir.clone())) {
            self.status = "Busy · Retry this action".into();
            return;
        }
        self.locations.changing = true;
        self.remember_target();
        self.forget_scope = None;
        self.folder_base = None;
        self.location = dir.display().to_string();
        self.reset_page();
        self.selected = Some(0);
        self.scroll = Some(0.);
        self.focus_editor(Editor::Search);
        self.busy = true;
        self.status = "Checking folder…".into();
    }
    fn reset_page(&mut self) {
        self.paging = Default::default();
        self.page = Page::default();
        self.pressed_row = None;
        self.first_click = None;
        self.pending_query = false;
        self.deferred = None;
        self.show_details = false;
        self.focus_row = false;
        self.restore_row = false;
        self.replaced = false;
    }
    fn search(&mut self) {
        if self.page.batch.is_some() {
            self.reset_page();
        }
        self.locations.restore = None;
        self.first_click = None;
        self.deferred = None;
        self.selected = Some(0);
        self.scroll = Some(0.);
        self.focus_row = false;
        self.restore_row = false;
        self.replaced = false;
        if self.root.as_os_str().is_empty() || atlas::Query::parse(&self.q).is_err() {
            self.reset_page();
        }
        if self.q.trim().is_empty() {
            self.locations.intent = false;
        }
        self.client.search(&self.q);
        self.pending_query = !self.root.as_os_str().is_empty()
            && !self.status.contains("unavailable")
            && !self.status.contains("offline");
        if self.pending_query {
            self.status = "Searching…".into();
        }
    }
    fn theme(&mut self, ctx: &Context, mode: u8) {
        self.mode = mode;
        ctx.set_theme(match mode {
            1 => ThemePreference::Light,
            2 => ThemePreference::Dark,
            _ => ThemePreference::System,
        });
    }
    fn ensure_visible(&mut self) {
        let Some(index) = self.selected else { return };
        let y = index as f32 * ROW;
        if y < self.top {
            self.scroll = Some(y);
        } else if y + ROW > self.top + self.visible {
            self.scroll = Some(y + ROW - self.visible);
        }
    }
    fn lose_selection(&mut self, ctx: &Context) {
        self.paging.pin = None;
        self.paging.goal = None;
        self.selected = None;
        self.replaced = false;
        self.show_details = false;
        self.first_click = None;
        self.focus_row = false;
        self.restore_row = false;
        self.scroll = None;
        // Remove actionable focus without interrupting other controls.
        let row = self.focused_row(ctx).is_some();
        // https://docs.rs/egui/0.38.1/egui/struct.Memory.html#method.surrender_focus
        ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused()
                && (row || id == Id::unique("Show in Explorer") || id == Id::unique("Copy path"))
            {
                memory.surrender_focus(id);
            }
        });
    }
    fn loss_message(&self) -> &'static str {
        if self.replaced {
            "This file was replaced. Select it again."
        } else if self.locations.restore.is_some() {
            if self.paging.failed.is_some() {
                "Could not check the selection. Rescan or choose a result."
            } else {
                "Checking selected file…"
            }
        } else {
            "The selection changed. Choose a result to continue."
        }
    }
    fn publish(&mut self, ctx: &Context, view: Page) {
        if view.batch.is_some_and(|b| b.continuation) {
            self.integrate(ctx, view);
            return;
        }
        let anchor = self.viewport_target();
        let mut restore_focus = self.paging.restore_focus;
        self.first_click = self.first_click.take().filter(|t| view.contains_target(t));
        if let Some(target) = self.pressed_row.as_ref()
            && !view.contains_target(target)
        {
            // A press has not selected anything yet. It cannot follow a rename
            // or leave an unrelated file armed for the next shortcut.
            let replaced = view
                .hits
                .iter()
                .any(|h| h.path == target.path && h.id != target.id && view.unique_path(h));
            self.lose_selection(ctx);
            self.replaced = replaced;
            self.pressed_row = None;
        } else if let Some(ref old) = self.selected_hit().cloned() {
            let continuous =
                self.more() || self.paging.base != 0 || view.batch.is_some_and(|b| b.more);
            let index = if continuous {
                view.hits
                    .iter()
                    .position(|h| h.path == old.path && h.id == old.id && view.unique_path(h))
            } else {
                self.page.follow(old, &view)
            };
            if let Some(index) = index {
                let focused = !self.settings && ctx.memory(|m| m.has_focus(draw::row_id(old)));
                let changed = view.hits.get(index).is_some_and(|new| new.path != old.path);
                let tab = ctx.input(|i| {
                    i.events.iter().find_map(|e| match e {
                        Event::Key {
                            key: Key::Tab,
                            pressed: true,
                            modifiers,
                            ..
                        } => Some(modifiers.shift),
                        _ => None,
                    })
                });
                // The original egui ID disappears on rename. Apply the user's
                // direction to the new slot once, before restoring row focus.
                let mut target = index;
                if changed
                    && focused
                    && let Some(reverse) = tab
                {
                    target = if reverse {
                        index.saturating_sub(1)
                    } else {
                        (index + 1).min(view.hits.len().saturating_sub(1))
                    };
                    ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
                }
                self.focus_row |= focused;
                self.selected = Some(target);
            } else {
                if view.batch.is_some_and(|b| b.more) {
                    restore_focus = ctx.memory(|m| m.has_focus(draw::row_id(old)));
                    self.locations.restore = Some(ClickTarget {
                        id: old.id.clone(),
                        path: old.path.clone(),
                    });
                }
                let replaced = self.page.unique_path(old)
                    && view
                        .hits
                        .iter()
                        .any(|h| h.path == old.path && h.id != old.id && view.unique_path(h));
                self.lose_selection(ctx);
                self.replaced = replaced;
            }
        }
        if let Some(wanted) = self.locations.restore.take() {
            if let Some(i) = view
                .hits
                .iter()
                .position(|h| wanted.matches(h) && view.unique_path(h))
            {
                self.selected = Some(i);
                self.focus_row |= restore_focus && ctx.memory(|m| m.focused().is_none());
            } else {
                self.lose_selection(ctx);
                if view
                    .hits
                    .iter()
                    .any(|h| h.path == wanted.path && h.id != wanted.id)
                {
                    self.replaced = true;
                } else if self.locations.info.scanning || view.batch.is_some_and(|b| b.more) {
                    self.locations.restore = Some(wanted);
                }
            }
        }
        self.paging = Default::default();
        if view.batch.is_some() {
            self.paging.begin(view.hits.len(), restore_focus);
            self.paging.anchor = anchor;
        }
        self.status = view.status.clone();
        self.page = view;
        self.busy = self.status.contains("Previous snapshot") || self.locations.info.scanning;
        self.pending_query = false;
        if self.paging.anchor.is_none() {
            self.ensure_visible();
        } else {
            self.restore_viewport();
        }
        self.resume_selection(ctx);
    }
    fn focused_row(&self, ctx: &Context) -> Option<usize> {
        let id = ctx.memory(|m| m.focused())?;
        self.page
            .hits
            .iter()
            .position(|hit| draw::row_id(hit) == id)
            .map(|i| i + self.paging.base)
    }

    // Resolve the press against the last *drawn* widgets before draining news.
    // egui's interaction snapshot accounts for clipping and overlapping layers.
    // https://docs.rs/egui/0.38.1/egui/struct.Context.html#method.read_response
    fn track_press(&mut self, ctx: &Context) -> bool {
        let (press, held, released, invoked) = ctx.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.events.iter().find_map(|e| match e {
                    Event::AccessKitActionRequest(r) if r.action == accesskit::Action::Click => {
                        Some(r.target_node)
                    }
                    _ => None,
                }),
            )
        });
        if press || invoked.is_some() {
            self.pressed_row = self
                .page
                .hits
                .iter()
                .find(|hit| {
                    let id = draw::row_id(hit);
                    invoked == Some(id.accesskit_id())
                        || press
                            && ctx
                                .read_response(id)
                                .is_some_and(|r| r.is_pointer_button_down_on())
                })
                .map(|hit| ClickTarget {
                    id: hit.id.clone(),
                    path: hit.path.clone(),
                });
        } else if !held && !released {
            self.pressed_row = None;
        }
        held
    }

    fn receive(&mut self, ctx: &Context) {
        let held = self.track_press(ctx);
        // Shift+Tab can give focus at the start of a pass, before any widget
        // draws. Resolve that focus against the old page before following a rename.
        if !self.pending_query
            && !self.focus_row
            && !self.settings
            && let Some(index) = self.focused_row(ctx)
            && self.selected != Some(index)
            && self
                .loaded(index)
                .is_some_and(|hit| self.page.unique_path(hit))
        {
            self.selected = Some(index);
            self.replaced = false;
            self.first_click = None;
        }
        // Settle focus on every pass, but keep the worker snapshot fixed for
        // the whole input batch. A reply to an edit cannot enable its suffix.
        if ctx.current_pass_index() != 0 {
            if !held {
                self.pressed_row = None;
            }
            return;
        }
        // Only defer purely visual moves. Never extend the first deadline.
        let (now, moving, over) = ctx.input(|i| {
            (
                i.time,
                i.pointer.delta() != Vec2::ZERO,
                i.pointer
                    .hover_pos()
                    .is_some_and(|pos| self.list_rect.contains(pos)),
            )
        });
        let mut staged = self.deferred.take();

        while let Ok(event) = self.client.rx.try_recv() {
            match event {
                News::Forgotten => {
                    self.forgetting = false;
                    self.q.clear();
                    self.location.clear();
                    self.folder_base = None;
                    self.paused = false;
                    self.root.clear();
                    self.selected = Some(0);
                    staged = None;
                    self.search();
                }
                News::Scope(path) => {
                    self.locations.intent = false;
                    self.locations.changing = false;
                    self.paused = false;
                    if self.forget_scope.take().is_some() {
                        self.focus_editor(Editor::Search);
                    }
                    // A failed scan can re-announce the same scope with no rows.
                    if self.root == path
                        && (self.selected.is_none() || self.selected_hit().is_some())
                    {
                        self.lose_selection(ctx);
                    } else {
                        self.selected = Some(0);
                    }
                    if !path.as_os_str().is_empty()
                        && !ctx.memory(|m| m.has_focus(Id::unique("scope")))
                    {
                        self.location = path.display().to_string();
                        self.folder_base = None;
                    } else if !path.as_os_str().is_empty() {
                        self.folder_base = Some(path.display().to_string());
                    }
                    self.root = path;
                    self.last_walk = None;
                    staged = None;
                    self.reset_page();
                    self.top = 0.;
                }
                News::Theme(mode) => self.theme(ctx, mode),
                News::Locations(data) => {
                    if self.forget_scope.is_some()
                        && (self.locations.info.profile != data.profile
                            || self.locations.info.recovery != data.recovery)
                    {
                        self.forget_scope = None;
                        self.focus_editor(Editor::Search);
                    }
                    if !data.fresh {
                        self.locations.intent = false;
                    }
                    self.locations.loaded = true;
                    self.locations.changing = false;
                    self.locations.info = *data;
                    if self.locations.info.count() == 0
                        && self.locations.info.saved
                        && self.root.as_os_str().is_empty()
                    {
                        self.locations.restore = None;
                    }
                    self.busy = self.locations.info.scanning;
                    if !self.busy && self.locations.info.count() == 0 {
                        self.pending_query = false;
                    }
                }
                News::Copy(id, s) => {
                    if self.client.current() != id || self.forgetting || self.locations.changing {
                        continue;
                    }
                    ctx.copy_text(s);
                    self.status = "Path copied".into();
                }
                News::Walked => self.last_walk = Some(std::time::SystemTime::now()),
                News::Scan(n) => {
                    self.scans = n;
                    self.busy = true;
                    self.status = "Scanning filenames…".into();
                }
                News::State(s) => {
                    if s.starts_with("Saved folder changed")
                        || s.starts_with("Unable to remove saved")
                    {
                        self.forgetting = false;
                    }
                    if s.starts_with("Stale or inaccessible") {
                        staged = None;
                        self.reset_page();
                        self.lose_selection(ctx);
                    }
                    self.busy = s.starts_with("Scanning") || self.locations.info.scanning;
                    self.status = s;
                }
                News::View(id, view) => {
                    if self.client.current() != id {
                        continue;
                    }
                    if view.batch.is_some_and(|b| b.continuation) {
                        if staged.is_none() {
                            self.integrate(ctx, view);
                        }
                        continue;
                    }
                    let defer = over && (moving || staged.is_some());
                    let until = staged.take().map_or(now + 0.12, |(limit, _)| limit);
                    if defer && now < until && !self.pending_query && self.page.visual_move(&view) {
                        staged = Some((until, view));
                    } else {
                        self.publish(ctx, view);
                    }
                }
            }
        }
        if let Some((until, page)) = staged {
            if over && now < until {
                self.deferred = Some((until, page));
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
            } else {
                self.publish(ctx, page);
            }
        }
        if !held {
            self.pressed_row = None;
        }
        use std::sync::mpsc::TryRecvError;
        let result = match self.picker.as_ref().map(Receiver::try_recv) {
            Some(Ok(choice)) => choice,
            Some(Err(TryRecvError::Disconnected)) => Err(()),
            None | Some(Err(TryRecvError::Empty)) => return,
        };
        self.picker = None;
        self.focus_editor(Editor::Search);
        match result {
            Ok(Some(path)) => match self.locations.pick.take() {
                Some(false) => self.configure(engine::Edit::Add(path)),
                Some(true) => self.configure(engine::Edit::Exclude(path)),
                None => self.choose(path),
            },
            Ok(None) => {}
            Err(()) => self.picker_failed(),
        }
        self.locations.pick = None;
    }
    // Publication runs before picker completion and shortcut dispatch. A
    // later editor request supersedes restoration of the previously focused
    // row, including restoration deferred until it scrolls back into view.
    fn focus_editor(&mut self, destination: Editor) {
        self.paging.goal = None;
        self.paging.restore_focus = false;
        self.focus_row = false;
        self.restore_row = false;
        self.focus = matches!(destination, Editor::Search);
        self.folder_focus = matches!(destination, Editor::Folder);
    }
    fn picker_failed(&mut self) {
        self.focus_editor(Editor::Search);
        self.status = "PICKER_UNAVAILABLE · Use Ctrl+L to enter a local folder path.".into();
    }
    fn show_picker(&mut self, ctx: &Context) {
        self.locations.intent = false;
        // No native owner lookup or picker from simulated keyboard traversal.
        if cfg!(test) {
            self.picker_failed();
            return;
        }
        let Some(owner) = windows::active_owner() else {
            self.picker_failed();
            return;
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let initial = self.root.clone();
        let wake = ctx.clone();
        let task = std::thread::Builder::new().spawn(move || {
            let _ = tx.send(windows::picker(owner, &initial));
            wake.request_repaint();
        });
        if task.is_ok() {
            self.picker = Some(rx);
        } else {
            self.picker_failed();
        }
    }
    fn keys(&mut self, ctx: &Context) {
        if self.locations.open {
            ctx.input_mut(|i|i.events.retain(|e|!matches!(e,Event::AccessKitActionRequest(a) if matches!(a.action,accesskit::Action::SetValue|accesskit::Action::ReplaceSelectedText))));
            return;
        }
        if self.shortcut_input(ctx) {
            return;
        }
        if self.forget_scope.is_some() {
            ctx.input_mut(|i|i.events.retain(|e|!matches!(e,Event::AccessKitActionRequest(a) if matches!(a.action,accesskit::Action::SetValue|accesskit::Action::ReplaceSelectedText))));
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.forget_scope = None;
                self.focus_editor(Editor::Search);
                ctx.request_discard("Cancel forgetting");
            }
            return;
        }
        let editing_folder = self.folder_base.is_some();
        let focused = ctx.memory(|m| m.focused());
        let search = Id::unique("search");
        let editing = self.focus || focused == Some(search);
        let row = self.focus_row || self.focused_row(ctx).is_some();

        let mut cancel_direction = false;
        ctx.input_mut(|input| {
            input.events.retain(|event| {
                let Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                else {
                    return true;
                };
                let ctrl = modifiers.matches_logically(Modifiers::CTRL);
                match key {
                    Key::K if ctrl && self.picker.is_none() && !self.forgetting => {
                        self.locations.intent = false;
                        self.settings = false;
                        self.locations.open = true;
                    }
                    Key::F if ctrl => {
                        self.settings = false;
                        self.focus_editor(Editor::Search);
                    }
                    Key::L if ctrl => {
                        self.settings = false;
                        self.locations.intent = false;
                        self.focus_editor(Editor::Folder);
                    }
                    Key::F5 if !self.settings && modifiers.is_none() => {
                        self.action(Action::Refresh)
                    }
                    Key::Escape if modifiers.is_none() => {
                        if self.settings {
                            self.settings = false;
                        } else if !editing_folder {
                            self.q.clear();
                            self.search();
                        }
                        self.focus_editor(Editor::Search);
                    }
                    Key::C if modifiers.matches_logically(Modifiers::CTRL | Modifiers::SHIFT) => {
                        self.open(true)
                    }
                    _ if self.settings || !modifiers.is_none() => return true,
                    // Leave folder submission and other widget activation to egui.
                    Key::Enter if row || editing || focused.is_none() => self.open(false),
                    Key::Enter if focused == Some(Id::unique("Show in Explorer")) => {
                        self.open(false)
                    }
                    Key::Enter if focused == Some(Id::unique("Copy path")) => self.open(true),
                    Key::ArrowDown | Key::ArrowUp | Key::PageDown | Key::PageUp => {
                        // egui schedules directional focus before the UI runs.
                        // Cancel even during a pending search so it cannot later
                        // land on a newly published row or an unrelated button.
                        cancel_direction = true;
                        if !self.pending_query && !self.page.hits.is_empty() {
                            self.navigate(*key);
                        }
                    }
                    _ => return true,
                }
                false
            })
        });
        if cancel_direction {
            ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
            if self.focus_row
                && let Some(hit) = self.selected_hit()
            {
                ctx.memory_mut(|m| m.request_focus(draw::row_id(hit)));
            }
        }
    }
    fn navigate(&mut self, key: Key) {
        self.paging.anchor = None;
        self.locations.restore = None;
        let last = self.known().saturating_sub(1);
        let step = if matches!(key, Key::PageDown | Key::PageUp) {
            (self.visible / ROW).floor().max(1.) as usize
        } else {
            1
        };
        let current = self.paging.goal.or(self.selected);
        let mut next = if matches!(key, Key::ArrowDown | Key::PageDown) {
            current.map_or(0, |i| i.saturating_add(step))
        } else {
            current.map_or(last, |i| i.saturating_sub(step))
        };
        if !self.more() {
            next = next.min(last);
        }
        if self.loaded(next).is_some() {
            self.select_rank(next)
        } else {
            self.paging.goal = Some(next);
            self.show_details = false;
        }
    }
}

//
