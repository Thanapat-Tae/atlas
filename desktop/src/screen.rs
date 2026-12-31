//! Native window layout. No file system access on the paint path.
use super::*;
use draw::{accessible, box_shape, button, symbol, text};
const GAP: f32 = 16.;
const HEADER: f32 = 44.;
fn gutter(w: f32) -> f32 {
    if w >= 920. { 24. } else { 16. }
}
fn divider(ui: &Ui, r: Rect, p: Palette) {
    ui.painter()
        .line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1., p.line));
}
fn focus(ui: &Ui, r: Rect, p: Palette) {
    ui.painter()
        .rect_stroke(r, 10., Stroke::new(2., p.focus), StrokeKind::Inside);
}
impl App {
    fn multi_forget(&self) -> bool {
        let p = &self.locations.info.profile;
        self.locations.info.session.len() > 1
            || p.locations.len() + usize::from(p.specific.is_some()) > 1
            || !p.excluded.is_empty()
            || p.locations.iter().any(|g| g.drive())
    }
    pub(super) fn top_bar(&mut self, ui: &mut Ui, p: Palette, w: f32) {
        let ctx = ui.ctx().clone();
        // TextEdit uses Visuals::weak_text_color even for a colored RichText hint.
        ui.visuals_mut().weak_text_color = Some(p.muted);
        let x = gutter(w);
        ui.painter().image(
            self.mark.id(),
            rect(x, 17., 28., 28.),
            Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
            Color32::WHITE,
        );
        text(ui, pos2(x + 36., 31.), "Atlas", 23., p.ink);
        ui.painter()
            .vline(x + 106., 20. ..=44., Stroke::new(1., p.line));
        let width = (w - 2. * x - 424.).clamp(146., 400.);

        let path = self.root.as_path();
        let info = &self.locations.info;
        let mode = info.profile.mode;
        let count = info.count();
        let group = if width < 250. {
            // Leave room for the count even at minimum width.
            let title = if mode == atlas::locations::Mode::Custom {
                "Custom"
            } else {
                mode.name()
            };
            format!("{title} · {count}")
        } else {
            let unit = match (mode, count) {
                (atlas::locations::Mode::Pc, 1) => "drive",
                (atlas::locations::Mode::Pc, _) => "drives",
                (_, 1) => "folder",
                _ => "folders",
            };
            format!("{} · {count} {unit}", mode.name())
        };
        let session_label = format!("This session · {count}");
        let label = if !info.session.is_empty() {
            session_label.as_str()
        } else if info.fresh && !info.catalog.common.is_empty() {
            "Common folders"
        } else if info.saved && info.profile.mode != atlas::locations::Mode::Specific {
            group.as_str()
        } else if path.as_os_str().is_empty() {
            if self.location.is_empty() {
                "Local folder path"
            } else {
                "No active folder"
            }
        } else if !self.failed() {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or_else(|| path.to_str().unwrap_or("Local folder"))
        } else {
            path.to_str().unwrap_or("Local folder")
        };
        let name = draw::shortened(ui, label, 15., width - 48.);
        let compact = ui
            .painter()
            .layout_no_wrap(name.clone(), FontId::proportional(15.), p.ink);
        let editing = self.folder_focus || ctx.memory(|m| m.has_focus(Id::unique("scope")));
        let dir = rect(
            x + 120.,
            12.,
            if editing {
                width
            } else {
                compact.size().x + 48.
            },
            40.,
        );
        let edit = rect(dir.left() + 36., 16., dir.width() - 48., 32.);
        if editing && self.folder_base.is_none() {
            self.folder_base = Some(self.location.clone());
        }
        let folder = ui.place(
            edit,
            TextEdit::singleline(&mut self.location)
                .id(Id::unique("scope"))
                .font(FontId::proportional(15.))
                .text_color(if self.forget_scope.is_some() || self.locations.open {
                    Color32::TRANSPARENT
                } else {
                    p.ink
                })
                .desired_width(edit.width())
                .char_limit(32767)
                .frame(Frame::NONE)
                .align(Align2::LEFT_CENTER)
                .min_size(edit.size())
                .hint_text(RichText::new("Local folder path").color(p.muted)),
        );
        ctx.accesskit_node_builder(folder.id, |n| n.set_label("Local folder path"));
        if self.folder_focus {
            folder.request_focus();
            self.folder_focus = false;
            if let Some(mut state) = TextEdit::load_state(&ctx, folder.id) {
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(self.location.chars().count()),
                    )));
                state.store(&ctx, folder.id);
            }
        }
        let change_x = dir.right() + 4.;
        if folder.has_focus() {
            self.folder_base
                .get_or_insert_with(|| self.location.clone());
            self.restore_row = false;
            focus(ui, dir, p);
        } else {
            ui.painter().rect_filled(dir, 6., p.bg);
            ui.painter().text(
                edit.left_center(),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(15.),
                if self.location.is_empty() {
                    p.muted
                } else {
                    p.ink
                },
            );
        }
        symbol(ui, dir.left_center() + vec2(16., 0.), "Folder", p.muted, 1.);
        if button(ui, rect(change_x, 14., 80., 36.), "Choose folder", p, false)
            && self.picker.is_none()
        {
            self.show_picker(&ctx);
        }
        if button(ui, rect(w - x - 212., 14., 100., 36.), "Rescan", p, false) {
            self.action(Action::Refresh);
        }
        if button(ui, rect(w - x - 108., 14., 108., 36.), "Settings", p, false) {
            self.settings = !self.settings;
        }
        let search = rect(x, 64., w - x * 2., 60.);
        box_shape(ui, search, p.panel, p.edge);
        symbol(
            ui,
            search.left_center() + vec2(32., 0.),
            "Search",
            p.focus,
            1.22,
        );
        let result = if self.pending_query {
            "Searching…"
        } else if self.busy && self.page.hits.is_empty() {
            "Scanning…"
        } else {
            self.page.status.split("   ·   ").next().unwrap_or_default()
        };
        let mut count = result.to_owned();
        if let Some(shown) = self
            .page
            .status
            .split("   ·   ")
            .nth(1)
            .filter(|s| s.starts_with("Showing"))
            && !self.busy
            && !self.pending_query
        {
            count.push_str(" · ");
            count.push_str(shown);
        }
        let reserve = if count.contains("Showing") {
            252.
        } else {
            136.
        };
        let end = search.right() - 64.;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(rect(end - reserve, 74., reserve - 16., 40.))
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                ui.add(Label::new(RichText::new(count).size(14.).color(p.muted)).selectable(false));
            },
        );
        ui.painter()
            .vline(end, 82. ..=106., Stroke::new(1., p.line));
        let search_area = rect(x + 56., 72., end - reserve - x - 64., 44.);
        // TextEdit can report a change for Backspace in an empty field.
        // Compare the bounded query so a no-op cannot discard a later command.
        // Give the editor focus before it consumes the very first frame's
        // input. Selecting after a real edit would replace it on the next key.
        if self.focus
            && self.q.is_empty()
            && !self.folder_focus
            && self.folder_base.is_none()
            && !self.locations.open
            && !self.settings
            && self.forget_scope.is_none()
        {
            ctx.memory_mut(|m| m.request_focus(Id::unique("search")));
        }
        let old_query = self.q.clone();
        let query = ui.place(
            search_area,
            TextEdit::singleline(&mut self.q)
                .return_key(None)
                .id(Id::unique("search"))
                .font(FontId::proportional(21.))
                .text_color(p.ink)
                .char_limit(1025)
                .desired_width(search_area.width())
                .frame(Frame::NONE)
                .align(Align2::LEFT_CENTER)
                .min_size(search_area.size())
                .hint_text(
                    RichText::new(
                        if self.locations.info.fresh
                            && !self.locations.info.catalog.common.is_empty()
                            && w >= 800.
                        {
                            "Type to search common folders"
                        } else if w >= 920. {
                            "Search file and folder names"
                        } else {
                            "Try contract acme"
                        },
                    )
                    .size(18.)
                    .color(p.muted),
                ),
        );
        ctx.accesskit_node_builder(query.id, |n| n.set_label("Search filenames"));
        if self.focus {
            query.request_focus();
            self.focus = false;
            if !query.changed()
                && let Some(mut state) = TextEdit::load_state(&ctx, query.id)
            {
                let range = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(self.q.chars().count()),
                );
                state.cursor.set_char_range(Some(range));
                state.store(&ctx, query.id);
            }
        }
        if query.has_focus() {
            self.restore_row = false;
            focus(ui, search, p);
        }
        if query.changed() && self.q != old_query {
            self.locations.intent = (!self.locations.loaded || self.locations.info.fresh)
                && !self.locations.changing
                && !self.q.trim().is_empty();
            self.search();
        }

        if button(ui, rect(end + 8., 74., 44., 40.), "Clear", p, false) {
            self.q.clear();
            self.focus = true;
            self.search();
        }
        if !folder.has_focus()
            && let Some(original) = self.folder_base.take()
        {
            let name = self.location.trim().trim_matches('"');
            if folder.lost_focus() && ctx.input(|i| i.key_pressed(Key::Enter)) && !name.is_empty() {
                self.choose(PathBuf::from(name));
            } else {
                self.location = original;
            }
            ctx.request_discard("Finish folder edit");
        }
        if self.locations.intent
            && self.common_start()
            && !self.paused
            && self.folder_base.is_none()
        {
            if self.client.send(Action::StartSession) {
                self.locations.intent = false;
            } else {
                ctx.request_repaint();
            }
        }
    }

    fn failed(&self) -> bool {
        [
            "CACHE",
            "Invalid path",
            "offline",
            "unavailable",
            "PICKER_UNAVAILABLE",
            "Stale",
            "Unable",
            "Could not",
        ]
        .iter()
        .any(|s| self.status.contains(s))
    }
    pub(super) fn results(&mut self, ui: &mut Ui, r: Rect, p: Palette) {
        self.list_rect = r;
        if self.page.hits.is_empty()
            && self.root.as_os_str().is_empty()
            && !self.busy
            && !self.pending_query
            && !self.failed()
        {
            self.show_start(ui, r, p);
            return;
        }
        if self.page.hits.is_empty() {
            let empty = self.root.as_os_str().is_empty();
            let (image, hint, help) = if self.pending_query || self.busy {
                ("Search", self.status.as_str(), "")
            } else if self.failed() {
                (
                    "Error",
                    self.status.as_str(),
                    "Press Ctrl+L to edit the folder path.",
                )
            } else if self.paused {
                (
                    "Search",
                    "Paused. Resume updates in Settings to check for files.",
                    "",
                )
            } else if self.page.status.contains("Partial") {
                (
                    "Search",
                    "Search incomplete. Check folder access and rescan.",
                    "",
                )
            } else if self.page.message.starts_with("No matches.") {
                (
                    "Search",
                    "No matches.",
                    "Try part of a file or folder name, or filter by extension with ext:docx.",
                )
            } else if !self.page.message.is_empty() {
                ("Search", self.page.message.as_str(), "")
            } else if empty {
                (
                    "Folder",
                    "Choose a local folder to begin",
                    "Search file and folder names on this device. Press Ctrl+L to enter a path.",
                )
            } else {
                ("Search", "Search file and folder names", "")
            };
            let y = r.center().y;
            let color = if image == "Error" { p.error } else { p.focus };
            ui.painter()
                .circle_filled(pos2(r.center().x, y - 60.), 30., p.selected);
            symbol(ui, pos2(r.center().x, y - 60.), image, color, 1.65);
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(r.shrink2(vec2(20., 1.)))
                    .layout(Layout::top_down(Align::Center)),
                |ui| {
                    ui.add_space((r.height() / 2. - 20.).max(0.));
                    ui.add(
                        Label::new(RichText::new(hint).size(18.).color(p.ink))
                            .wrap()
                            .selectable(false),
                    );
                    if !help.is_empty() {
                        ui.add_space(4.);
                        ui.label(RichText::new(help).size(14.).color(p.muted));
                    }
                },
            );
            if !help.is_empty()
                && image != "Search"
                && button(
                    ui,
                    rect(r.center().x - 86., y + 46., 172., 40.),
                    "Choose folder",
                    p,
                    true,
                )
                && self.picker.is_none()
            {
                self.show_picker(ui.ctx());
            }
            return;
        }
        // A click elsewhere also breaks the pair. egui counts pointer clicks
        // by time and position, even when a different file now occupies a row.
        // https://docs.rs/egui/0.38.1/egui/struct.PointerState.html#method.any_click
        let previous = if ui.input(|i| i.pointer.any_click()) {
            self.first_click.take()
        } else {
            None
        };
        let mut open = false;
        let query = atlas::Query::parse(&self.q).ok();
        ui.scope_builder(UiBuilder::new().max_rect(r.shrink(5.)), |ui| {
            if self.pending_query {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.y = 0.;
            let mut area = ScrollArea::vertical()
                .id_salt("files")
                .auto_shrink([false, false]);
            if let Some(y) = self.scroll.take() {
                if std::mem::take(&mut self.paging.reset_motion) {
                    // A short first delivery can leave an elastic overscroll
                    // velocity in egui. Setting only the offset preserves it.
                    let id = ui.make_persistent_id(egui::IdSalt::new("files"));
                    egui::scroll_area::State::default().store(ui.ctx(), id);
                }
                area = area.vertical_scroll_offset(y);
            }
            let mut range = 0..0;
            let out = area.show_rows(ui, ROW, self.known(), |ui, visible| {
                range = visible.clone();
                for i in visible {
                    let Some(hit) = i
                        .checked_sub(self.paging.base)
                        .and_then(|n| self.page.hits.get(n))
                    else {
                        ui.allocate_space(vec2(ui.available_width(), ROW));
                        continue;
                    };
                    let scope = if self.locations.info.count() > 1 {
                        std::path::Path::new("")
                    } else {
                        &self.root
                    };
                    // Choose the outermost containing grant, as the worker's
                    // plan does when collapsing overlapping locations.
                    let grant = if self.locations.info.count() > 1 {
                        self.locations
                            .info
                            .session
                            .iter()
                            .chain(self.locations.info.profile.selected())
                            .map(|g| g.path.as_path())
                            .filter(|root| hit.path.starts_with(root))
                            .min_by_key(|p| p.components().count())
                    } else {
                        Some(self.root.as_path()).filter(|p| !p.as_os_str().is_empty())
                    };
                    let matched = query
                        .as_ref()
                        .zip(grant)
                        .map(|(q, root)| q.matched_folders(&hit.path, root).join("  /  "))
                        .unwrap_or_default();
                    let response = draw::row(
                        ui,
                        hit,
                        &self.page.hits,
                        scope,
                        !self.pending_query && Some(i) == self.selected,
                        &matched,
                        p,
                    );
                    if self.pending_query {
                        continue;
                    }
                    if self.focus_row && Some(i) == self.selected {
                        response.request_focus();
                        self.focus_row = false;
                    }
                    if response.clicked() {
                        self.paging.goal = None;
                        self.paging.anchor = None;
                        self.paging.pin = None;
                        self.locations.restore = None;
                    }
                    if response.has_focus() && !self.focus_row {
                        self.restore_row = true;
                        // Forward Tab transfers focus while widgets are registered.
                        // Repaint the earlier row and AccessKit selection together.
                        if self.selected != Some(i) && self.page.unique_path(hit) {
                            self.selected = Some(i);
                            self.replaced = false;
                            self.first_click = None;
                            ui.ctx().request_discard("Result focus changed selection");
                        }
                    }
                    // https://docs.rs/egui/0.38.1/egui/struct.Response.html#method.double_clicked_by
                    if response.clicked_by(PointerButton::Primary) && self.page.unique_path(hit) {
                        if response.double_clicked_by(PointerButton::Primary) {
                            open = previous.as_ref().is_some_and(|t| t.matches(hit));
                        } else {
                            self.first_click = Some(ClickTarget {
                                id: hit.id.clone(),
                                path: hit.path.clone(),
                            });
                        }
                    }
                    let enter = ui.input(|s| s.key_pressed(Key::Enter));
                    if response.clicked() && (!enter || self.selected.is_some()) {
                        self.selected = Some(i);
                        self.replaced = false;
                        self.restore_row = true;
                        response.request_focus();
                    }
                }
            });
            self.visible = out.inner_rect.height();
            self.top = out.state.clamped_offset().y;
            self.prefetch(ui.ctx(), range);
        });
        if open {
            self.open(false);
        }
    }

    fn details(&self, ui: &mut Ui, r: Rect, p: Palette) {
        let Some(hit) = self.selected_hit() else {
            return;
        };
        box_shape(ui, r, p.panel, p.line);
        let head = r.with_max_y(r.top() + HEADER);
        divider(ui, head, p);
        let x = r.left() + 24.;
        text(ui, pos2(x, head.center().y), "File details", 16., p.ink);
        let body = rect(
            x,
            head.bottom() + 8.,
            r.width() - 48.,
            r.height()
                - HEADER
                - 20.
                - if ui.max_rect().width() >= 920. && ui.max_rect().height() >= 540. {
                    132.
                } else {
                    0.
                },
        );
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical()
                .id_salt(("metadata", &hit.path))
                .show(ui, |ui| {
                    ui.set_width(body.width() - 8.);
                    ui.add_space(6.);
                    if r.height() >= 470. {
                        let (_, glyph) = ui.allocate_space(vec2(40., 46.));
                        draw::icon(ui, glyph, &hit.path, p);
                        ui.add_space(8.);
                    }
                    ui.add(
                        Label::new(RichText::new(&hit.name).size(19.).strong().color(p.ink)).wrap(),
                    );
                    ui.label(
                        RichText::new(draw::file_type(&hit.path).1)
                            .size(14.)
                            .color(p.muted),
                    );
                    ui.add_space(12.);
                    let (_, line) = ui.allocate_space(vec2(ui.available_width(), 1.));
                    divider(ui, line, p);
                    ui.add_space(12.);
                    let location = if self.compact_paths && self.locations.info.count() <= 1 {
                        hit.path
                            .parent()
                            .unwrap_or(&self.root)
                            .strip_prefix(self.root.parent().unwrap_or(&self.root))
                            .unwrap_or(&self.root)
                            .display()
                            .to_string()
                            .replace('\\', "  /  ")
                    } else {
                        hit.path.display().to_string()
                    };
                    ui.label(
                        RichText::new(if self.compact_paths && self.locations.info.count() <= 1 {
                            "Location"
                        } else {
                            "Full path"
                        })
                        .color(p.muted)
                        .size(13.),
                    );
                    ui.add(Label::new(RichText::new(location).size(15.).color(p.ink)).wrap());
                    ui.add_space(12.);
                    let size = if hit.size >= 1048576 {
                        format!("{:.1} MiB", hit.size as f64 / 1048576.)
                    } else if hit.size >= 1024 {
                        format!("{} KB", hit.size.div_ceil(1024))
                    } else {
                        format!("{} bytes", hit.size)
                    };
                    let modified = draw::timestamp(hit.modified, true);
                    let show_utc = modified.ends_with(" local");
                    for (key, value) in [("Size", size), ("Modified", modified)] {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(key).color(p.muted).size(13.));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(value).size(13.).color(p.ink));
                            });
                        });
                        ui.add_space(4.);
                    }
                    if show_utc {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(draw::utc(hit.modified))
                                    .size(13.)
                                    .color(p.muted),
                            );
                        });
                    }
                });
        });
    }
    fn footer(&self, ui: &mut Ui, r: Rect, p: Palette) {
        let y = r.center().y;
        let extra = self
            .page
            .status
            .split("   ·   ")
            .skip(1)
            .filter(|s| !s.starts_with("Showing"))
            .collect::<Vec<_>>()
            .join(" · ");
        let normal = self.status == self.page.status && !self.status.is_empty();
        let error = &self.locations.info.error;
        let label = if error.starts_with("Index not saved") && normal {
            error.clone()
        } else if error.contains(" refused.") && !self.locations.changing {
            if self.page.indexed > 0 && !self.pending_query {
                format!("{error} Other locations remain searchable.")
            } else {
                error.clone()
            }
        } else if self.status.is_empty() && !self.page.message.is_empty() {
            "Check your search or folder".into()
        } else if normal {
            let state = if self.paused {
                "Paused"
            } else if extra.contains("Partial") {
                "Incomplete"
            } else {
                "Up to date"
            };
            let suffix = if extra.is_empty() {
                String::new()
            } else {
                format!("   ·   {extra}")
            };
            format!(
                "{state}    ·    {} files indexed{suffix}",
                self.page.indexed
            )
        } else if self.status.starts_with("Choose a local") {
            "File and folder names".into()
        } else if self.status.starts_with("Folder unavailable.") {
            "Folder unavailable".into()
        } else {
            self.status.clone()
        };
        let ink = if self.failed() || error.contains(" refused.") {
            p.error
        } else {
            p.muted
        };
        ui.painter().circle_filled(
            pos2(r.left() + 8., y),
            4.,
            if normal && !self.paused && extra.is_empty() {
                p.ready
            } else {
                ink
            },
        );
        let keys = r.width() > 1190. && label.len() < 54 && self.selected_hit().is_some();
        let status = rect(
            r.left() + 24.,
            r.top(),
            r.width() - 28. - if keys { 540. } else { 0. },
            r.height(),
        );
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(status)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.add(
                    Label::new(RichText::new(label).size(13.).color(ink))
                        .wrap()
                        .selectable(false),
                );
            },
        );
        if keys {
            let mut x = r.right() - 540.;
            for (shortcut, label) in [
                ("Ctrl L", "Change folder"),
                ("Enter", "Reveal"),
                ("Ctrl Shift C", "Copy path"),
            ] {
                for key in shortcut.split_whitespace() {
                    let size = if key.len() == 1 { 24. } else { 44. };
                    let keycap = rect(x, y - 11., size, 22.);
                    ui.painter().rect(
                        keycap,
                        4.,
                        p.panel,
                        Stroke::new(1., p.line),
                        StrokeKind::Inside,
                    );
                    ui.painter().text(
                        keycap.center(),
                        Align2::CENTER_CENTER,
                        key,
                        FontId::proportional(12.),
                        p.muted,
                    );
                    x += size + 4.;
                }
                text(ui, pos2(x + 4., y), label, 13., p.muted);
                x += if label == "Change folder" { 128. } else { 88. };
            }
        }
    }
    pub(super) fn screen(&mut self, ui: &mut Ui, p: Palette) {
        if self.forget_scope.is_some() || self.locations.open {
            ui.disable();
        }
        let w = ui.max_rect().width();
        let h = ui.max_rect().height();
        let x = gutter(w);
        self.top_bar(ui, p, w);
        let narrow = w < 920. || h < 540.;
        if !narrow && ui.memory(|m| m.has_focus(Id::unique("Details"))) {
            self.focus_row = true;
        }
        if !narrow {
            self.show_details = false;
        }
        let active = self.selected_hit().is_some();
        let rows = !self.page.hits.is_empty();
        let side = !narrow && rows;
        let pane = if side {
            (w * 0.30).clamp(324., 384.)
        } else {
            0.
        };
        let bottom = h - if narrow && (active || self.pending_query && rows) {
            100.
        } else if self.selected.is_none() && !side {
            96.
        } else {
            60.
        };
        let mut list_top = 140.;
        let temporary = &self.locations.info.session;
        if !temporary.is_empty() {
            let names = temporary
                .iter()
                .map(|g| g.origin.as_str())
                .collect::<Vec<_>>()
                .join("  ·  ");
            accessible(
                ui,
                rect(x + 4., 126., w - 2. * x - 8., 30.),
                &names,
                p.muted,
                14.,
            );
            list_top = 160.;
        }
        let list = rect(
            x,
            list_top,
            w - x * 2. - if side { pane + GAP } else { 0. },
            bottom - list_top,
        );
        let right = rect(list.right() + GAP, list.top(), pane, list.height());
        if narrow && self.show_details && active {
            self.details(ui, list, p);
        } else {
            box_shape(ui, list, p.panel, p.line);
            let mut content = list;
            if rows {
                let header_height = if list.height() < HEADER + 10. + ROW * 3. {
                    24.
                } else {
                    HEADER
                };
                let header = list.with_max_y(list.top() + header_height);
                divider(ui, header, p);
                text(
                    ui,
                    header.left_center() + vec2(65., 0.),
                    "Name",
                    14.,
                    p.muted,
                );
                if w >= 1060. {
                    text(
                        ui,
                        header.right_center() - vec2(141., 0.),
                        "Modified",
                        14.,
                        p.muted,
                    );
                }
                content.min.y += header_height;
            }
            self.results(ui, content, p);
        }
        if self.selected.is_none() {
            let message = if side {
                box_shape(ui, right, p.panel, p.line);
                right.shrink(24.)
            } else {
                rect(x, h - 76., w - 2. * x, 36.)
            };
            accessible(ui, message, self.loss_message(), p.ink, 15.);
        } else if side {
            if active {
                self.details(ui, right, p);
            } else {
                box_shape(ui, right, p.panel, p.line);
                accessible(ui, right.shrink(24.), "Updating results…", p.muted, 15.);
            }
        }
        if active {
            let (reveal, copy) = if narrow {
                let y = h - 92.;
                if button(
                    ui,
                    rect(x, y, 112., 40.),
                    if self.show_details {
                        "Results"
                    } else {
                        "Details"
                    },
                    p,
                    false,
                ) {
                    self.show_details = !self.show_details;
                    ui.ctx().request_discard("Switch details view");
                }
                (
                    rect(w - x - 324., y, 172., 40.),
                    rect(w - x - 140., y, 140., 40.),
                )
            } else {
                (
                    rect(
                        right.left() + 24.,
                        right.bottom() - 124.,
                        right.width() - 48.,
                        44.,
                    ),
                    rect(
                        right.left() + 24.,
                        right.bottom() - 68.,
                        right.width() - 48.,
                        44.,
                    ),
                )
            };
            if button(ui, reveal, "Show in Explorer", p, true) {
                self.open(false);
            }
            if button(ui, copy, "Copy path", p, false) {
                self.open(true);
            }
        }
        let height = if narrow { 44. } else { 60. };
        let mut width = w - 2. * x - 128.;
        if !self.pending_query
            && (self.more()
                || self.known() > atlas::locations::BATCH
                || self.paging.failed.is_some())
        {
            width -= 132.;
            let r = rect(x + width, h - height / 2. - 16., 124., 32.);
            let next = self.paging.base + self.page.hits.len();
            let retry = self.paging.failed;
            let target = retry.unwrap_or(next);
            let label = if retry.is_some() {
                "Retry"
            } else if self.paging.waiting.is_some() {
                "Loading…"
            } else if self.more() || next < self.known() {
                "Load more"
            } else {
                "End of results"
            };
            if ui.put(r, Button::new(label)).clicked() {
                self.ask(ui.ctx(), target);
            }
        }
        self.footer(ui, rect(x, h - height, width, height), p);
        if ui
            .put(
                rect(w - x - 118., h - height / 2. - 16., 118., 32.),
                // Keep the Copy ↔ folder Tab wrap. The same command is a tab
                // stop in Settings and available directly via Ctrl+K.
                Button::new("Locations").sense(egui::Sense::CLICK),
            )
            .on_hover_text("Search locations · Ctrl+K")
            .clicked()
            && !self.forgetting
            && self.picker.is_none()
        {
            self.settings = false;
            self.locations.open = true;
        }
    }
    fn confirm_forget(&mut self, ctx: &Context, p: Palette, scope: PathBuf) {
        // https://docs.rs/egui/0.38.1/egui/struct.Modal.html
        let mut confirm = false;
        let mut cancel = false;
        Modal::new(Id::unique("forget confirmation"))
            .frame(Frame::window(&ctx.global_style()).fill(p.panel).stroke(Stroke::new(1.,p.edge)).inner_margin(22.))
            .show(ctx,|ui|{
                ui.set_width(388.);
                ui.visuals_mut().override_text_color=Some(p.ink);
                ui.heading(if self.locations.info.recovery{"Reset saved locations?"}else if self.multi_forget(){"Forget locations and index?"}else{"Forget folder and index?"});
                ui.add_space(8.);
                ScrollArea::vertical().max_height(100.).show(ui, |ui|{
                    if self.locations.info.recovery{
                       ui.label("Atlas could not verify the saved records. Reset starts with no active locations.");
                    }else if !self.locations.info.session.is_empty(){
                        ui.label("End this session search and require a location choice next time.");
                        if !self.locations.info.profile.excluded.is_empty(){ui.label("This also removes saved exclusions.");}
                    }else if self.locations.info.saved{
                       ui.label("All saved locations, exclusions and the filename index will be removed.");
                       for v in self.locations.info.profile.locations.iter().chain(self.locations.info.profile.specific.iter()){ui.label(v.path.display().to_string());}
                    }else{ui.add(Label::new(RichText::new(scope.display().to_string()).color(p.focus)).wrap());}
                });
                ui.add_space(8.);
                if self.locations.info.recovery{
                    ui.label("Settings and index records will be renamed to retained-* in AtlasAlpha-v1. Private paths may remain. Originals, appearance and shortcut stay.");
                }else{
                    ui.label("Atlas will remove its saved filename index. Your original files will stay on disk.");
                }
                ui.add_space(16.);
                ui.horizontal(|ui|{
                    let keep=ui.add_sized([164.,38.],Button::new("Cancel"));
                    if std::mem::take(&mut self.cancel_focus) {
                        keep.request_focus();
                        ctx.request_discard("Default to Cancel");
                    }
                    cancel=keep.clicked();
                    confirm=ui.add_sized([208.,38.],Button::new(RichText::new(if self.locations.info.recovery{"Reset locations"}else if self.multi_forget(){"Forget all locations"}else{"Forget this folder"}).color(p.error))).clicked();
                });
            });
        if cancel || confirm || scope != self.root {
            self.forget_scope = None;
            self.focus = true;
            if confirm && !cancel && scope == self.root {
                self.forgetting = self.client.send(Action::Forget(scope));
                if !self.forgetting {
                    self.status = "Busy · Retry this action".into();
                } else {
                    self.status = if self.locations.info.recovery {
                        "Resetting saved locations…"
                    } else {
                        "Removing saved index…"
                    }
                    .into();
                }
            }
            ctx.request_discard("Return from confirmation");
        }
    }

    pub(super) fn settings(&mut self, ctx: &Context, p: Palette) {
        if let Some(scope) = self.forget_scope.clone() {
            self.confirm_forget(ctx, p, scope);
            return;
        }
        if !self.settings {
            return;
        }
        let panel = Frame::window(&ctx.global_style())
            .fill(p.panel)
            .stroke(Stroke::new(1., p.line))
            .inner_margin(16.)
            .corner_radius(12.);
        Window::new("Settings")
            .frame(panel)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            // https://docs.rs/egui/0.38.1/egui/containers/struct.Window.html#method.vscroll
            .default_width(320.)
            .vscroll(true)
            .max_height((ctx.content_rect().height() - 92.).max(240.))
            .anchor(Align2::RIGHT_TOP, [-20., 56.])
            .show(ctx, |ui| {
                ui.set_width(320.);
                ui.spacing_mut().button_padding = vec2(12., 6.);
                ui.spacing_mut().item_spacing = vec2(10., 6.);
                let v = ui.visuals_mut();
                v.override_text_color = Some(p.ink);
                v.selection.bg_fill = p.selected;
                v.selection.stroke = Stroke::new(1., p.focus);
                v.widgets.noninteractive.bg_stroke = Stroke::new(1., p.line);
                for state in [
                    &mut v.widgets.inactive,
                    &mut v.widgets.hovered,
                    &mut v.widgets.active,
                ] {
                    state.weak_bg_fill = p.bg;
                    state.fg_stroke = Stroke::new(1., p.ink);
                    state.corner_radius = CornerRadius::same(7);
                }
                v.widgets.hovered.bg_stroke = Stroke::new(2., p.focus);
                v.widgets.hovered.weak_bg_fill = p.selected;
                v.widgets.active.bg_stroke = Stroke::new(2., p.focus);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Settings").size(19.).color(p.ink));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button(RichText::new("Done").color(p.focus)).clicked() {
                            self.settings = false;
                            self.focus = true;
                        }
                    });
                });
                ui.separator();
                if self.shortcut.panel {
                    self.shortcut.controls(ui);
                    return;
                }
                if self.availability.panel {
                    self.availability.controls(ui, &mut self.shortcut.backend);
                    return;
                }
                ui.label(RichText::new("Appearance").color(p.muted).size(14.));
                ui.horizontal(|ui| {
                    for (n, label) in [(0, "System"), (1, "Light"), (2, "Dark")] {
                        if ui
                            .add_sized([100., 32.], Button::new(label).selected(self.mode == n))
                            .clicked()
                        {
                            self.theme(ctx, n);
                            self.action(Action::Preference(n));
                            self.settings = false;
                            self.focus_row = self.restore_row;
                            self.focus = !self.restore_row;
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_sized([155., 32.], Button::new("Global shortcut"))
                        .clicked()
                    {
                        self.shortcut.panel = true;
                    }
                    if ui
                        .add_sized([155., 32.], Button::new("Tray and sign-in"))
                        .clicked()
                    {
                        self.availability.panel = true;
                    }
                });
                if ui
                    .add_sized(
                        [320., 32.],
                        Button::new(if self.paused {
                            "Resume updates"
                        } else {
                            "Pause updates"
                        }),
                    )
                    .clicked()
                {
                    self.paused = !self.paused;
                    self.action(Action::Pause(self.paused));
                    self.settings = false;
                }
                if ui
                    .add_sized(
                        [320., 32.],
                        Button::new(if self.compact_paths && self.locations.info.count() <= 1 {
                            "Show full paths"
                        } else {
                            "Shorten paths"
                        }),
                    )
                    .clicked()
                {
                    self.compact_paths = !self.compact_paths;
                    self.settings = false;
                    self.focus_row = self.restore_row;
                }
                if ui
                    .add_enabled_ui(
                        (!self.root.as_os_str().is_empty() || self.locations.info.saved)
                            && !self.forgetting
                            && !self.locations.changing,
                        |ui| {
                            ui.add_sized(
                                [320., 32.],
                                Button::new(
                                    RichText::new(if self.locations.info.recovery {
                                        "Recover saved locations"
                                    } else if self.multi_forget() {
                                        "Forget locations and index"
                                    } else {
                                        "Forget folder and index"
                                    })
                                    .color(p.error),
                                ),
                            )
                        },
                    )
                    .inner
                    .clicked()
                {
                    self.forget_scope = Some(self.root.clone());
                    self.cancel_focus = true;
                    self.settings = false;
                    ctx.request_discard("Confirm folder");
                }
                ui.separator();
                ui.label(
                    RichText::new("File and folder names · Content extraction disabled")
                        .color(p.muted),
                );
                ui.label(format!("Folder scans this session: {}", self.scans));
                ui.horizontal(|ui| {
                    ui.image((self.mark.id(), Vec2::splat(20.)));
                    ui.label(format!("About Atlas {}", atlas::version()));
                });
                if ui
                    .button(if self.limited {
                        "Restore full scan limit"
                    } else {
                        "Limit scans to 25,000 files"
                    })
                    .clicked()
                    && self.client.send(Action::Limit(!self.limited))
                {
                    self.limited = !self.limited;
                }
                if let Some(when) = self.last_walk {
                    ui.label(format!("Last scan · {}", draw::timestamp(Some(when), true)));
                }
                if ui
                    .add_sized([320., 32.], Button::new("Locations · Ctrl+K"))
                    .clicked()
                    && !self.forgetting
                    && self.picker.is_none()
                {
                    self.settings = false;
                    self.locations.open = true;
                }
                if ui
                    .add_sized([320., 32.], Button::new("Quit Atlas"))
                    .clicked()
                {
                    self.shortcut.backend.quit();
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            });
    }
}
impl eframe::App for App {
    fn ui(&mut self, root: &mut Ui, _: &mut eframe::Frame) {
        let ctx = root.ctx().clone();
        root.style_mut().visuals.text_cursor.blink = false;
        self.receive(&ctx);
        self.keys(&ctx);
        let contrast = windows::high_contrast();
        let p = Palette::new(root.visuals().dark_mode, contrast);
        self.present(root, p, contrast);
    }
}
impl App {
    pub(super) fn present(&mut self, root: &mut Ui, p: Palette, contrast: bool) {
        let ctx = root.ctx().clone();
        if self.contrast_on && !contrast {
            ctx.set_visuals_of(Theme::Dark, Visuals::dark());
            ctx.set_visuals_of(Theme::Light, Visuals::light());
        }
        self.contrast_on = contrast;
        if contrast {
            ctx.all_styles_mut(|s| {
                let v = &mut s.visuals;
                v.window_fill = p.panel;
                v.override_text_color = Some(p.ink);
                v.selection.bg_fill = p.blue;
                v.selection.stroke.color = p.on_blue;
                v.widgets.inactive.bg_fill = p.panel;
                v.widgets.hovered.bg_fill = p.selected;
                v.widgets.active.bg_fill = p.selected;
            });
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(p.bg))
            .show(root, |ui| {
                self.screen(ui, p);
            });
        self.settings(&ctx, p);
        self.location_dialog(&ctx, p);
        self.shortcut_guard();
    }
}
