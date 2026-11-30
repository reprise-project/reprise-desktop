//! The Add Item dialog the Start Menu page's Add... opens: pick a program or type a command.

use std::collections::HashMap;

use reprisefs::apps::{self, AppEntry};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::controls::rowsdlg::{MARGIN, Rows};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::TextEdit;
use reprisekit::tr;

pub const CLIENT: (i32, i32) = (340, 319);

/// The icon of a listed program that names none.
const GENERIC_ICON: &str = "application-x-executable";

const ROWS: Rows = Rows {
    client: CLIENT,
    label_w: 64,
};
const LIST: Rect = Rect::new(MARGIN, 30, ROWS.inner_w(), 10 * listbox::ROW_H + 4);
const ROW_Y: [i32; 2] = [LIST.y + LIST.height + 14, LIST.y + LIST.height + 42];

pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";
pub const PROGRAMS: &str = "programs";
const NAME: &str = "name";
const COMMAND: &str = "command";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewItem {
    pub name: String,
    pub command: String,
    pub icon: Option<String>,
    pub app: Option<AppEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Accept(Box<NewItem>),
    Cancel,
}

pub struct AddItemDialog {
    pub form: Form,
    apps: Vec<AppEntry>,
    terminal: String,
    pub icons_due: bool,
}

/// `app`'s command line, empty for an entry Reprise refuses to run.
pub fn command_for(app: &AppEntry, terminal: &str) -> String {
    apps::command_line(&launch_args(app, terminal))
}

/// The arguments that run `app`, none for an entry Reprise refuses to run.
fn launch_args(app: &AppEntry, terminal: &str) -> Vec<String> {
    (apps::launch_argv(app, terminal).unwrap_or_default().iter())
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// Programs that run the command after them (or open what follows): a command of one of these
/// alone says nothing of the program it runs. The terminals [`apps::command_form`] knows count too.
const LAUNCHERS: &[&str] = &[
    "flatpak",
    "snap",
    "env",
    "sh",
    "bash",
    "dash",
    "zsh",
    "gtk-launch",
    "xdg-open",
    "gio",
    "pkexec",
];

/// `arg` without its folder.
fn base(arg: &str) -> &str {
    arg.rsplit('/').next().unwrap_or_default()
}

/// The executable `command` starts, without its folder.
fn program(command: &str) -> String {
    let (program, _) = apps::exec_program_and_rest(command);
    base(&program).to_string()
}

/// Each program's row in the list: its name, and after a name another row shares, the program
/// it runs, or its desktop entry's id when that is shared too.
fn row_labels(apps: &[AppEntry]) -> Vec<String> {
    let runs: Vec<String> = apps.iter().map(|a| program(&a.exec_line)).collect();
    let mut names: HashMap<&str, usize> = HashMap::new();
    let mut named_runs: HashMap<(&str, &str), usize> = HashMap::new();
    for (a, run) in apps.iter().zip(&runs) {
        *names.entry(&a.name).or_default() += 1;
        *named_runs.entry((&a.name, run)).or_default() += 1;
    }
    (apps.iter().zip(&runs))
        .map(|(a, run)| {
            if names[a.name.as_str()] < 2 {
                return a.name.clone();
            }
            let source = if named_runs[&(a.name.as_str(), run.as_str())] < 2 {
                run.clone()
            } else {
                a.id.stem().to_string()
            };
            tr!(
                "additem-name-and-source",
                name = a.name.as_str(),
                source = source
            )
        })
        .collect()
}

/// The listed program `command` runs, for its icon. The program whose command line (field
/// codes dropped, or as its terminal runs it) starts the most of `command`'s arguments wins;
/// a launcher alone ([`LAUNCHERS`], a terminal) matches only itself. With none, the one program
/// starting the same executable, unless that is a launcher. A tie matches none.
fn program_for<'a>(apps: &'a [AppEntry], command: &str, terminal: &str) -> Option<&'a AppEntry> {
    let typed = apps::exec_argv(command);
    let first = base(typed.first()?);
    let launcher = |name: &str| {
        LAUNCHERS.contains(&name)
            || apps::command_form(name).is_some()
            || apps::terminal_argv(terminal)
                .first()
                .is_some_and(|t| base(&t.to_string_lossy()) == name)
    };
    let starts = |argv: &[String]| {
        let (head, rest) = argv.split_first()?;
        let whole = argv.len() == typed.len();
        let takes = argv.len() <= typed.len()
            && base(head) == first
            && typed[1..argv.len()] == *rest
            && (whole || !rest.is_empty() || !launcher(first));
        takes.then_some(argv.len())
    };
    let reach = |a: &AppEntry| {
        let run = starts(&apps::exec_argv(&a.exec_line));
        let in_terminal = a
            .terminal
            .then(|| launch_args(a, terminal))
            .and_then(|argv| starts(&argv));
        run.max(in_terminal)
    };
    let reaches: Vec<Option<usize>> = apps.iter().map(reach).collect();
    let only = |hits: Vec<&'a AppEntry>| match hits.as_slice() {
        [one] => Some(*one),
        _ => None,
    };
    if let Some(best) = reaches.iter().flatten().max() {
        return only(
            (apps.iter().zip(&reaches))
                .filter(|(_, r)| *r == &Some(*best))
                .map(|(a, _)| a)
                .collect(),
        );
    }
    if launcher(first) {
        return None;
    }
    only(
        apps.iter()
            .filter(|a| program(&a.exec_line) == first)
            .collect(),
    )
}

impl AddItemDialog {
    /// nothing picked and both fields empty. Only the shown ones are
    /// listed: the app index also holds NoDisplay entries, which open
    /// files but are not started on their own.
    pub fn new(mut apps: Vec<AppEntry>, terminal: &str) -> AddItemDialog {
        apps.retain(|a| a.shown);
        let rows = row_labels(&apps);
        let mut items = vec![
            Item::label(
                "intro",
                Rect::new(MARGIN, MARGIN, ROWS.inner_w(), 13),
                &tr!("additem-pick-a-program-or-type-a"),
            ),
            Item::new(
                PROGRAMS,
                LIST,
                Control::ListBox {
                    list: ListBox::new(rows, None),
                    icons: Vec::new(),
                },
            ),
            ROWS.label("name_l", ROW_Y[0], &tr!("additem-name")),
            ROWS.edit(NAME, ROW_Y[0], "", true),
            ROWS.label("command_l", ROW_Y[1], &tr!("additem-command")),
            ROWS.edit(COMMAND, ROW_Y[1], "", true),
        ];
        items.extend(ROWS.ok_cancel(OK, CANCEL));
        let mut d = AddItemDialog {
            form: Form::new(items),
            apps,
            terminal: terminal.to_string(),
            icons_due: true,
        };
        d.sync();
        d
    }

    pub fn set_icons(&mut self, get: &mut dyn FnMut(&str) -> Option<Canvas>) {
        let icons = self
            .apps
            .iter()
            .map(|a| get(a.icon.as_deref().unwrap_or(GENERIC_ICON)))
            .collect();
        if let Some(Control::ListBox { icons: at, .. }) =
            self.form.item_mut(PROGRAMS).map(|i| &mut i.control)
        {
            *at = icons;
        }
        self.icons_due = false;
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(PROGRAMS) => {
                if let Some(app) = self.picked() {
                    let (name, cmd) = (app.name.clone(), command_for(app, &self.terminal));
                    self.set_field(NAME, &name);
                    self.set_field(COMMAND, &cmd);
                }
                self.sync();
                Outcome::Redraw
            }
            form::Event::Changed(_) => {
                self.sync();
                Outcome::Redraw
            }
            form::Event::Pressed(OK) | form::Event::Default => match self.value() {
                Some(v) => Outcome::Accept(Box::new(v)),
                None => Outcome::None,
            },
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    pub fn value(&self) -> Option<NewItem> {
        let name = self.field(NAME).trim();
        let command = self.field(COMMAND).trim();
        if name.is_empty() || command.is_empty() {
            return None;
        }
        let app = self
            .picked()
            .filter(|a| command_for(a, &self.terminal) == command);
        let icon = (app.or_else(|| program_for(&self.apps, command, &self.terminal)))
            .and_then(|a| a.icon.clone());
        Some(NewItem {
            name: name.to_string(),
            command: command.to_string(),
            icon,
            app: app.cloned(),
        })
    }

    fn picked(&self) -> Option<&AppEntry> {
        match self.form.item(PROGRAMS).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => self.apps.get(list.selected?),
            _ => None,
        }
    }

    fn field(&self, id: &str) -> &str {
        self.form.edit_text(id)
    }

    fn set_field(&mut self, id: &str, text: &str) {
        if let Some(Control::Edit { edit, first, .. }) =
            self.form.item_mut(id).map(|i| &mut i.control)
        {
            *edit = TextEdit::new(text, false);
            first.set(0);
        }
    }

    fn sync(&mut self) {
        let valid = self.value().is_some();
        let focused = self.form.focus() == self.form.index_of(OK);
        self.form.set_enabled(OK, valid);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid {
            self.form.focus_edge(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::textedit::EditKey;

    fn app(name: &str, exec: &str, terminal: bool) -> AppEntry {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon={}\nTerminal={terminal}\n",
            name.to_lowercase()
        );
        apps::parse_desktop(
            &text,
            &format!("{}.desktop", name.to_lowercase()).parse().unwrap(),
        )
        .unwrap()
    }

    fn dialog() -> AddItemDialog {
        AddItemDialog::new(
            vec![app("Editor", "gedit %U", false), app("Top", "htop", true)],
            "foot",
        )
    }

    fn pick(d: &mut AddItemDialog, i: usize) -> Outcome {
        if let Some(Control::ListBox { list, .. }) =
            d.form.item_mut(PROGRAMS).map(|i| &mut i.control)
        {
            list.selected = Some(i);
        }
        d.event(form::Event::Changed(PROGRAMS))
    }

    fn typed(d: &mut AddItemDialog, id: &str, text: &str) -> Outcome {
        d.form.focus_id(id);
        let ev = d.form.key(form::Key::Edit(EditKey::Insert(text.into())));
        d.event(ev)
    }

    #[test]
    fn a_picked_program_fills_the_name_and_its_command() {
        let mut d = dialog();
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::None,
            "OK waits for both fields"
        );
        pick(&mut d, 0);
        let v = d.value().unwrap();
        assert_eq!((v.name.as_str(), v.command.as_str()), ("Editor", "gedit"));
        assert_eq!(v.icon.as_deref(), Some("editor"));
        assert_eq!(v.app.map(|a| a.id), Some("editor.desktop".parse().unwrap()));
        pick(&mut d, 1);
        assert_eq!(
            d.value().unwrap().command,
            "foot -e htop",
            "in the terminal"
        );
    }

    #[test]
    fn a_command_of_ones_own_drops_the_program_and_wears_its_programs_icon() {
        let mut d = dialog();
        pick(&mut d, 0);
        typed(&mut d, COMMAND, " --new-window");
        let v = d.value().unwrap();
        assert_eq!(v.command, "gedit --new-window");
        assert_eq!(v.app, None);
        assert_eq!(v.icon.as_deref(), Some("editor"), "Editor runs gedit");
        let mut d = dialog();
        typed(&mut d, NAME, "Plans");
        typed(&mut d, COMMAND, "/usr/bin/htop plans.txt");
        assert_eq!(d.value().unwrap().icon.as_deref(), Some("top"));
        let mut d = dialog();
        typed(&mut d, NAME, "Files");
        typed(&mut d, COMMAND, "nautilus");
        let Outcome::Accept(v) = d.event(form::Event::Pressed(OK)) else {
            panic!("OK takes it");
        };
        assert_eq!(v.command, "nautilus");
        assert_eq!(v.icon, None, "no program runs nautilus");
    }

    fn icon_of(apps: &[AppEntry], command: &str) -> Option<String> {
        program_for(apps, command, "foot").and_then(|a| a.icon.clone())
    }

    #[test]
    fn a_launched_command_takes_the_icon_of_the_program_it_launches_and_no_other() {
        let apps = [
            app("Kalk", "flatpak run org.kde.kalk", false),
            app(
                "Firefox",
                "flatpak run --branch=stable org.mozilla.firefox %u",
                false,
            ),
            app("Top", "htop", true),
            app("Foot", "foot", false),
            app("Editor", "gedit --standalone %U", false),
        ];
        let icon = |c| icon_of(&apps, c);
        assert_eq!(
            icon("flatpak run org.kde.kalk --foo").as_deref(),
            Some("kalk")
        );
        assert_eq!(
            icon("/usr/bin/flatpak run org.kde.kalk").as_deref(),
            Some("kalk")
        );
        assert_eq!(icon("flatpak run org.gnome.Maps"), None, "another flatpak");
        assert_eq!(icon("flatpak"), None);
        assert_eq!(
            icon("foot -e htop --tree").as_deref(),
            Some("top"),
            "in the terminal"
        );
        assert_eq!(
            icon("foot -e nvim"),
            None,
            "the terminal alone runs something else"
        );
        assert_eq!(icon("foot").as_deref(), Some("foot"));
        assert_eq!(icon("env FOO=1 gedit"), None);
        assert_eq!(icon("sh -c gedit"), None);
        assert_eq!(icon("gtk-launch kalk"), None);
        assert_eq!(icon("xdg-open notes.txt"), None);
        assert_eq!(
            icon("gedit notes.txt").as_deref(),
            Some("editor"),
            "the one program starting gedit"
        );
    }

    #[test]
    fn the_program_starting_most_of_a_command_wins_and_a_tie_matches_none() {
        let mut display = app("Display", "reprise-settings --page display", false);
        display.id = "display.desktop".parse().unwrap();
        let apps = [
            display,
            app("Sound", "reprise-settings --page sound", false),
            app("Twin", "twin --x", false),
            app("Double", "twin --x", false),
        ];
        let icon = |c| icon_of(&apps, c);
        assert_eq!(
            icon("reprise-settings --page display --raise").as_deref(),
            Some("display")
        );
        assert_eq!(icon("reprise-settings"), None, "two programs start it");
        assert_eq!(icon("twin --x"), None, "a tie");
        assert_eq!(icon("twin"), None, "two programs start it");
    }

    #[test]
    fn programs_sharing_a_name_show_what_sets_them_apart() {
        let mut flatpak = app("Calculator", "flatpak run org.gnome.Calculator", false);
        flatpak.id = "org.gnome.Calculator.desktop".parse().unwrap();
        let mut kalk = app("Calculator", "flatpak run org.kde.kalk", false);
        kalk.id = "org.kde.kalk.desktop".parse().unwrap();
        let d = AddItemDialog::new(
            vec![
                app("Calculator", "/usr/bin/reprise-calc", false),
                flatpak,
                kalk,
                app("Editor", "gedit %U", false),
            ],
            "foot",
        );
        let Some(Control::ListBox { list, .. }) = d.form.item(PROGRAMS).map(|i| &i.control) else {
            panic!("the program list");
        };
        assert_eq!(
            list.items,
            [
                "Calculator (reprise-calc)",
                "Calculator (org.gnome.Calculator)",
                "Calculator (org.kde.kalk)",
                "Editor",
            ]
        );
    }

    #[test]
    fn a_nodisplay_entry_is_not_listed() {
        let helper = apps::parse_desktop_any(
            "[Desktop Entry]\nType=Application\nName=Helper\nExec=helper %f\nNoDisplay=true\n",
            &"helper.desktop".parse().unwrap(),
        )
        .unwrap();
        let mut d = AddItemDialog::new(
            vec![
                app("Editor", "gedit %U", false),
                helper,
                app("Top", "htop", false),
            ],
            "foot",
        );
        let Some(Control::ListBox { list, .. }) = d.form.item(PROGRAMS).map(|i| &i.control) else {
            panic!("the program list");
        };
        assert_eq!(list.items.len(), 2);
        pick(&mut d, 1);
        assert_eq!(d.value().unwrap().name, "Top");
    }

    #[test]
    fn everything_sits_inside_the_client() {
        let d = dialog();
        for i in &d.form.items {
            let r = i.rect;
            assert!(
                r.x >= 0 && r.y >= 0 && r.right() <= CLIENT.0 && r.bottom() <= CLIENT.1,
                "{} at {r:?}",
                i.id
            );
        }
        assert_eq!(d.form.item(OK).unwrap().rect, Rect::new(172, 284, 75, 23));
    }
}
