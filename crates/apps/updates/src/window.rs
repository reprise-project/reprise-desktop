//! Software Updates window: a checked list of updates grouped by source
//! (absent sources have no group), install progress, and Check Now /
//! Install / Close, with Restart Now beside Install or in its place while a restart waits. Unchecked updates stay unchecked across later checks.
//!
//! The [`ListView`] is hosted beside the form; focus runs from the list
//! through the form's tab stops and back.

use std::collections::BTreeSet;

use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listview::{self, Column, Group, ListView, Row};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::look::Paint;
use reprisekit::look::widgets::draw_running_progress;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{TextUnits, Theme};
use reprisekit::{kit_tr, tr};

use crate::model::{self, Phase, Restart, Update};

pub const CLIENT: (i32, i32) = (520, 400);

const MARGIN: i32 = 12;
const ICON: Rect = Rect::new(MARGIN, 12, 32, 32);
const MSG_X: i32 = 56;
const MSG_W: i32 = CLIENT.0 - MSG_X - MARGIN;
const MSG_LINES: usize = 3;
pub const LIST: Rect = Rect::new(MARGIN, 60, CLIENT.0 - 2 * MARGIN, 228);
fn columns() -> [(String, i32); 3] {
    [
        (tr!("column-name"), 214),
        (tr!("column-version"), 132),
        (tr!("column-type"), 128),
    ]
}
const ABOUT_Y: i32 = 296;
const PROGRESS_Y: i32 = 318;
const BAR: Rect = Rect::new(MARGIN, 336, CLIENT.0 - 2 * MARGIN, 16);
const BTN_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const CHECK_W: i32 = 90;
const CLOSE_X: i32 = CLIENT.0 - MARGIN - BUTTON_W;
const ACT_W: i32 = 90;
const ACT_X: i32 = CLOSE_X - BUTTON_GAP - ACT_W;
const RESTART_X: i32 = ACT_X - BUTTON_GAP - ACT_W;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Check,
    Install,
    Restart,
    Close,
}

pub struct Window {
    pub form: Form,
    list: ListView,
    rows: Vec<Update>,
    unchecked: BTreeSet<String>,
    list_focus: bool,
    act: Outcome,
    /// Restart Now sits beside Install while a restart waits and there are updates to install.
    restart_beside: bool,
    /// The last scheduled check fetched nothing on a metered connection.
    pub skipped: bool,
    /// The 100% px [`Window::fit`] took off the list's height.
    cut: i32,
}

fn button(label: &str, enabled: bool, default: bool) -> Control {
    Control::Button {
        label: label.into(),
        enabled,
        default,
    }
}

impl Window {
    pub fn new(icon: Option<Canvas>) -> Window {
        let items = vec![
            Item::picture("icon", ICON, icon),
            Item::new(
                "message",
                Rect::new(MSG_X, 14, MSG_W, LINE_H * MSG_LINES as i32),
                Control::Lines(Vec::new()),
            ),
            Item::label("about", Rect::new(MARGIN, ABOUT_Y, LIST.width, LINE_H), ""),
            Item::label(
                "progress",
                Rect::new(MARGIN, PROGRESS_Y, LIST.width, LINE_H),
                "",
            ),
            Item::new(
                "check",
                Rect::new(MARGIN, BTN_Y, CHECK_W, BUTTON_H),
                button(&tr!("check-now"), true, false),
            ),
            Item::new(
                "restart",
                Rect::new(RESTART_X, BTN_Y, ACT_W, BUTTON_H),
                Control::Blank,
            ),
            Item::new(
                "act",
                Rect::new(ACT_X, BTN_Y, ACT_W, BUTTON_H),
                button(&tr!("install"), false, true),
            ),
            Item::new(
                "close",
                Rect::new(CLOSE_X, BTN_Y, BUTTON_W, BUTTON_H),
                button(&kit_tr!("close"), true, false),
            ),
        ];
        let mut form = Form::new(items);
        form.set_focus(None);
        let band_y = BTN_Y - form::BAND_ABOVE;
        form.band = Some(Rect::new(0, band_y, CLIENT.0, CLIENT.1 - band_y));
        Window {
            form,
            list: ListView {
                columns: columns().iter().map(|(t, w)| Column::new(t, *w)).collect(),
                checks: Some(Vec::new()),
                ..ListView::default()
            },
            rows: Vec::new(),
            unchecked: BTreeSet::new(),
            list_focus: true,
            act: Outcome::None,
            restart_beside: false,
            skipped: false,
            cut: 0,
        }
    }

    /// Lay the window out in a client `height` px tall at `units`: held shorter than
    /// [`CLIENT`] asks, the list gives up the difference and the rows under it move up. A
    /// window not yet configured has height 0 and keeps its layout.
    pub fn fit(&mut self, height: i32, units: TextUnits) {
        if height <= 0 {
            return;
        }
        let cut = (CLIENT.1 - units.within(height)).clamp(0, LIST.height);
        let by = cut - self.cut;
        if by == 0 {
            return;
        }
        self.cut = cut;
        for id in ["about", "progress", "check", "restart", "act", "close"] {
            if let Some(item) = self.form.item_mut(id) {
                item.rect.y -= by;
            }
        }
        if let Some(band) = &mut self.form.band {
            band.y -= by;
        }
    }

    pub fn set_icon(&mut self, icon: Canvas) {
        self.form.set_picture("icon", icon);
    }

    fn bar(&self) -> Rect {
        Rect {
            y: BAR.y - self.cut,
            ..BAR
        }
    }

    /// The list's rect at the text size the form was last drawn at.
    fn list_rect(&self) -> Rect {
        self.form.units().rect(Rect {
            height: LIST.height - self.cut,
            ..LIST
        })
    }

    fn selected(&self) -> Option<&Update> {
        self.list.selection.focus.and_then(|i| self.rows.get(i))
    }

    pub fn wanted(&self, u: &Update) -> bool {
        !self.unchecked.contains(&u.key())
    }

    /// Check the updates with these keys.
    pub fn pick(&mut self, keys: &[String]) {
        for k in keys {
            self.unchecked.remove(k);
        }
        if let Some(checks) = &mut self.list.checks {
            for (c, u) in checks.iter_mut().zip(&self.rows) {
                *c = !self.unchecked.contains(&u.key());
            }
        }
    }

    #[cfg(test)]
    fn checked(&self) -> Vec<Update> {
        self.rows
            .iter()
            .filter(|u| self.wanted(u))
            .cloned()
            .collect()
    }

    /// Refill the list from `updates`, keeping checks and the selection where the update remains.
    fn fill(&mut self, updates: &[Update], cm: &ControlMetrics) {
        let keep = self.selected().map(Update::key);
        self.rows = updates.to_vec();
        let keys: BTreeSet<String> = self.rows.iter().map(Update::key).collect();
        self.unchecked.retain(|k| keys.contains(k));
        self.list.rows = self
            .rows
            .iter()
            .map(|u| Row {
                icon: None,
                cells: vec![u.name.clone(), u.version_cell(), u.type_cell()],
            })
            .collect();
        self.list.checks = Some(
            self.rows
                .iter()
                .map(|u| !self.unchecked.contains(&u.key()))
                .collect(),
        );
        self.list.groups = Vec::new();
        for (i, u) in self.rows.iter().enumerate() {
            let g = u.origin.group();
            if i == 0 || self.rows[i - 1].origin.group() != g {
                self.list.groups.push(Group {
                    title: g.title(),
                    first: i,
                });
            }
        }
        let at = keep
            .and_then(|k| self.rows.iter().position(|u| u.key() == k))
            .or((!self.rows.is_empty()).then_some(0));
        let lay = listview::layout(&self.list, self.list_rect(), cm);
        self.list.top = self.list.top.min(self.list.slots().saturating_sub(1));
        self.list.select(at, &lay);
    }

    /// Refresh from `phase` and `updates`, wrapping the message as `forms` draws it. While
    /// `held`, the list predates the install that just ended, so Install stays greyed.
    pub fn sync(
        &mut self,
        phase: &Phase,
        updates: &[Update],
        held: bool,
        text: &TextRenderer,
        forms: &Theme,
    ) {
        if self.rows != updates {
            self.fill(updates, &forms.controls());
        }
        let picked = self.rows.iter().filter(|u| self.wanted(u)).count();
        let headline = model::headline(phase, updates, picked);
        let (w, px) = (forms.text.len(MSG_W), forms.fonts.size_px);
        let lines = reprisekit::text::wrap(text, &headline, w, px);
        let lang = lines.first().and_then(|l| l.lang);
        let lines: Vec<String> = lines
            .into_iter()
            .take(MSG_LINES)
            .map(String::from)
            .collect();
        self.form.set_lines_in("message", &lines, lang);
        self.list.focus_ring = self.list_focus;
        let about = self.selected().map(Update::about).unwrap_or_default();
        self.form.set_text("about", &about);
        self.form
            .set_text("progress", &model::progress_line(phase, self.skipped));

        let busy = phase.busy();
        self.form.set_enabled("check", !busy);
        let restart = matches!(
            phase,
            Phase::Installed(Restart::System) | Phase::RestartDue(_)
        );
        let install = !busy && !held && picked > 0;
        let (label, act, enabled) = if restart && !install {
            (tr!("restart-now"), Outcome::Restart, true)
        } else {
            (tr!("install"), Outcome::Install, install)
        };
        if let Some(item) = self.form.item_mut("act") {
            item.control = button(&label, enabled, true);
        }
        self.restart_beside = restart && install;
        let beside = if self.restart_beside {
            button(&tr!("restart-now"), true, false)
        } else {
            Control::Blank
        };
        if let Some(item) = self.form.item_mut("restart") {
            item.control = beside;
        }
        if !self.restart_beside && self.form.focus() == self.form.index_of("restart") {
            self.focus_list(true);
        }
        self.act = if enabled { act } else { Outcome::None };
    }

    fn flipped(&mut self, i: usize) {
        let on = self
            .list
            .checks
            .as_ref()
            .and_then(|c| c.get(i))
            .copied()
            .unwrap_or(true);
        if let Some(u) = self.rows.get(i) {
            if on {
                self.unchecked.remove(&u.key());
            } else {
                self.unchecked.insert(u.key());
            }
        }
    }

    fn focus_list(&mut self, on: bool) {
        self.list_focus = on;
        self.list.focus_ring = on;
        if on {
            self.form.set_focus(None);
        }
    }

    /// A pointer event, if the list takes it.
    pub fn list_pointer(&mut self, ev: listview::Input, cm: &ControlMetrics) -> Option<Outcome> {
        let list = self.list_rect();
        let lay = listview::layout(&self.list, list, cm);
        let took = self.list.pointer(ev, &lay, list, true)?;
        if matches!(ev, listview::Input::Press(..)) {
            self.focus_list(true);
        }
        Some(self.took(took))
    }

    /// A key, if the list takes it.
    pub fn list_key(&mut self, key: &form::Key, cm: &ControlMetrics) -> Option<Outcome> {
        if let form::Key::Tab { back } = *key {
            if self.list_focus {
                self.focus_list(false);
                self.form.focus_edge(back);
            } else if !self.form.tab_no_wrap(back) {
                self.focus_list(true);
            }
            return Some(Outcome::Redraw);
        }
        if !self.list_focus {
            return None;
        }
        let lay = listview::layout(&self.list, self.list_rect(), cm);
        let took = self.list.key(key, &lay, true)?;
        Some(self.took(took))
    }

    fn took(&mut self, took: listview::Took) -> Outcome {
        match took {
            listview::Took::Same => Outcome::None,
            listview::Took::Moved => Outcome::Redraw,
            listview::Took::Toggled(i) => {
                self.flipped(i);
                Outcome::Redraw
            }
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        if self.form.focus().is_some() {
            self.focus_list(false);
        }
        match ev {
            form::Event::Pressed("check") => Outcome::Check,
            form::Event::Pressed("restart") if self.restart_beside => Outcome::Restart,
            form::Event::Pressed("act") | form::Event::Default => {
                std::mem::replace(&mut self.act, Outcome::None)
            }
            form::Event::Pressed("close") | form::Event::Cancel => Outcome::Close,
            form::Event::Changed(_) | form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    pub fn access(&self, tree: &mut Tree, text: &TextRenderer, px: u32, cm: &ControlMetrics) {
        let focus = self.form.access(tree, ROOT, text, px);
        let lay = listview::layout(&self.list, self.list_rect(), cm);
        let row = self.list.access(&lay, tree, ROOT, "updates", &tr!("list"));
        if let Some(f) = if self.list_focus { Some(row) } else { focus } {
            tree.set_focus(f);
        }
    }

    /// A reader's ScrollIntoView on an update out of view scrolls it in; Focus on a button
    /// takes the keyboard from the list. True when the window changed.
    pub fn reader(
        &mut self,
        act: repriseapp::Reader,
        text: &TextRenderer,
        px: u32,
        cm: &ControlMetrics,
    ) -> bool {
        match act {
            repriseapp::Reader::Reveal { row, .. } => {
                let lay = listview::layout(&self.list, self.list_rect(), cm);
                self.list.reveal(row, &lay)
            }
            repriseapp::Reader::Focus((x, y)) => {
                let moved = self.form.focus_at(x, y, text, px) != form::Event::None;
                if moved {
                    self.focus_list(false);
                }
                moved
            }
        }
    }

    /// The form draws with `forms`, the list with `theme`'s controls.
    pub fn draw(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        theme: &Theme,
        forms: &Theme,
        phase: &Phase,
    ) {
        let paint = Paint {
            s: 1,
            ..forms.paint()
        };
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(c, text, &paint, &self.form, true, forms.fonts.size_px);
        let lay = listview::layout(&self.list, self.list_rect(), &theme.controls());
        let list_paint = self.form.on_content(&Paint {
            s: 1,
            ..theme.paint()
        });
        listview::draw(
            c,
            text,
            &list_paint,
            &self.list,
            &lay,
            None,
            theme.fonts.size_px,
        );
        if let Phase::Installing { fraction, .. } = phase {
            let bar = forms.text.rect(self.bar());
            draw_running_progress(c, &paint, bar, fraction.unwrap_or(0.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Install, Kind, Origin};
    use reprisekit::controls::listview::Input as ListInput;
    use reprisekit::theme::FontConfig;

    fn update(name: &str) -> Update {
        Update {
            id: format!("{name};2;x86_64;core"),
            name: name.into(),
            current: String::new(),
            version: "2".into(),
            summary: format!("the {name} package"),
            kind: Kind::Normal,
            origin: Origin::Package,
        }
    }

    fn label(w: &Window, id: &str) -> String {
        match w.form.item(id).map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            Some(Control::Button { label, .. }) => label.clone(),
            other => panic!("{id} is {other:?}"),
        }
    }

    fn message(w: &Window) -> String {
        match w.form.item("message").map(|i| &i.control) {
            Some(Control::Lines(lines)) => lines.join(" "),
            other => panic!("message is {other:?}"),
        }
    }

    fn enabled(w: &Window, id: &str) -> bool {
        matches!(
            w.form.item(id).map(|i| &i.control),
            Some(Control::Button { enabled: true, .. })
        )
    }

    struct Env {
        text: TextRenderer,
        theme: Theme,
    }

    impl Env {
        fn new() -> Env {
            Env {
                text: TextRenderer::load(&FontConfig::default()),
                theme: Theme::default(),
            }
        }
        fn sync(&self, w: &mut Window, phase: &Phase, ups: &[Update]) {
            w.sync(phase, ups, false, &self.text, &self.theme);
        }
    }

    /// Two packages, a Flatpak app and runtime, a snap, a device's firmware.
    fn mixed() -> Vec<Update> {
        let mut ups = vec![
            update("bash"),
            update("zlib"),
            Update {
                id: "app/org.example.Editor/x86_64/stable".into(),
                name: "Editor".into(),
                current: "2.1".into(),
                version: "2.2".into(),
                summary: "from flathub".into(),
                origin: Origin::App(Install::User),
                ..update("Editor")
            },
            Update {
                id: "runtime/org.example.Platform/x86_64/24".into(),
                name: "Platform".into(),
                version: "24".into(),
                summary: "from flathub".into(),
                origin: Origin::Runtime(Install::System),
                ..update("Platform")
            },
            Update {
                id: "core24".into(),
                name: "core24".into(),
                current: "20250504".into(),
                version: "20261106".into(),
                summary: "from Canonical, 66.5 MB to download".into(),
                origin: Origin::Snap,
                ..update("core24")
            },
            Update {
                id: "08d460be".into(),
                name: "Integrated Webcam".into(),
                current: "1.2.2".into(),
                version: "1.2.4".into(),
                summary: "Fixes the picture going dark in low light.".into(),
                origin: Origin::Firmware,
                ..update("cam")
            },
        ];
        model::sort(&mut ups);
        ups
    }

    /// The window fits its text in every phase under every interface and text size.
    #[test]
    fn the_window_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, forms, text| {
            let ups = mixed();
            [
                Phase::Unchecked,
                Phase::Checking,
                Phase::Ready,
                Phase::Installing {
                    fraction: Some(0.4),
                    doing: "Downloading Integrated Webcam".into(),
                    request: Some("Unplug the camera and plug it back in.".into()),
                },
                Phase::Installed(Restart::System),
                Phase::RestartDue(crate::restart::Due::System),
                Phase::Failed("The package manager is busy.".into()),
            ]
            .into_iter()
            .map(|phase| {
                let mut w = Window::new(None);
                w.sync(&phase, &ups, false, text, forms);
                (format!("{phase:?}"), w.form)
            })
            .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn install_is_there_only_with_checked_updates_and_nothing_running() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None);
        env.sync(&mut w, &Phase::Ready, &[]);
        assert!(!enabled(&w, "act"));
        assert_eq!(w.event(form::Event::Default), Outcome::None);

        let ups = [update("bash"), update("zlib")];
        env.sync(&mut w, &Phase::Ready, &ups);
        assert!(enabled(&w, "act"));
        assert_eq!(label(&w, "about"), "Update: the bash package");
        assert_eq!(w.event(form::Event::Pressed("act")), Outcome::Install);

        assert!(message(&w).starts_with("2 updates are available"));

        w.list_key(&form::Key::Space, &cm);
        env.sync(&mut w, &Phase::Ready, &ups);
        assert!(message(&w).starts_with("1 of 2 updates selected."));
        assert!(enabled(&w, "act"));
        w.list_key(&form::Key::Down, &cm);
        w.list_key(&form::Key::Space, &cm);
        env.sync(&mut w, &Phase::Ready, &ups);
        assert!(w.checked().is_empty());
        assert!(message(&w).starts_with("0 of 2 updates selected."));
        assert!(!enabled(&w, "act"));

        let installing = Phase::Installing {
            fraction: Some(0.5),
            doing: "Installing bash".into(),
            request: None,
        };
        env.sync(&mut w, &installing, &ups);
        assert!(!enabled(&w, "act"));
        assert!(!enabled(&w, "check"));
        assert_eq!(label(&w, "progress"), "Installing bash (50%)");
    }

    #[test]
    fn a_restart_puts_restart_now_beside_install_or_in_its_place_with_nothing_to_install() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        for phase in [
            Phase::Installed(Restart::System),
            Phase::RestartDue(crate::restart::Due::Reprise),
        ] {
            let mut w = Window::new(None);
            env.sync(&mut w, &phase, &[update("bash")]);
            assert_eq!(label(&w, "act"), "&Install");
            assert_eq!(label(&w, "restart"), "&Restart Now");
            assert!(enabled(&w, "restart"));
            assert!(message(&w).contains("1 update selected"), "{}", message(&w));
            assert_eq!(w.event(form::Event::Default), Outcome::Install);
            assert_eq!(w.event(form::Event::Pressed("restart")), Outcome::Restart);

            w.list_key(&form::Key::Space, &cm);
            env.sync(&mut w, &phase, &[update("bash")]);
            assert_eq!(label(&w, "act"), "&Restart Now");
            assert_eq!(
                w.form.item("restart").map(|i| &i.control),
                Some(&Control::Blank)
            );
            assert_eq!(w.event(form::Event::Pressed("restart")), Outcome::None);
            assert_eq!(w.event(form::Event::Default), Outcome::Restart);
        }
    }

    #[test]
    fn the_selection_follows_its_update_when_the_list_changes() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None);
        env.sync(&mut w, &Phase::Ready, &[update("a"), update("b")]);
        w.list_key(&form::Key::Down, &cm);
        env.sync(&mut w, &Phase::Ready, &[update("b"), update("c")]);
        assert_eq!(w.selected().map(|u| u.name.as_str()), Some("b"));
    }

    #[test]
    fn each_source_gets_a_heading_and_an_unchecked_update_stays_unchecked() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None);
        let ups = mixed();
        env.sync(&mut w, &Phase::Ready, &ups);
        let heads: Vec<(&str, usize)> = w
            .list
            .groups
            .iter()
            .map(|g| (g.title.as_str(), g.first))
            .collect();
        assert_eq!(
            heads,
            [
                ("System packages", 0),
                ("Flatpak", 2),
                ("Snaps", 4),
                ("Firmware", 5)
            ]
        );
        assert_eq!(
            w.list.rows[4].cells,
            ["core24", "20250504 → 20261106", "Update"]
        );
        assert_eq!(
            w.list.rows[5].cells,
            ["Integrated Webcam", "1.2.2 → 1.2.4", "Update"]
        );
        assert_eq!(w.list.rows[2].cells[2], "Application (user)");
        assert_eq!(w.list.rows[3].cells[2], "Runtime (system)");

        let lay = listview::layout(&w.list, LIST, &cm);
        let b = w.list.check_rect(&lay, 3);
        let (x, y) = (b.x + b.width / 2, b.y + b.height / 2);
        w.list_pointer(ListInput::Press(x, y), &cm);
        w.list_pointer(ListInput::Release(x, y), &cm);
        assert_eq!(w.checked().len(), 5);
        assert!(w.checked().iter().all(|u| u.name != "Platform"));

        let mut more = ups.clone();
        more.push(update("curl"));
        model::sort(&mut more);
        env.sync(&mut w, &Phase::Ready, &more);
        let names: Vec<String> = w.checked().into_iter().map(|u| u.name).collect();
        assert_eq!(
            names,
            [
                "bash",
                "curl",
                "zlib",
                "Editor",
                "core24",
                "Integrated Webcam"
            ]
        );
    }

    #[test]
    fn a_row_a_picked_update_needs_is_checked_again() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None);
        let ups = mixed();
        env.sync(&mut w, &Phase::Ready, &ups);
        let lay = listview::layout(&w.list, LIST, &cm);
        let b = w.list.check_rect(&lay, 3);
        let (x, y) = (b.x + b.width / 2, b.y + b.height / 2);
        w.list_pointer(ListInput::Press(x, y), &cm);
        w.list_pointer(ListInput::Release(x, y), &cm);
        assert!(!w.wanted(&ups[3]));

        w.pick(&[ups[3].key()]);
        assert!(w.wanted(&ups[3]));
        assert_eq!(
            w.list.checks.as_ref().map(|c| c[3]),
            Some(true),
            "its box is checked"
        );
        assert_eq!(w.checked().len(), ups.len());
    }

    #[test]
    fn at_150_percent_the_list_and_its_rows_grow() {
        let env = Env::new();
        let forms = env.theme.with_text_size(150);
        let cm = forms.controls();
        assert_eq!(cm.list_row, forms.text.len(listview::ROW_H));
        let mut w = Window::new(None);
        w.form.drawn_with(&forms.paint());
        w.sync(
            &Phase::Ready,
            &[update("a"), update("b")],
            false,
            &env.text,
            &forms,
        );
        let grown = forms.text.rect(LIST);
        assert_eq!(w.list_rect(), grown);
        let lay = listview::layout(&w.list, grown, &cm);
        let widths: Vec<i32> = w.list.columns.iter().map(|c| lay.col_w(c)).collect();
        assert_eq!(widths, [331, 204, 198], "the columns grow with the text");
        let b = w.list.check_rect(&lay, 1);
        let (x, y) = (b.x + b.width / 2, b.y + b.height / 2);
        w.list_pointer(ListInput::Press(x, y), &cm);
        w.list_pointer(ListInput::Release(x, y), &cm);
        assert_eq!(
            w.checked().len(),
            1,
            "the second row's box sits in the grown list"
        );
    }

    /// At 200% scale a 960x540 output leaves the window a 466 px tall client.
    #[test]
    fn a_client_held_shorter_than_asked_keeps_the_buttons_inside_and_shrinks_the_list() {
        let env = Env::new();
        let height = 466;
        for pct in [125, 150] {
            let forms = env.theme.with_text_size(pct);
            let asked = forms.text.size(CLIENT);
            assert!(asked.1 > height, "{pct}% text asks for {asked:?}");
            let mut w = Window::new(None);
            w.fit(height, forms.text);
            w.sync(&Phase::Ready, &mixed(), false, &env.text, &forms);
            let mut c = Canvas::new(asked.0 as u32, height as u32);
            w.draw(&mut c, &env.text, &forms, &forms, &Phase::Ready);
            let rect = |id: &str| w.form.rect(id).unwrap();
            for id in ["check", "act", "close"] {
                let r = rect(id);
                assert!(r.bottom() <= height, "{pct}%: {id} ends at {}", r.bottom());
            }
            let (about, progress) = (rect("about"), rect("progress"));
            let bar = forms.text.rect(w.bar());
            assert!(
                w.list_rect().bottom() <= about.y,
                "{pct}%: the list ends at {}, above the line under it at {}",
                w.list_rect().bottom(),
                about.y
            );
            assert!(about.bottom() <= progress.y && progress.bottom() <= bar.y);
            assert!(bar.bottom() <= rect("check").y);

            w.fit(asked.1, forms.text);
            w.draw(&mut c, &env.text, &forms, &forms, &Phase::Ready);
            assert_eq!(
                w.list_rect(),
                forms.text.rect(LIST),
                "{pct}%: the client it asked for gets the whole list"
            );
        }
    }

    #[test]
    fn tab_runs_from_the_list_through_the_buttons_and_back() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None);
        env.sync(&mut w, &Phase::Ready, &[update("a")]);
        assert!(w.list_focus);
        w.list_key(&form::Key::Tab { back: false }, &cm);
        assert!(!w.list_focus);
        assert_eq!(w.form.focus(), w.form.index_of("check"));
        assert_eq!(w.list_key(&form::Key::Space, &cm), None);
        w.list_key(&form::Key::Tab { back: true }, &cm);
        assert!(w.list_focus);
        assert_eq!(w.form.focus(), None);
    }

    #[test]
    fn the_grouped_list_draws_its_headings_and_boxes() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None);
        let ups = mixed();
        let phase = Phase::Installing {
            fraction: Some(0.5),
            doing: "Updating Editor".into(),
            request: None,
        };
        env.sync(&mut w, &phase, &ups);
        w.list_key(&form::Key::Down, &cm);
        w.list_key(&form::Key::Space, &cm);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        w.draw(&mut c, &env.text, &env.theme, &env.theme, &phase);
        let lay = listview::layout(&w.list, LIST, &cm);
        let rule = reprisekit::theme::Color::rgb(166, 202, 240).argb();
        // Each heading's rule starts at the body's left edge, 18 rows into its slot.
        let row_h = listview::ROW_H;
        let slot = listview::GROUP_H;
        let starts = [0, slot + 2 * row_h, 2 * slot + 4 * row_h];
        for (i, s) in starts.iter().enumerate() {
            let y = lay.body.y + s + listview::GROUP_RULE_Y;
            assert_eq!(
                c.get(lay.body.x + 2, y),
                rule,
                "heading {i}'s rule at y {y}"
            );
        }
        // The first row's box holds a check mark; the second, unchecked, is window colour.
        let ink = |row: usize| {
            let b = w.list.check_rect(&lay, row);
            c.get(b.x + b.width / 2, b.y + b.height / 2)
        };
        let window = env.theme.colors.window.argb();
        assert_ne!(ink(0), window, "the first box is checked");
        assert_eq!(ink(1), window, "the second box is unchecked");
        let hl = env.theme.colors.hilight.argb();
        let mid = BAR.y + BAR.height / 2;
        let lit = |from: i32, to: i32| (from..to).any(|x| c.get(x, mid) == hl);
        assert!(lit(BAR.x, BAR.x + 20));
        assert!(lit(BAR.x + BAR.width / 2 - 20, BAR.x + BAR.width / 2));
        assert!(!lit(BAR.x + BAR.width / 2 + 10, BAR.right()));
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_updates() {
        let mut env = Env::new();
        env.theme.access_keys = true;
        let mut ups = mixed();
        ups[0].kind = Kind::Security;
        ups[0].summary = "Standalone web browser from mozilla.org".into();
        model::sort(&mut ups);
        let phase = Phase::Installing {
            fraction: Some(0.42),
            doing: "Updating Editor".into(),
            request: None,
        };
        let mut w = Window::new(None);
        env.sync(&mut w, &phase, &ups);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        w.draw(&mut c, &env.text, &env.theme, &env.theme, &phase);
        reprisekit::raster::write_preview(&c, "reprise-updates.png");
    }

    #[test]
    fn a_message_cut_to_its_lines_keeps_the_language_of_its_whole_text() {
        let env = Env::new();
        let mut w = Window::new(None);
        let failed = format!("漢字 {}の", "word ".repeat(100));
        env.sync(&mut w, &Phase::Failed(failed), &[]);
        assert!(
            !message(&w).contains('の'),
            "the kana is past the kept lines"
        );
        let lang = w.form.item("message").and_then(|i| i.lang);
        assert_eq!(lang, Some(reprisekit::text::Lang::Ja));
    }
}
