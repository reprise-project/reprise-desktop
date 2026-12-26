//! Folder Options' host half: its window, OK and Apply writing `[folders]` and
//! `[thumbnail_cache] enabled` in `config.toml`, and every window following the file
//! ([`Explorer::take_config`]). View > Hidden Items writes `[folders] show_hidden` the same way.

use crate::Explorer;
use crate::acting::Action;
use crate::dialogs::SheetId;
use repriseapp::{Child, Ctx, Event, Reply, WinId};
use repriseconf::fields::Field;
use repriseconf::{key as k, lens};
use reprisekit::controls::folderopts::{FolderSheet, Outcome, Settings};
use reprisekit::tr;
use std::ffi::OsStr;

pub const FOLDER_OPTS: WinId = WinId::named("folder-options");
fn title() -> String {
    tr!("folder-options-title-folder-options")
}

pub(crate) struct FolderOpts {
    pub(crate) sheet: FolderSheet,
    pub(crate) id: SheetId,
}

fn fields() -> Vec<Field<Settings>> {
    vec![
        Field::Flag(k("folders", "new_window"), lens!(new_window)),
        Field::Flag(k("folders", "single_click"), lens!(single_click)),
        Field::Flag(k("folders", "show_hidden"), lens!(show_hidden)),
        Field::Flag(k("folders", "hide_extensions"), lens!(hide_extensions)),
        Field::Flag(k("folders", "tips"), lens!(tips)),
        Field::Flag(k("thumbnail_cache", "enabled"), lens!(cache_thumbnails)),
    ]
}

/// `text` with the keys `want` moved from `base`; a key back at its default goes.
fn write(text: &str, want: &Settings, base: &Settings) -> Result<String, String> {
    repriseconf::fields::save_text(text, &fields(), want, base, &Settings::default())
}

impl Explorer {
    pub(crate) fn open_folder_opts(&mut self, ctx: &mut Ctx) -> Reply {
        if self.folder_opts.is_some() {
            return Reply::none();
        }
        let mut sheet = FolderSheet::new(self.folders);
        sheet.sheet.fit_tabs(&ctx.text, ctx.forms().fonts.size_px);
        let id = self.next_sheet(FOLDER_OPTS);
        self.folder_opts = Some(FolderOpts { sheet, id });
        Reply::redraw_all()
    }

    pub fn folder_opts_child(&self) -> Option<Child> {
        let f = self.folder_opts.as_ref()?;
        Some(Child::modal(FOLDER_OPTS, title(), self.forms.text.size(f.sheet.sheet.size)))
    }

    pub fn folder_opts_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(f) = self.folder_opts.as_mut() else {
            return Reply::none();
        };
        let out = repriseapp::keys::sheet_dialog_input(&mut f.sheet.sheet, &ev, ctx);
        match f.sheet.event(out) {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Close => self.close_folder_opts(ctx),
            Outcome::Save { settings, close } => {
                self.save_folders(settings, self.folders, close, ctx)
            }
            Outcome::DefaultPrograms => {
                let argv = ["reprise-settings", "--page", "default-programs"].map(OsStr::new);
                crate::spawn_in(&argv, "reprise-settings")
            }
        }
    }

    /// Closes the sheet, the one way it goes, with the boxes it raised ([`Explorer::dismiss`]).
    fn close_folder_opts(&mut self, ctx: &mut Ctx) -> Reply {
        let mut reply = Reply::redraw_all();
        for d in (self.dialogs).withdraw(|d| d.sheet() == Some(FOLDER_OPTS)) {
            reply = reply.and(self.dismiss(d, ctx));
        }
        self.folder_opts = None;
        reply
    }

    /// View > Hidden Items: every window and the desktop follow `[folders] show_hidden`.
    pub(crate) fn toggle_hidden(&mut self, ctx: &mut Ctx) -> Reply {
        let base = self.folders;
        let want = Settings { show_hidden: !base.show_hidden, ..base };
        self.save_folders(want, base, false, ctx)
    }

    /// Shows `want` in this window at once and writes the keys it moved from `base`; OK closes
    /// the sheet first. A write that fails says so in a box.
    fn save_folders(
        &mut self,
        want: Settings,
        base: Settings,
        close: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let sheet = self.folder_opts.as_ref().map(|f| f.id);
        let mut reply = match close {
            true => self.close_folder_opts(ctx),
            false => Reply::redraw_all(),
        };
        reply = reply.and(self.set_folders(want, ctx));
        let Some(path) = self.config_file.clone() else {
            return reply;
        };
        let turn = self.folder_saves.next();
        let action = Action::changes(title()).of(sheet);
        let edit = move |text: &str| write(text, &want, &base);
        let failed =
            |e| tr!("folder-options-save-folders-cannot-save-the-folder-options-in", e = e);
        reply.and(self.save_config(turn, path, action, edit, failed, ctx))
    }

    /// The config file changed on disk: this window follows what it says now.
    pub(crate) fn take_config(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        if !self.config_watch.as_mut()?.take_changed() {
            return None;
        }
        let bin = self.bin_settings_changed();
        let folders = self.set_folders(crate::settings::folders(&repriseconf::current()), ctx);
        Some(bin.and(folders))
    }

    /// Shows again what the config file still says; an open sheet keeps its boxes, to save anew.
    pub(crate) fn folders_unsaved(&mut self, ctx: &mut Ctx) -> Reply {
        let saved = crate::settings::folders(&repriseconf::current());
        if let Some(o) = self.folder_opts.as_mut() {
            o.sheet.unsaved(saved);
        }
        self.set_folders(saved, ctx)
    }

    /// Lists again when what shows changed; an open sheet shows `f` where its boxes are untouched.
    pub(crate) fn set_folders(&mut self, f: Settings, ctx: &mut Ctx) -> Reply {
        if f == self.folders {
            return Reply::none();
        }
        let relist = (f.show_hidden, f.hide_extensions)
            != (self.folders.show_hidden, self.folders.hide_extensions);
        self.folders = f;
        self.click_open = None;
        if let Some(o) = self.folder_opts.as_mut() {
            o.sheet.saved_elsewhere(f);
        }
        self.refresh_chrome(ctx);
        if !relist {
            return Reply::redraw_all();
        }
        self.rescan_tree(ctx);
        self.refresh(ctx).and(Reply::redraw_all())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{folder_window, wake_until};
    use reprisekit::textedit::keysym;

    fn key(sym: u32) -> Event {
        let text = (sym == keysym::SPACE).then(|| " ".to_string());
        Event::Key(repriseapp::KeyInput::pressed(sym, text.as_deref(), repriseapp::Mods::default()))
    }

    fn hidden_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join(".secret"), "x").expect("write");
        std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
        dir
    }

    fn names(ex: &Explorer) -> Vec<&str> {
        ex.sv.entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn tools_folder_options_opens_the_sheet_on_general() {
        let dir = hidden_folder();
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.run(crate::commands::Command::FolderOptions, &mut ctx);
        let child = ex.children().into_iter().find(|c| c.id == FOLDER_OPTS);
        let child = child.expect("the sheet's window");
        assert_eq!(child.title, title());
        assert!(child.modal);
        let tabs = &ex.folder_opts.as_ref().unwrap().sheet.sheet.tabs;
        assert_eq!(tabs.labels, ["General", "View", "File Types"]);
        assert_eq!(tabs.open, 0);
    }

    #[test]
    fn ok_writes_the_moved_keys_lists_hidden_items_and_closes() {
        let dir = hidden_folder();
        let config = dir.path().join("config.toml");
        let mine = "# mine\nterminal = \"foot\"\n";
        std::fs::write(&config, mine).expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.refresh(&mut ctx);
        assert_eq!(names(&ex), ["config.toml", "notes.txt"]);
        ex.open_folder_opts(&mut ctx);
        ex.config_file = Some(config.clone());
        let f = ex.folder_opts.as_mut().unwrap();
        f.sheet.sheet.open_tab(1);
        f.sheet.sheet.open_mut().focus_id("show");
        ex.folder_opts_event(key(keysym::SPACE), &mut ctx);
        ex.folder_opts_event(key(keysym::RETURN), &mut ctx);
        assert!(ex.folder_opts.is_none(), "OK closes the sheet");
        assert_eq!(names(&ex), [".secret", "config.toml", "notes.txt"]);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        let text = std::fs::read_to_string(&config).expect("read");
        assert!(text.starts_with(mine), "{text}");
        assert!(text.ends_with("[folders]\nshow_hidden = true\n"), "{text}");
        let c = repriseconf::config::Config::parse(&text).expect("parses");
        assert!(c.folders.show_hidden);
    }

    #[test]
    fn an_apply_that_cannot_write_keeps_the_box_and_the_next_ok_writes_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = hidden_folder();
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join("config.toml");
        let mode = |m| std::fs::set_permissions(home.path(), PermissionsExt::from_mode(m)).unwrap();
        mode(0o500);
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.config_file = Some(config.clone());
        let saved = ex.folders;
        ex.open_folder_opts(&mut ctx);
        ex.folder_opts.as_mut().unwrap().sheet.pending.show_hidden = true;
        let want = Settings { show_hidden: true, ..saved };
        ex.folder_opts.as_mut().unwrap().sheet.applied = want;
        ex.save_folders(want, saved, false, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        let Some(crate::dialogs::Dialog::Message { text, .. }) = ex.dialogs.up_mut() else {
            panic!("the refusal is told");
        };
        let folder = home.path().display();
        assert!(text.ends_with(&format!("you do not have permission to save in {folder}.")));
        assert_eq!(ex.folders, saved, "the windows show what the file says");
        let sheet = &ex.folder_opts.as_ref().unwrap().sheet;
        assert_eq!((sheet.pending, sheet.applied), (want, saved));
        mode(0o700);
        ex.dialogs.withdraw(|_| true);
        ex.folder_opts_event(key(keysym::RETURN), &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        let text = std::fs::read_to_string(&config).expect("written");
        assert_eq!(text, "[folders]\nshow_hidden = true\n");
    }

    #[test]
    fn the_extensions_box_writes_folders_hide_extensions() {
        let off = Settings::default();
        let on = Settings { hide_extensions: true, ..off };
        let hidden = write("", &on, &off).unwrap();
        assert_eq!(hidden, "[folders]\nhide_extensions = true\n");
        assert_eq!(write(&hidden, &off, &on).unwrap(), "");
    }

    #[test]
    fn hidden_items_writes_show_hidden_and_a_second_press_takes_it_out() {
        let dir = hidden_folder();
        let config = dir.path().join("config.toml");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.config_file = Some(config.clone());
        ex.run(crate::commands::Command::ToggleHidden, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        assert!(ex.folders.show_hidden);
        assert!(ex.items.iter().any(|it| it.name == ".secret"));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "[folders]\nshow_hidden = true\n");
        ex.run(crate::commands::Command::ToggleHidden, &mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        assert!(!ex.folders.show_hidden);
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "");
    }

    #[test]
    fn known_extensions_hide_and_a_rename_puts_the_hidden_one_back() {
        let dir = hidden_folder();
        std::fs::write(dir.path().join("data.zzz"), "x").expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.globs = std::sync::Arc::new(reprisefs::apps::MimeDb::parse(["50:text/plain:*.txt\n"]));
        ex.set_folders(Settings { hide_extensions: false, ..ex.folders }, &mut ctx);
        assert_eq!(names(&ex), ["data.zzz", "notes.txt"]);
        ex.set_folders(Settings { hide_extensions: true, ..ex.folders }, &mut ctx);
        assert_eq!(names(&ex), ["data.zzz", "notes"], "only a known type's");
        let i = ex.items.iter().position(|it| it.name == "notes.txt").unwrap();
        ex.sv.selection.set_only(Some(i));
        ex.begin_rename(&mut ctx);
        let (_, edit) = ex.sv.edit.as_mut().expect("the rename box");
        assert_eq!(edit.text(), "notes");
        *edit = reprisekit::textedit::TextEdit::new("plans", false);
        ex.commit_rename(&mut ctx);
        wake_until(&mut ex, &mut ctx, |ex| ex.acting.is_empty());
        assert!(dir.path().join("plans.txt").exists());
    }

    #[test]
    fn a_change_saved_elsewhere_relists_and_shows_in_the_open_sheet() {
        let dir = hidden_folder();
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.open_folder_opts(&mut ctx);
        let hidden = Settings { show_hidden: true, ..ex.folders };
        ex.set_folders(hidden, &mut ctx);
        assert!(ex.items.iter().any(|it| it.name == ".secret"));
        let sheet = &ex.folder_opts.as_ref().unwrap().sheet;
        assert!(sheet.pending.show_hidden && sheet.applied.show_hidden);
    }
}
