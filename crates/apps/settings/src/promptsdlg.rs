//! The Password Prompts dialog the Privacy page's Password Prompts... opens: the programs of
//! `[focus] prompts`, each named and drawn as its desktop entry where one runs it, with Add...,
//! Remove and Restore Defaults. OK hands the list back; Apply then writes it.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::SettingsApp;
use crate::filepick::Pick;
use repriseapp::keys::form_input;
use repriseapp::{Ctx, Event, Reply};
use repriseconf::config::{DEFAULT_PROMPTS, prompt_matches};
use reprisefs::apps::{self, AppEntry};
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::controls::openwith::PROGRAM_ICON;
use reprisekit::controls::rowsdlg::{MARGIN, Rows};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::{kit_tr, tr};

pub const CLIENT: (i32, i32) = (340, 260);

const ROWS: Rows = Rows {
    client: CLIENT,
    label_w: 64,
};
const NOTE: Rect = Rect::new(MARGIN, MARGIN, ROWS.inner_w(), 3 * LINE_H);
const LIST_LABEL_Y: i32 = NOTE.y + NOTE.height + 8;
const LIST: Rect = Rect::new(
    MARGIN,
    LIST_LABEL_Y + LINE_H + 4,
    ROWS.inner_w(),
    6 * listbox::ROW_H + 4,
);
const BUTTONS_Y: i32 = LIST.y + LIST.height + 6;
const RESTORE_W: i32 = 100;

pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";
pub const PROGRAMS: &str = "programs";
pub const ADD: &str = "add";
pub const REMOVE: &str = "remove";
pub const RESTORE: &str = "restore";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// Add...: pick a program file.
    Add,
    /// OK: the list as it stands.
    Accept(Vec<String>),
    Cancel,
}

/// A listed program as its row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub icon: Option<String>,
    /// The entry as written, after a name taken from a desktop entry.
    pub detail: String,
}

/// The desktop entry whose Exec program is the file `listed` names: an absolute Exec program
/// as [`prompt_matches`] reads it, a bare one by name for a bare `listed` and through `which`
/// (a `PATH` lookup) for an absolute one. It only names the row: for a bare `listed` a bare Exec
/// program `PATH` finds outside `/usr` names it too, though the compositor would not match it.
fn entry_for<'a>(
    apps: &'a [AppEntry],
    listed: &str,
    which: &dyn Fn(&str) -> Option<PathBuf>,
) -> Option<&'a AppEntry> {
    let base = listed.rsplit('/').next().unwrap_or(listed);
    apps.iter().find(|a| {
        let program = apps::exec_program_and_rest(&a.exec_line).0;
        if program.starts_with('/') {
            return prompt_matches(listed, program.as_bytes());
        }
        if program.is_empty() || program.contains('/') || program != base {
            return false;
        }
        !listed.starts_with('/') || which(&program).is_some_and(|p| p == Path::new(listed))
    })
}

/// One row per entry of `listed`, in its order.
pub fn rows(
    apps: &[AppEntry],
    listed: &[String],
    which: &dyn Fn(&str) -> Option<PathBuf>,
) -> Vec<Row> {
    listed
        .iter()
        .map(|l| match entry_for(apps, l, which) {
            Some(a) => Row {
                name: a.name.clone(),
                icon: a.icon.clone(),
                detail: l.clone(),
            },
            None => Row {
                name: l.clone(),
                icon: None,
                detail: String::new(),
            },
        })
        .collect()
}

fn defaults() -> Vec<String> {
    DEFAULT_PROMPTS.iter().map(|s| s.to_string()).collect()
}

pub struct PromptsDialog {
    pub form: Form,
    listed: Vec<String>,
    apps: Vec<AppEntry>,
    which: fn(&str) -> Option<PathBuf>,
    rows: Vec<Row>,
    pub icons_due: bool,
}

impl PromptsDialog {
    /// The dialog on `listed`, naming its programs from `apps` (the desktop entries, NoDisplay
    /// ones too: a password service rarely shows in menus).
    pub fn new(listed: &[String], apps: Vec<AppEntry>) -> PromptsDialog {
        PromptsDialog::with_which(listed, apps, reprisefs::autostart::find_program)
    }

    pub(crate) fn with_which(
        listed: &[String],
        apps: Vec<AppEntry>,
        which: fn(&str) -> Option<PathBuf>,
    ) -> PromptsDialog {
        let restore_x = ROWS.inner_w() + MARGIN - RESTORE_W;
        let mut items = vec![
            Item::new("note", NOTE, Control::Lines(vec![tr!("promptsdlg-note")])),
            Item::label(
                "programs_label",
                Rect::new(MARGIN, LIST_LABEL_Y, ROWS.inner_w(), LINE_H),
                &tr!("promptsdlg-programs"),
            ),
            Item::new(
                PROGRAMS,
                LIST,
                Control::ListBox {
                    list: ListBox::new(Vec::new(), None),
                    icons: Vec::new(),
                },
            ),
            Rows::button(ADD, MARGIN, BUTTONS_Y, &tr!("promptsdlg-add"), false),
            Rows::button(
                REMOVE,
                MARGIN + BUTTON_W + BUTTON_GAP,
                BUTTONS_Y,
                &tr!("promptsdlg-remove"),
                false,
            ),
            Item::button(
                RESTORE,
                Rect::new(restore_x, BUTTONS_Y, RESTORE_W, BUTTON_H),
                &kit_tr!("restore-defaults"),
                true,
                false,
            ),
        ];
        items.extend(ROWS.ok_cancel(OK, CANCEL));
        let mut d = PromptsDialog {
            form: Form::new(items),
            listed: listed.to_vec(),
            apps,
            which,
            rows: Vec::new(),
            icons_due: true,
        };
        d.sync(None);
        d
    }

    pub fn title(&self) -> String {
        tr!("promptsdlg-title")
    }

    fn list(&self) -> Option<&ListBox> {
        match self.form.item(PROGRAMS).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => Some(list),
            _ => None,
        }
    }

    fn picked(&self) -> Option<usize> {
        self.list()?.selected.filter(|&i| i < self.listed.len())
    }

    /// Show the rows of the list, row `pick` picked (else the picked one if it is still there);
    /// Remove follows the pick and Restore Defaults lights while the list is off its default.
    fn sync(&mut self, pick: Option<usize>) {
        let pick = pick.or(self.picked()).filter(|&i| i < self.listed.len());
        let rows = rows(&self.apps, &self.listed, &self.which);
        if let Some(Control::ListBox { list, icons }) =
            self.form.item_mut(PROGRAMS).map(|i| &mut i.control)
        {
            let items: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
            if list.items != items {
                *list = ListBox::new(items, pick);
                *icons = Vec::new();
                self.icons_due = true;
            } else {
                list.selected = pick;
            }
            list.detail = rows.iter().map(|r| r.detail.clone()).collect();
        }
        self.rows = rows;
        self.form.set_enabled(REMOVE, pick.is_some());
        self.form.set_enabled(RESTORE, self.listed != defaults());
        if self.form.focus().is_none() {
            self.form.focus_id(PROGRAMS);
        }
    }

    /// Each row's icon: its entry's, else the generic program icon.
    pub fn set_icons(&mut self, get: &mut dyn FnMut(&str) -> Option<Canvas>) {
        let icons = (self.rows.iter())
            .map(|r| {
                (r.icon.as_deref())
                    .and_then(&mut *get)
                    .or_else(|| get(PROGRAM_ICON))
                    .map(Rc::new)
            })
            .collect();
        if let Some(Control::ListBox { icons: at, .. }) =
            self.form.item_mut(PROGRAMS).map(|i| &mut i.control)
        {
            *at = icons;
        }
        self.icons_due = false;
    }

    /// Add... picked the program file `p` ([`program_file`]): it joins the list, or is picked if
    /// listed already.
    pub fn add(&mut self, p: &str) {
        let at = match self.listed.iter().position(|l| l == p) {
            Some(i) => i,
            None => {
                self.listed.push(p.to_string());
                self.listed.len() - 1
            }
        };
        self.sync(Some(at));
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed(ADD) => Outcome::Add,
            form::Event::Pressed(REMOVE) => {
                let Some(i) = self.picked() else {
                    return Outcome::None;
                };
                self.listed.remove(i);
                let next = (!self.listed.is_empty()).then(|| i.min(self.listed.len() - 1));
                self.sync(next);
                Outcome::Redraw
            }
            form::Event::Pressed(RESTORE) => {
                self.listed = defaults();
                if let Some(Control::ListBox { list, .. }) =
                    self.form.item_mut(PROGRAMS).map(|i| &mut i.control)
                {
                    list.selected = None;
                }
                self.sync(None);
                Outcome::Redraw
            }
            form::Event::Pressed(OK) | form::Event::Default => Outcome::Accept(self.listed.clone()),
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::Changed(_) => {
                self.sync(None);
                Outcome::Redraw
            }
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }
}

impl SettingsApp {
    /// Password Prompts...: the dialog on the pending list.
    pub(crate) fn open_prompts(&mut self) {
        let apps = apps::scan(&self.app_dirs);
        self.prompts_dlg = Some(PromptsDialog::new(&self.want.focus_prompts, apps));
    }

    pub(crate) fn prompts_dlg_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let out = {
            let Some(d) = self.prompts_dlg.as_mut() else {
                return Reply::none();
            };
            match ev {
                Event::CloseRequest => Outcome::Cancel,
                ev => match form_input(&mut d.form, &ev, ctx) {
                    Some(ev) => d.event(ev),
                    None => return Reply::none(),
                },
            }
        };
        match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Add => {
                self.open_add(Pick::Prompt);
                Reply::redraw_all()
            }
            Outcome::Cancel => {
                self.prompts_dlg = None;
                Reply::redraw_all()
            }
            Outcome::Accept(listed) => {
                self.prompts_dlg = None;
                self.want.focus_prompts = listed;
                self.sync_apply();
                Reply::redraw_all()
            }
        }
    }

    /// Add... picked the program file `path`.
    pub(crate) fn prompt_picked(&mut self, path: &Path) {
        match program_file(path) {
            Ok(p) => {
                if let Some(d) = self.prompts_dlg.as_mut() {
                    d.add(&p);
                }
            }
            Err(why) => self.fail(&why),
        }
    }
}

/// What Add... lists for the program file picked at `path`: the file it resolves to, as
/// `/proc/PID/exe` names a running copy, or why it can't be listed. Only an ELF file runs as
/// itself: a script runs as its interpreter, so anything else is refused.
pub fn program_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let name = || path.display().to_string();
    let unreadable = |_| tr!("promptsdlg-unreadable", name = name());
    let real = std::fs::canonicalize(path).map_err(unreadable)?;
    let mut head = [0; 4];
    match std::fs::File::open(&real).and_then(|mut f| f.read(&mut head)) {
        Ok(_) if head == *b"\x7fELF" => {}
        Ok(_) => return Err(tr!("promptsdlg-not-a-program", name = name())),
        Err(e) => return Err(unreadable(e)),
    }
    (real.into_os_string().into_string()).map_err(|_| tr!("promptsdlg-not-utf8", name = name()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(file: &str, name: &str, exec: &str, icon: &str) -> AppEntry {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon={icon}\nNoDisplay=true\n"
        );
        apps::parse_desktop_any(&text, &file.parse().unwrap()).unwrap()
    }

    fn apps() -> Vec<AppEntry> {
        vec![
            app(
                "org.kde.ksecretd.desktop",
                "KDE Wallet Service",
                "ksecretd",
                "kwalletmanager",
            ),
            app(
                "org.example.Vault.desktop",
                "Vault",
                "/opt/vault/bin/vault-ask --prompt",
                "vault",
            ),
            app("org.example.Ask.desktop", "Ask", "ask-pass", "ask"),
        ]
    }

    /// `ask-pass` runs from /usr/libexec; nothing else is on the path.
    fn which(program: &str) -> Option<PathBuf> {
        (program == "ask-pass").then(|| PathBuf::from("/usr/libexec/ask-pass"))
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn dialog(listed: &[&str]) -> PromptsDialog {
        PromptsDialog::with_which(&strings(listed), apps(), which)
    }

    fn shown(d: &PromptsDialog) -> (Vec<String>, Vec<String>, Option<usize>) {
        let l = d.list().unwrap();
        (l.items.clone(), l.detail.clone(), l.selected)
    }

    fn lit(d: &PromptsDialog, id: &str) -> bool {
        matches!(
            d.form.item(id).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    fn pick(d: &mut PromptsDialog, i: usize) {
        if let Some(Control::ListBox { list, .. }) =
            d.form.item_mut(PROGRAMS).map(|i| &mut i.control)
        {
            list.selected = Some(i);
        }
        d.event(form::Event::Changed(PROGRAMS));
    }

    #[test]
    fn a_row_is_named_by_the_entry_running_its_program_else_by_what_is_listed() {
        let listed = strings(&[
            "ksecretd",
            "kiod6",
            "/opt/vault/bin/vault-ask",
            "/usr/libexec/ask-pass",
            "/usr/local/bin/ask-pass",
        ]);
        let got: Vec<(String, Option<String>, String)> = rows(&apps(), &listed, &which)
            .into_iter()
            .map(|r| (r.name, r.icon, r.detail))
            .collect();
        let row = |n: &str, i: Option<&str>, d: &str| (n.into(), i.map(String::from), d.into());
        assert_eq!(
            got,
            [
                row("KDE Wallet Service", Some("kwalletmanager"), "ksecretd"),
                row("kiod6", None, ""),
                row("Vault", Some("vault"), "/opt/vault/bin/vault-ask"),
                row("Ask", Some("ask"), "/usr/libexec/ask-pass"),
                row("/usr/local/bin/ask-pass", None, ""),
            ]
        );
    }

    #[test]
    fn a_bare_name_takes_no_entry_whose_program_lies_outside_usr() {
        let got = rows(&apps(), &strings(&["vault-ask"]), &which);
        assert_eq!(got[0].name, "vault-ask", "/opt is not a package's");
    }

    #[test]
    fn the_default_list_greys_restore_defaults_and_no_pick_greys_remove() {
        let mut d = dialog(DEFAULT_PROMPTS);
        assert_eq!(
            shown(&d),
            (
                strings(&["KDE Wallet Service", "kiod6"]),
                strings(&["ksecretd", ""]),
                None
            )
        );
        assert!(!lit(&d, REMOVE) && !lit(&d, RESTORE));
        assert!(lit(&d, ADD) && lit(&d, OK));
        pick(&mut d, 1);
        assert!(lit(&d, REMOVE));
        assert!(!lit(&d, RESTORE));
    }

    #[test]
    fn remove_drops_the_picked_row_and_picks_the_next() {
        let mut d = dialog(&["ksecretd", "kiod6", "/opt/vault/bin/vault-ask"]);
        pick(&mut d, 1);
        assert_eq!(d.event(form::Event::Pressed(REMOVE)), Outcome::Redraw);
        assert_eq!(d.listed, ["ksecretd", "/opt/vault/bin/vault-ask"]);
        assert_eq!(shown(&d).2, Some(1));
        assert!(lit(&d, RESTORE), "off the default");
        d.event(form::Event::Pressed(REMOVE));
        d.event(form::Event::Pressed(REMOVE));
        assert!(d.listed.is_empty());
        assert!(!lit(&d, REMOVE), "nothing left to pick");
        assert_eq!(d.event(form::Event::Pressed(REMOVE)), Outcome::None);
        assert_eq!(d.event(form::Event::Default), Outcome::Accept(Vec::new()));
    }

    #[test]
    fn restore_defaults_puts_back_the_default_list() {
        let mut d = dialog(&["/opt/vault/bin/vault-ask"]);
        assert!(lit(&d, RESTORE));
        d.event(form::Event::Pressed(RESTORE));
        assert_eq!(d.listed, DEFAULT_PROMPTS);
        assert!(!lit(&d, RESTORE) && !lit(&d, REMOVE));
        assert_eq!(
            d.event(form::Event::Pressed(OK)),
            Outcome::Accept(defaults())
        );
    }

    #[test]
    fn add_appends_a_picked_program_once_and_picks_it() {
        let mut d = dialog(DEFAULT_PROMPTS);
        assert_eq!(d.event(form::Event::Pressed(ADD)), Outcome::Add);
        d.add("/usr/libexec/ask-pass");
        assert_eq!(d.listed, ["ksecretd", "kiod6", "/usr/libexec/ask-pass"]);
        assert_eq!(shown(&d).0[2], "Ask");
        assert_eq!(shown(&d).2, Some(2));
        pick(&mut d, 0);
        d.add("/usr/libexec/ask-pass");
        assert_eq!(d.listed.len(), 3, "listed once");
        assert_eq!(shown(&d).2, Some(2));
        assert_eq!(d.event(form::Event::Cancel), Outcome::Cancel);
    }

    #[test]
    fn add_lists_the_file_a_link_points_at() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("ask-pass-qt");
        std::fs::write(&real, b"\x7fELF").unwrap();
        let link = dir.path().join("ask-pass");
        std::os::unix::fs::symlink("ask-pass-qt", &link).unwrap();
        let want = std::fs::canonicalize(&real).unwrap();
        assert_eq!(program_file(&link).as_deref(), Ok(want.to_str().unwrap()));
    }

    #[test]
    fn add_refuses_a_text_file() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, b"ksecretd\n").unwrap();
        assert!(program_file(&notes).is_err());
    }

    #[test]
    fn add_refuses_a_script_and_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let shim = dir.path().join("ask-pass");
        std::fs::write(&shim, b"#!/bin/sh\nexec ask-pass-qt \"$@\"\n").unwrap();
        let why = program_file(&shim).unwrap_err();
        assert!(
            why.contains("script"),
            "the refusal says it is a script: {why}"
        );
    }

    #[test]
    fn everything_sits_inside_the_client() {
        let d = dialog(DEFAULT_PROMPTS);
        for i in &d.form.items {
            let r = i.rect;
            assert!(
                r.x >= 0 && r.y >= 0 && r.right() <= CLIENT.0 && r.bottom() <= CLIENT.1,
                "{} at {r:?}",
                i.id
            );
        }
        let at = |id| d.form.item(id).unwrap().rect;
        assert!(
            at(ADD).bottom() + 8 <= at(OK).y,
            "the list's buttons clear OK"
        );
        assert_eq!(at(RESTORE).right(), at(PROGRAMS).right());
    }
}
