//! Commands crossing the desktop boundary contain no search text or paths.
use crate::windows::{hotkey::Native, login::Registry};
use eframe::egui::{Button, Ui};
use std::{os::windows::ffi::OsStrExt, path::Path};

// Residence requires an explicit preference and a live, monitored tray icon.
pub const BACKGROUND_READY: bool = true;

#[derive(Clone, Copy)]
pub enum Attempt {
    Primary,
    Shown,
    Busy,
    Failed,
}
const MAX_TRIES: usize = 40;
pub fn elect(mut attempt: impl FnMut() -> Attempt) -> Result<bool, ()> {
    for _ in 0..MAX_TRIES {
        match attempt() {
            Attempt::Primary => return Ok(true),
            Attempt::Shown => return Ok(false),
            Attempt::Busy => (),
            Attempt::Failed => return Err(()),
        }
    }
    Err(())
}

pub fn can_hide(ready: bool, chosen: bool, icon: bool, quitting: bool) -> bool {
    ready && chosen && icon && !quitting
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Field {
    Run,
    Owned,
    Tray,
}
pub trait Store {
    fn read(&self, field: Field) -> Result<Option<Vec<u16>>, ()>;
    fn write(&mut self, field: Field, value: Option<&[u16]>) -> Result<(), ()>;
}

fn command(path: &Path) -> Result<Vec<u16>, ()> {
    if !path.is_absolute() {
        return Err(());
    }
    let mut exe = vec![34];
    exe.extend(path.as_os_str().encode_wide());
    if exe[1..].iter().any(|u| *u < 32 || *u == 34) || exe.len() > 258 {
        return Err(());
    }
    exe.extend([34, 0]);
    Ok(exe)
}

#[derive(Debug, PartialEq, Eq)]
enum Startup {
    On,
    Off,
    Moved,
    Blocked,
}
fn inspect(store: &impl Store, exe: &[u16]) -> Startup {
    match (store.read(Field::Run), store.read(Field::Owned)) {
        (Ok(None), Ok(_)) => Startup::Off,
        (Ok(Some(run)), Ok(Some(owner))) if run == owner => {
            if run == exe {
                Startup::On
            } else {
                Startup::Moved
            }
        }
        _ => Startup::Blocked,
    }
}

// Re-read immediately before changing Run. A failed move leaves startup
// visibly off, never a new command paired with an old ownership record.
fn consent(store: &mut impl Store, exe: &[u16], enable: bool) -> Result<(), ()> {
    if enable && exe.is_empty() {
        return Err(());
    }
    match inspect(store, exe) {
        Startup::Blocked => return Err(()),
        Startup::On if enable => return Ok(()),
        Startup::On | Startup::Moved => store.write(Field::Run, None)?,
        Startup::Off => (),
    }
    if enable {
        store.write(Field::Owned, Some(exe))?;
        if store.read(Field::Run)?.is_some() || store.write(Field::Run, Some(exe)).is_err() {
            let _ = store.write(Field::Owned, None);
            return Err(());
        }
    } else {
        store.write(Field::Owned, None)?;
    }
    Ok(())
}

#[derive(Default)]
pub struct Options {
    pub panel: bool,
    store: Option<Registry>,
    exe: Option<Vec<u16>>,
    tray: bool,
    startup: Option<Startup>,
    error: &'static str,
}
impl Options {
    pub fn start(&mut self, native: &mut Native) {
        let store = Registry;
        self.exe = std::env::current_exe().ok().and_then(|p| command(&p).ok());
        self.startup = Some(inspect(&store, self.exe.as_deref().unwrap_or_default()));
        match store.read(Field::Tray) {
            Ok(Some(choice)) if choice == [49, 0] => {
                // Retain the user's saved choice so it can be cleared even
                // when Explorer isn't running. Only a live icon can hide.
                self.tray = true;
                if !BACKGROUND_READY || !native.tray(true) {
                    self.missing();
                }
            }
            Ok(None) => (),
            _ => self.error = "Could not read the tray setting. Close will quit Atlas.",
        }
        self.store = Some(store);
    }
    pub fn missing(&mut self) {
        self.error = "Tray unavailable. Close will quit Atlas.";
    }
    pub fn controls(&mut self, ui: &mut Ui, native: &mut Native) {
        ui.heading("Windows");
        ui.label("Minimize uses the taskbar. Close quits Atlas unless you choose the tray.");
        let mut tray = self.tray;
        let available = BACKGROUND_READY && self.store.is_some();
        if !BACKGROUND_READY {
            ui.label("Background and sign-in options are disabled pending idle checks.");
        }
        if ui
            .add_enabled(
                available || self.tray,
                eframe::egui::Checkbox::new(&mut tray, "Keep Atlas in the tray on close"),
            )
            .changed()
            && let Some(store) = &mut self.store
        {
            if !native.tray(tray) {
                self.missing();
            } else if store.write(Field::Tray, tray.then_some(&[49, 0])).is_err() {
                native.tray(false);
                self.error = "Could not save. Close quits Atlas until restart.";
            } else {
                self.tray = tray;
                self.error = "";
            }
        }
        ui.label(
            "Use the tray menu or open Atlas again to return. Quit Atlas stops updates and exits.",
        );
        ui.separator();
        ui.label("Sign-in opens this copy of Atlas. Turn this off before moving or deleting the portable folder.");
        let available = available && self.exe.is_some();
        let mut on = matches!(self.startup, Some(Startup::On | Startup::Moved));
        let clicked = ui
            .add_enabled(
                (available || on)
                    && matches!(
                        self.startup,
                        Some(Startup::On | Startup::Off | Startup::Moved)
                    ),
                eframe::egui::Checkbox::new(&mut on, "Start Atlas when I sign in"),
            )
            .changed();
        let repair = match self.startup {
            Some(Startup::Moved) => {
                ui.label("Windows points to a different copy.");
                ui.add_enabled(available, Button::new("Use this copy"))
                    .clicked()
            }
            Some(Startup::Blocked) => {
                ui.label("Cannot verify the Windows entry. No changes made.");
                false
            }
            _ if self.exe.is_none() => {
                ui.label("Sign-in setup unavailable for this path.");
                false
            }
            _ => false,
        };
        if (clicked || repair)
            && let Some(store) = &mut self.store
        {
            let exe = self.exe.as_deref().unwrap_or_default();
            self.error = if consent(store, exe, on || repair).is_ok() {
                ""
            } else {
                "Could not update sign-in. Check Windows startup settings."
            };
            self.startup = Some(inspect(store, exe));
        }
        if !self.error.is_empty() {
            ui.label(self.error);
        }
        if ui.button("Back to Settings").clicked() {
            self.panel = false;
        }
    }
}

#[cfg(test)]
mod tests;
