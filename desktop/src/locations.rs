//! Existing desktop scope menu. The UI only consumes worker-produced proposals.
use super::*;
use atlas::locations::{Grant, Mode, same, under};
use engine::{Edit, Overview};

#[derive(Default)]
pub(super) struct ScopeUi {
    pub info: Overview,
    pub loaded: bool,
    pub intent: bool,
    pub open: bool,
    pub pick: Option<bool>,
    pub drive: Option<Grant>,
    pub changing: bool,
    pub restore: Option<ClickTarget>,
}
impl App {
    pub(super) fn remember_target(&mut self) {
        self.locations.restore = self.selected_hit().map(|h| ClickTarget {
            id: h.id.clone(),
            path: h.path.clone(),
        });
    }
    pub(super) fn configure(&mut self, edit: Edit) {
        if self.forgetting
            || self.forget_scope.is_some()
            || self.picker.is_some()
            || self.locations.changing
        {
            return;
        }
        self.locations.intent = false;
        if !self.client.send(Action::Configure(edit)) {
            self.status = "Busy · Retry this action".into();
            return;
        }
        self.remember_target();
        self.locations.changing = true;
        self.locations.open = false;
        self.locations.drive = None;
        self.forget_scope = None;
        self.folder_base = None;
        self.reset_page();
        self.selected = Some(0);
        self.scroll = Some(0.);
        self.focus_editor(Editor::Search);
        self.busy = true;
        self.status = "Checking locations…".into();
    }
    pub(super) fn common_start(&self) -> bool {
        self.root.as_os_str().is_empty()
            && self.locations.info.fresh
            && !self.locations.info.saved
            && !self.locations.info.catalog.common.is_empty()
            && !self.locations.changing
            && !self.forgetting
            && !self.settings
            && self.picker.is_none()
            && !self.locations.open
    }
    pub(super) fn show_start(&mut self, ui: &mut Ui, r: Rect, p: Palette) {
        let common = &self.locations.info.catalog.common;
        let has = !common.is_empty();
        let saved = self.locations.info.saved;
        let automatic = self.locations.info.fresh && has;
        let title = if automatic {
            "Start typing a filename"
        } else if !self.locations.loaded {
            "Checking search locations…"
        } else {
            "Choose your search locations"
        };
        let names = common
            .iter()
            .map(|g| g.origin.as_str())
            .collect::<Vec<_>>()
            .join("  ·  ");
        let help = if !self.locations.info.error.is_empty() {
            self.locations.info.error.clone()
        } else if saved {
            "Your saved locations are inactive. Review them or choose a folder.".into()
        } else if automatic {
            names
        } else if !self.locations.loaded {
            "Start typing while Atlas checks. Choose a local folder if you prefer.".into()
        } else {
            if self.locations.info.fresh {
                "No eligible local common folders. Choose an accessible folder."
            } else {
                "Choose a folder or open Locations to select what to search."
            }
            .into()
        };
        let w = r.width().min(568.);
        let line = |y: f32, h: f32| rect(r.center().x - w / 2., r.center().y + y, w, h);
        if r.height() > 260. {
            draw::symbol(ui, r.center() - vec2(0., 110.), "Folder", p.focus, 1.55);
        }
        let center = |ui: &mut Ui, area: Rect, s: &str, size: f32, color: Color32| {
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(area)
                    .layout(Layout::centered_and_justified(Direction::LeftToRight)),
                |ui| {
                    ui.add(
                        Label::new(RichText::new(s).color(color).size(size))
                            .wrap()
                            .selectable(false),
                    );
                },
            );
        };
        center(ui, line(-91., 32.), title, 20., p.ink);
        center(ui, line(-54., 40.), &help, 14., p.muted);
        if automatic {
            center(
                ui,
                line(-5., 38.),
                "This session only. Save these folders in Locations to use them next time.",
                14.,
                p.muted,
            );
        } else if saved
            && ui
                .put(
                    line(-4., 42.).shrink2(vec2((w - 210.) / 2., 0.)),
                    Button::new("Review locations"),
                )
                .clicked()
        {
            self.locations.open = true;
        }
        let y = r.center().y + 47.;
        if ui
            .put(
                rect(r.center().x - 161., y, 145., 36.),
                Button::new("Customize"),
            )
            .clicked()
        {
            self.locations.open = true;
        }
        if draw::button(
            ui,
            rect(r.center().x + 4., y, 160., 36.),
            "Choose folder",
            p,
            true,
        ) && self.picker.is_none()
        {
            self.show_picker(ui.ctx());
        }
        if r.height() > 236. && automatic {
            center(
                ui,
                line(87., 24.),
                "Ctrl+K  ·  Locations      /      Settings  ·  Global shortcut",
                13.,
                p.muted,
            );
        }
    }
    pub(super) fn location_dialog(&mut self, ctx: &Context, p: Palette) {
        if !self.locations.open {
            return;
        }
        let mut close = false;
        let mut edit = None;
        let mut pick = None;
        let data = &self.locations.info;
        let profile = &data.profile;
        let panel = Frame::window(&ctx.global_style())
            .fill(p.panel)
            .stroke(Stroke::new(1., p.line))
            .inner_margin(18.)
            .corner_radius(12.);
        let overlay=Modal::new(Id::unique("locations-modal")).frame(panel).show(ctx,|ui|{
     ui.spacing_mut().interact_size.y=28.;
     ui.spacing_mut().item_spacing.y=6.;
     ui.visuals_mut().override_text_color=Some(p.ink);
     ui.set_width((ctx.content_rect().width()-72.).clamp(410.,548.));
     ui.horizontal(|ui|{
       ui.label(RichText::new("Search locations").color(p.ink).size(20.));
       ui.with_layout(Layout::right_to_left(Align::Center),|ui|{close=ui.button("Done").clicked();});
     });
     ui.add_space(8.);
     ScrollArea::vertical().auto_shrink([false,true]).max_height((ctx.content_rect().height()-134.).clamp(190.,525.)).show(ui,|ui|{
       if !data.error.is_empty(){ui.colored_label(p.error,&data.error);}
       if let Some(drive)=self.locations.drive.clone(){
         ui.heading(format!("Enable {} on This PC?",drive.path.display()));
         ui.label("A full drive scan can take time and use more memory. Atlas searches accessible filenames on this fixed drive, skipping protected locations, other profiles, Atlas data, placeholders and your exclusions. Results can be partial.");
         ui.horizontal(|ui|{
            if ui.button("Cancel").clicked(){self.locations.drive=None;}
            if ui.button("Enable this drive").clicked(){edit=Some(Edit::Include(drive));}
         });
         return
       }
       ui.horizontal_wrapped(|ui|{
         for mode in Mode::ALL{
           if ui.selectable_label(mode==profile.mode,mode.name()).clicked(){
             if mode==Mode::Specific&&profile.specific.is_none(){pick=Some(None);}
             else{edit=Some(Edit::Mode(mode));}
           }
         }
       });
       ui.add_space(6.);
       ui.label(match profile.mode{
          Mode::Everywhere=>"All enabled common and custom folders.",
          Mode::Specific=>"One folder for now. Your other locations stay saved.",
          Mode::Custom=>"Only enabled folders you added yourself.",
          Mode::Pc=>"Only the fixed drives you explicitly enable.",
       });
       ui.strong(format!("{}  ·  {} selected",profile.mode.name(),data.count()));
       for (path,status) in &data.coverage{
          ui.add(Label::new(format!("{}   ·   {status}",path.display())).wrap());
       }
       if let Some(g)=&profile.specific{ui.label(format!("Specific folder · {}",g.path.display()));}
       ui.separator();
       ui.horizontal_wrapped(|ui|{
         if ui.button("Choose specific folder").clicked(){pick=Some(None);}
         if ui.button("Add folder").clicked(){pick=Some(Some(false));}
         if ui.button("Exclude folder").clicked(){pick=Some(Some(true));}
       });
       ui.add_space(6.);
       if !data.session.is_empty(){
         ui.strong("This session only");
         ui.label("Adding or choosing a folder replaces this temporary search.");
         if !profile.excluded.is_empty(){ui.label("Exclusions are saved. Choose Save common folders to search the remaining folders after restart.");}
       }
       ui.strong("Saved locations");
       if profile.locations.is_empty(){ui.label("No folders or drives added yet.");}
       for g in &profile.locations{
         ui.push_id(&g.path,|ui|{
            ui.label(format!("{}   ·   {}",g.origin,g.path.display()));
            ui.horizontal(|ui|{
              if ui.button(if g.enabled{"Disable"}else{"Enable"}).clicked(){edit=Some(Edit::Toggle(g.clone()));}
              if ui.button("Remove").clicked(){edit=Some(Edit::Remove(g.clone()));}
            });
         });
       }
       if !profile.excluded.is_empty(){ui.strong("Excluded from all searches");}
       for path in &profile.excluded{
         ui.push_id(path,|ui|{
            ui.label(path.display().to_string());
            if !profile.exclusion_ids.contains_key(path){
               ui.label("Older exclusion. If the folder moved, exclude its new location first. Confirm only if this path still contains the intended folder.");
               if ui.button("Confirm this folder").clicked(){edit=Some(Edit::ConfirmExclusion(path.clone()));}
            } else if data.coverage.iter().any(|(p,status)|p==path && status.starts_with("Unverified exclusion")){
               ui.label("Restore the original folder and refresh. If it was deleted, stop excluding only after protecting any new location.");
            }
            if ui.button("Stop excluding").clicked(){edit=Some(Edit::Restore(path.clone()));}
         });
       }
       ui.separator();
       ui.strong("Available common folders");
       let missing=|g:&&Grant|!profile.locations.iter().any(|v|same(&v.path,&g.path));
       let allowed=|g:&&Grant|!profile.excluded.iter().any(|path|under(&g.path,path));
       for g in data.catalog.common.iter().filter(allowed).filter(missing){
          if ui.button(format!("Add {}   ·   {}",g.origin,g.path.display())).clicked(){edit=Some(Edit::Include(g.clone()));}
       }
       if data.catalog.common.iter().any(|g|allowed(&g)){
          let names=data.catalog.common.iter().filter(allowed).map(|v|v.origin.as_str()).collect::<Vec<_>>().join(", ");
          ui.label(format!("Common set · {names}"));
          if ui.button("Save common folders").clicked(){edit=Some(Edit::Common(data.catalog.common.clone()));}
       }else{ui.label("No eligible common folders.");}
       ui.separator();
       ui.strong("This PC · fixed drives");
       if data.catalog.drives.is_empty(){ui.label("No eligible fixed drives.");}
       for g in data.catalog.drives.iter().filter(missing){
         if ui.button(format!("Review drive {}",g.path.display())).clicked(){self.locations.drive=Some(g.clone());}
       }
     });
   });
        if close || overlay.should_close() || edit.is_some() || pick.is_some() {
            self.locations.open = false;
            self.locations.drive = None;
            self.focus_editor(Editor::Search);
            if let Some(e) = edit {
                self.configure(e)
            }
            if let Some(why) = pick {
                self.locations.pick = why;
                self.show_picker(ctx);
                if self.picker.is_none() {
                    self.locations.pick = None;
                }
            }
            ctx.request_discard("Return to filename search");
        }
    }
}
