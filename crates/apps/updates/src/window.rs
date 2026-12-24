//! The Software Updates window. Unchecked updates stay unchecked across later checks. The
//! [`ListView`] is hosted beside the form; focus runs from the list through the form's tab stops
//! and back.

use std::collections::BTreeSet;

use reprisefs::sysinfo::Family;
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listview::{self, Column, Group, ListView, Row};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::look::Paint;
use reprisekit::look::widgets::draw_running_progress;
use reprisekit::pointer::Shape;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{TextUnits, Theme};
use reprisekit::{kit_tr, tr};

use crate::model::{self, Origin, Phase, Restart, Update};

pub const CLIENT: (i32, i32) = (520, 400);

const MARGIN: i32 = 12;
const ICON: Rect = Rect::new(MARGIN, 12, 32, 32);
const MSG_X: i32 = 56;
const MSG_W: i32 = CLIENT.0 - MSG_X - MARGIN;
const MSG_LINES: usize = 3;
pub const LIST: Rect = Rect::new(MARGIN, 60, CLIENT.0 - 2 * MARGIN, 228);
/// Name, Version and Type in a [`LIST`] wide list; Version widens into Name to show its widest
/// cell, and in a wider list into what the client adds, Name taking the rest.
const COLUMN_W: [i32; 3] = [178, 176, 120];
/// The least Name keeps in the full list when Version widens.
const NAME_MIN: i32 = 120;
/// The columns' widths in a list `cut` px narrower than [`LIST`] (wider below 0) for a Version
/// column whose widest cell is `version` px at 100%. In a narrower one each gives up its share.
fn column_widths(version: i32, cut: i32) -> [i32; 3] {
    let full = full_widths(version);
    if cut > 0 {
        let total: i32 = full.iter().sum();
        return full.map(|w| w - (cut * w + total - 1) / total);
    }
    let [name, shown, kind] = full;
    let more = (version - shown).clamp(0, -cut);
    [name - cut - more, shown + more, kind]
}
fn full_widths(version: i32) -> [i32; 3] {
    let [name, floor, kind] = COLUMN_W;
    let v = version.clamp(floor, name + floor - NAME_MIN);
    [name + floor - v, v, kind]
}
fn columns() -> [String; 3] {
    [
        tr!("column-name"),
        tr!("column-version"),
        tr!("column-type"),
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
const PROGRAMS_X: i32 = MARGIN + CHECK_W + BUTTON_GAP;
const PROGRAMS_W: i32 = 90;
/// The most a narrow client takes off the width: Restart Now then sits a gap from Check Now, and
/// Programs... gives way to it.
const NARROWEST: i32 = RESTART_X - (MARGIN + CHECK_W + BUTTON_GAP);
/// The smallest client the window can be dragged to, at 100%.
pub const LEAST: (i32, i32) = (CLIENT.0 - NARROWEST, 260);

/// The most the gaps above and below the progress line close up: to 2 px and 1 px.
const CLOSE_ABOVE: i32 = 6;
const CLOSE: i32 = CLOSE_ABOVE + 4;

/// The 100% px [`Window::fit`] takes off the layout for a client smaller than [`CLIENT`]; `list`
/// and `width` below 0 are what a larger one adds. Height goes off the list first, down to three
/// rows, then off the message lines and the gaps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cut {
    list: i32,
    about: i32,
    line: i32,
    close: i32,
    width: i32,
    /// What the lines of a told text take beyond the first; `list` holds it too.
    told: i32,
    /// How much of the told text's room the list could not give.
    lacks: i32,
}

impl Cut {
    /// `told` is how many lines the text under the list has to show whole; none may drop it.
    fn of((w, h): (i32, i32), units: TextUnits, cm: &ControlMetrics, told: usize) -> Cut {
        // One px over, as the list's rect rounds each edge on its own.
        let least = units.design(4 + cm.list_header + 3 * cm.list_row) + 1;
        let more = LINE_H * told.saturating_sub(1) as i32;
        let short = CLIENT.1 + more - units.within(h);
        let list = short.min((LIST.height - least).max(0));
        let about = match told {
            0 => (short - list).min(PROGRESS_Y - ABOUT_Y),
            _ => 0,
        };
        let line = if short > list + about { LINE_H } else { 0 };
        let close = (short - list - about - line).clamp(0, CLOSE);
        let width = (CLIENT.0 - units.within(w)).min(NARROWEST);
        Cut {
            list,
            about,
            line,
            close,
            width,
            told: more,
            lacks: if told > 0 { (short - list).max(0) } else { 0 },
        }
    }

    /// How far the bar and the buttons move up, below 0 down.
    fn under(self) -> i32 {
        self.list + self.about + self.line + self.close - self.told
    }

    fn progress_up(self) -> i32 {
        self.list + self.about + self.line + self.close.min(CLOSE_ABOVE) - self.told
    }

    fn message_lines(self) -> usize {
        MSG_LINES - (self.line / LINE_H) as usize
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Check,
    Programs,
    Install,
    Restart,
    Close,
}

/// The list's rows, greyed where this account cannot install the update.
#[derive(Default)]
struct UpdateRows {
    rows: Vec<Row>,
    greyed: Vec<bool>,
}

impl listview::Rows for UpdateRows {
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn icon(&self, row: usize) -> Option<&Canvas> {
        listview::Rows::icon(&self.rows, row)
    }
    fn cell(&self, row: usize, col: usize) -> std::borrow::Cow<'_, str> {
        listview::Rows::cell(&self.rows, row, col)
    }
    fn greyed(&self, row: usize) -> bool {
        self.greyed.get(row).copied().unwrap_or(false)
    }
}

pub struct Window {
    pub form: Form,
    list: ListView<UpdateRows>,
    rows: Vec<Update>,
    /// The keys of the updates left out one by one.
    unchecked: BTreeSet<String>,
    /// The updates that install [together](Window::together) are left out, a new version of one or
    /// a package found later too.
    together_out: bool,
    family: Family,
    list_focus: bool,
    act: Outcome,
    /// Restart Now sits beside Install while a restart waits and there are updates to install.
    restart_beside: bool,
    pub skipped: model::Skipped,
    /// What this account installs: other rows are greyed and unchecked.
    pub rights: model::Rights,
    /// The keys of the rows Install brings along with the updates picked: checking one alone
    /// leaves Install greyed.
    pub brought: BTreeSet<String>,
    /// The key of the row to select once it is there.
    pub show: Option<String>,
    cut: Cut,
    /// The client's size when it was last laid out.
    size: (i32, i32),
    /// The lines of what the text under the list has to say whole ([`Window::tell`]).
    told: Vec<String>,
    /// The widest version's width at 100%, which [`column_widths`] fits the columns to.
    version: i32,
}

fn button(label: &str, enabled: bool, default: bool) -> Control {
    Control::Button {
        label: label.into(),
        enabled,
        default,
    }
}

impl Window {
    pub fn new(icon: Option<Canvas>, family: Family) -> Window {
        let items = vec![
            Item::picture("icon", ICON, icon),
            Item::new("message", Rect::default(), Control::Lines(Vec::new())),
            Item::label("about", Rect::default(), ""),
            Item::label("progress", Rect::default(), ""),
            Item::new(
                "check",
                Rect::default(),
                button(&tr!("check-now"), true, false),
            ),
            Item::new("programs", Rect::default(), Control::Blank),
            Item::new("restart", Rect::default(), Control::Blank),
            Item::new("act", Rect::default(), button(&tr!("install"), false, true)),
            Item::new(
                "close",
                Rect::default(),
                button(&kit_tr!("close"), true, false),
            ),
        ];
        let mut form = Form::new(items);
        form.set_focus(None);
        let titles = columns();
        let mut w = Window {
            form,
            list: ListView {
                columns: titles
                    .iter()
                    .zip(COLUMN_W)
                    .map(|(t, w)| Column::new(t, w))
                    .collect(),
                checks: Some(Vec::new()),
                ..ListView::default()
            },
            rows: Vec::new(),
            unchecked: BTreeSet::new(),
            together_out: false,
            family,
            brought: BTreeSet::new(),
            show: None,
            list_focus: true,
            act: Outcome::None,
            restart_beside: false,
            skipped: model::Skipped::default(),
            rights: model::Rights::ALL,
            cut: Cut::default(),
            size: (0, 0),
            told: Vec::new(),
            version: 0,
        };
        w.place();
        w
    }

    /// Lay the window out in a client `size` px at `units`, as [`Cut`] says, keeping the selected
    /// update in view. A window not yet configured has size 0 and keeps its layout.
    pub fn fit(&mut self, size: (i32, i32), units: TextUnits, cm: &ControlMetrics) {
        if size.0 <= 0 || size.1 <= 0 {
            return;
        }
        self.size = size;
        let cut = Cut::of(size, units, cm, self.told.len());
        if cut == self.cut {
            return;
        }
        let was = self.cut;
        self.cut = cut;
        self.place();
        self.refit_columns(was.width);
        if let Some(i) = self.list.selection.focus {
            let lay = listview::layout(&self.list, self.list_at(units), cm);
            self.list.reveal(i, &lay);
        }
    }

    fn place(&mut self) {
        let c = self.cut;
        let (under, wide) = (c.under(), LIST.width - c.width);
        let about_h = if c.about > 0 { 0 } else { LINE_H + c.told };
        let btn_y = BTN_Y - under;
        let rects = [
            (
                "message",
                Rect::new(
                    MSG_X,
                    14,
                    MSG_W - c.width,
                    LINE_H * c.message_lines() as i32,
                ),
            ),
            (
                "about",
                Rect::new(MARGIN, ABOUT_Y - c.list - c.line, wide, about_h),
            ),
            (
                "progress",
                Rect::new(MARGIN, PROGRESS_Y - c.progress_up(), wide, LINE_H),
            ),
            ("check", Rect::new(MARGIN, btn_y, CHECK_W, BUTTON_H)),
            ("act", Rect::new(ACT_X - c.width, btn_y, ACT_W, BUTTON_H)),
            (
                "close",
                Rect::new(CLOSE_X - c.width, btn_y, BUTTON_W, BUTTON_H),
            ),
        ];
        for (id, r) in rects {
            if let Some(item) = self.form.item_mut(id) {
                item.rect = r;
            }
        }
        let band_y = btn_y - form::BAND_ABOVE;
        self.form.band = Some(Rect::new(
            0,
            band_y,
            CLIENT.0 - c.width,
            CLIENT.1 - under - band_y,
        ));
    }

    /// Fit the columns to a cut `was` px narrower before: columns at their shares take the new
    /// cut's shares, and widths the user dragged scale with the list.
    fn refit_columns(&mut self, was: i32) {
        let widths: Vec<i32> = self.list.columns.iter().map(|c| c.width).collect();
        let fresh = column_widths(self.version, self.cut.width);
        let (old_w, new_w) = (LIST.width - was, LIST.width - self.cut.width);
        let dragged = widths != column_widths(self.version, was);
        for (i, col) in self.list.columns.iter_mut().enumerate() {
            col.width = match dragged {
                true => (col.width * new_w + old_w / 2) / old_w,
                false => fresh[i],
            };
        }
    }

    /// Take `version` as the widest version's width; columns the user has not dragged follow it.
    /// Waits while a divider is held, so the drag keeps the widths it started from.
    fn widen_version(&mut self, version: i32) {
        if version == self.version || self.list.resizing.is_some() {
            return;
        }
        let widths: Vec<i32> = self.list.columns.iter().map(|c| c.width).collect();
        if widths == column_widths(self.version, self.cut.width) {
            let fresh = column_widths(version, self.cut.width);
            for (col, w) in self.list.columns.iter_mut().zip(fresh) {
                col.width = w;
            }
        }
        self.version = version;
    }

    pub fn set_icon(&mut self, icon: Canvas) {
        self.form.set_picture("icon", icon);
    }

    fn bar(&self) -> Rect {
        Rect::new(
            BAR.x,
            BAR.y - self.cut.under(),
            BAR.width - self.cut.width,
            BAR.height,
        )
    }

    /// The list's rect at the text size the form was last drawn at.
    fn list_rect(&self) -> Rect {
        self.list_at(self.form.units())
    }

    fn list_at(&self, units: TextUnits) -> Rect {
        let c = self.cut;
        units.rect(Rect::new(
            LIST.x,
            LIST.y - c.line,
            LIST.width - c.width,
            LIST.height - c.list,
        ))
    }

    pub fn selected(&self) -> Option<&Update> {
        self.list.selection.focus.and_then(|i| self.rows.get(i))
    }

    pub fn wanted(&self, u: &Update) -> bool {
        let out = match self.together(u.origin) {
            true => self.together_out,
            false => self.unchecked.contains(&u.key()),
        };
        self.rights.covers(u) && !out
    }

    /// Whether the updates of `origin` install all or none: Arch supports no partial upgrade, and
    /// PackageKit there installs every waiting package whichever are asked for.
    fn together(&self, origin: Origin) -> bool {
        self.family == Family::Arch && origin == Origin::Package
    }

    fn recheck(&mut self) {
        self.list.checks = Some(self.rows.iter().map(|u| self.wanted(u)).collect());
    }

    pub fn pick(&mut self, keys: &[String]) {
        self.unchecked.retain(|k| !keys.contains(k));
        if (self.rows.iter()).any(|u| self.together(u.origin) && keys.contains(&u.key())) {
            self.together_out = false;
        }
        self.recheck();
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
        self.list.rows = UpdateRows {
            rows: (self.rows.iter())
                .map(|u| Row {
                    icon: None,
                    cells: vec![u.name.clone(), u.version_cell(), u.type_cell()],
                })
                .collect(),
            greyed: self.rows.iter().map(|u| !self.rights.covers(u)).collect(),
        };
        self.recheck();
        self.list.groups = Vec::new();
        for (i, u) in self.rows.iter().enumerate() {
            let g = u.origin.group();
            if i == 0 || self.rows[i - 1].origin.group() != g {
                self.list.groups.push(Group {
                    title: g.title(self.family),
                    first: i,
                });
            }
        }
        let at = (self.show.take().or(keep))
            .and_then(|k| self.rows.iter().position(|u| u.key() == k))
            .or((!self.rows.is_empty()).then_some(0));
        let lay = listview::layout(&self.list, self.list_rect(), cm);
        self.list.clamp_top(self.list.slots().saturating_sub(1));
        self.list.select(at, &lay);
    }

    /// While `held`, `updates` predates the install that just ended, so Install stays greyed.
    pub fn sync(
        &mut self,
        phase: &Phase,
        updates: &[Update],
        held: bool,
        text: &TextRenderer,
        forms: &Theme,
    ) {
        let greyed = |w: &Window| {
            w.rows
                .iter()
                .map(|u| !w.rights.covers(u))
                .collect::<Vec<_>>()
        };
        if self.rows != updates || self.list.rows.greyed != greyed(self) {
            self.fill(updates, &forms.controls());
        }
        self.tell(phase, text, forms);
        let px = forms.fonts.size_px;
        let version = listview::cells_width(&self.list.rows, 1, text, px, forms.text);
        self.widen_version(version);
        let picked = self.rows.iter().filter(|u| self.wanted(u)).count();
        let headline = match phase {
            Phase::Ready
                if !updates.is_empty() && !updates.iter().any(|u| self.rights.covers(u)) =>
            {
                model::admin_headline(updates)
            }
            Phase::Ready if updates.is_empty() && self.skipped.packages => model::none_found(),
            _ => model::headline(phase, updates, picked),
        };
        let (w, px) = (forms.text.len(MSG_W - self.cut.width), forms.fonts.size_px);
        let most = self.cut.message_lines();
        let lines = reprisekit::text::wrap_capped(text, &headline, w, px, false, most);
        let lang = lines.first().and_then(|l| l.lang);
        let lines: Vec<String> = lines.into_iter().map(String::from).collect();
        self.form.set_lines_in("message", &lines, lang);
        self.list.focus_ring = self.list_focus;
        let about = match self.cut.about {
            0 => self.selected().map(Update::about).unwrap_or_default(),
            _ => String::new(),
        };
        if let Some(item) = self.form.item_mut("about") {
            item.control = match self.told.is_empty() {
                true => Item::label("about", item.rect, &about).control,
                false => Control::Lines(self.told.clone()),
            };
        }
        self.form
            .set_text("progress", &model::progress_line(phase, self.skipped));

        let busy = phase.busy();
        self.form.set_enabled("check", !busy);
        let restart = matches!(
            phase,
            Phase::Installed(Restart::System) | Phase::RestartDue(_)
        );
        let installs =
            (self.rows.iter()).any(|u| self.wanted(u) && !self.brought.contains(&u.key()));
        let install = !busy && !held && installs;
        let (label, act, enabled) = if restart && !install {
            (tr!("restart-now"), Outcome::Restart, true)
        } else {
            (tr!("install"), Outcome::Install, install)
        };
        if let Some(item) = self.form.item_mut("act") {
            item.control = button(&label, enabled, true);
        }
        self.restart_beside = restart && install;
        let (restart_x, y) = (RESTART_X - self.cut.width, BTN_Y - self.cut.under());
        let programs = !self.restart_beside || PROGRAMS_X + PROGRAMS_W + BUTTON_GAP <= restart_x;
        for (id, there, label, x, w) in [
            (
                "programs",
                programs,
                tr!("open-programs"),
                PROGRAMS_X,
                PROGRAMS_W,
            ),
            (
                "restart",
                self.restart_beside,
                tr!("restart-now"),
                restart_x,
                ACT_W,
            ),
        ] {
            let Some(item) = self.form.item_mut(id) else {
                continue;
            };
            // A blank item paints the band over what it covers, and these two can share a place.
            (item.control, item.rect) = match there {
                true => (button(&label, true, false), Rect::new(x, y, w, BUTTON_H)),
                false => (Control::Blank, Rect::default()),
            };
        }
        let blank = |id: &str| {
            let item = self.form.item(id);
            item.is_some_and(|i| i.control == Control::Blank)
                && self.form.focus() == self.form.index_of(id)
        };
        if blank("restart") || blank("programs") {
            self.focus_list(true);
        }
        self.act = if enabled { act } else { Outcome::None };
    }

    /// What an update gets access to, and a result with no room above the list, is told whole: the
    /// list gives it the room.
    fn tell(&mut self, phase: &Phase, text: &TextRenderer, forms: &Theme) {
        let above = |said: &str| {
            let bare = Cut::of(self.size, forms.text, &forms.controls(), 0);
            let wide = forms.text.len(MSG_W - bare.width);
            let lines = reprisekit::text::wrap(text, said, wide, forms.fonts.size_px);
            lines.len() <= bare.message_lines()
        };
        let about = match (phase, self.selected()) {
            (Phase::Needs(_, 1..), Some(u)) => u.about(),
            (Phase::Failed(said), _) if !above(said) => said.clone(),
            _ => String::new(),
        };
        let wide = forms.text.len(LIST.width - self.cut.width);
        let lines = reprisekit::text::wrap(text, &about, wide, forms.fonts.size_px);
        self.told = (lines.into_iter().map(String::from))
            .filter(|_| !about.is_empty())
            .collect();
        self.fit(self.size, forms.text, &forms.controls());
    }

    /// How much taller the client has to be, in px of 100%, for a list of three rows beside what
    /// is told.
    pub fn lacks(&self) -> i32 {
        self.cut.lacks
    }

    fn flipped(&mut self, i: usize) {
        let on = self
            .list
            .checks
            .as_ref()
            .and_then(|c| c.get(i))
            .copied()
            .unwrap_or(true);
        let Some(u) = self.rows.get(i) else {
            return;
        };
        if self.together(u.origin) {
            self.together_out = !on;
        } else if on {
            self.unchecked.remove(&u.key());
        } else {
            self.unchecked.insert(u.key());
        }
        self.recheck();
    }

    fn focus_list(&mut self, on: bool) {
        self.list_focus = on;
        self.list.focus_ring = on;
        if on {
            self.form.set_focus(None);
        }
    }

    pub fn list_pointer(&mut self, ev: listview::Input, cm: &ControlMetrics) -> Option<Outcome> {
        let list = self.list_rect();
        let lay = listview::layout(&self.list, list, cm);
        let took = self.list.pointer(ev, &lay, list, true)?;
        if matches!(ev, listview::Input::Press(..)) {
            self.focus_list(true);
        }
        Some(self.took(took))
    }

    /// The window hides and will not see the release: the list lets go of what it holds.
    pub fn let_go(&mut self) {
        self.list.cancel_pointer();
    }

    pub fn list_shape(&self, x: i32, y: i32, cm: &ControlMetrics) -> Shape {
        let list = self.list_rect();
        self.list
            .shape(&listview::layout(&self.list, list, cm), x, y)
    }

    /// A cut cell under the pointer tips its whole text. Whether to draw again.
    pub fn list_rest(&mut self, x: i32, y: i32, text: &TextRenderer, theme: &Theme) -> bool {
        let lay = listview::layout(&self.list, self.list_rect(), &theme.controls());
        self.list.rest_at(&lay, x, y, text, theme.fonts.size_px)
    }

    /// The pointer left the window: the cut cell it rested on tips again when it comes back.
    pub fn list_leave(&mut self) {
        self.list.tip = None;
    }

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
            form::Event::Pressed("programs") => Outcome::Programs,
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
    use crate::model::{Install, Kind};
    use reprisekit::controls::listview::Input as ListInput;
    use reprisekit::controls::listview::Rows as _;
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
                Phase::Needs(12, 12),
                Phase::RestartDue(crate::restart::Due::System),
                Phase::Failed("The package manager is busy.".into()),
            ]
            .into_iter()
            .map(|phase| {
                let mut w = Window::new(None, Family::Debian);
                w.sync(&phase, &ups, false, text, forms);
                (format!("{phase:?}"), w.form)
            })
            .chain([{
                let mut w = Window::new(None, Family::Debian);
                w.rights = model::Rights {
                    packages: false,
                    flatpak: false,
                    snaps: false,
                };
                w.skipped.packages = true;
                w.sync(&Phase::Ready, &ups[..2], false, text, forms);
                ("Ready to an account that does not install".into(), w.form)
            }])
            .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_brought_row_checked_alone_leaves_install_greyed() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None, Family::Debian);
        let ups = [update("bash"), update("zlib")];
        w.brought = BTreeSet::from([ups[1].key()]);
        env.sync(&mut w, &Phase::Ready, &ups);
        assert!(enabled(&w, "act"));
        w.list_key(&form::Key::Space, &cm);
        env.sync(&mut w, &Phase::Ready, &ups);
        assert!(!enabled(&w, "act"), "only the brought row is checked");
    }

    #[test]
    fn install_is_there_only_with_checked_updates_and_nothing_running() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None, Family::Debian);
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
    fn rows_the_account_cannot_install_are_greyed_and_install_follows_the_rest() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None, Family::Debian);
        w.rights = model::Rights {
            packages: false,
            flatpak: true,
            snaps: false,
        };
        let runtime = Update {
            id: "runtime/org.example.Platform/x86_64/24".into(),
            name: "Platform".into(),
            origin: Origin::Runtime(Install::System),
            ..update("Platform")
        };
        let ups = [update("bash"), runtime.clone()];
        env.sync(&mut w, &Phase::Ready, &ups);
        assert_eq!(w.list.checks, Some(vec![false, true]));
        assert!(w.list.rows.greyed(0) && !w.list.rows.greyed(1));
        assert_eq!(w.checked(), [runtime]);
        assert!(enabled(&w, "act"));
        assert!(message(&w).starts_with("1 of 2 updates selected."));

        w.list_key(&form::Key::Space, &cm);
        env.sync(&mut w, &Phase::Ready, &ups);
        assert_eq!(
            w.list.checks,
            Some(vec![false, true]),
            "a greyed box does not toggle"
        );
        w.list_key(&form::Key::Down, &cm);
        w.list_key(&form::Key::Space, &cm);
        env.sync(&mut w, &Phase::Ready, &ups);
        assert!(!enabled(&w, "act"));

        env.sync(&mut w, &Phase::Ready, &ups[..1]);
        assert!(!enabled(&w, "act"));
        assert_eq!(w.event(form::Event::Default), Outcome::None);
        assert_eq!(
            message(&w),
            "1 update is available for your computer. An administrator of this computer can install it."
        );
    }

    #[test]
    fn a_restart_puts_restart_now_beside_install_or_in_its_place_with_nothing_to_install() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        for phase in [
            Phase::Installed(Restart::System),
            Phase::RestartDue(crate::restart::Due::Reprise),
        ] {
            let mut w = Window::new(None, Family::Debian);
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
        let mut w = Window::new(None, Family::Debian);
        env.sync(&mut w, &Phase::Ready, &[update("a"), update("b")]);
        w.list_key(&form::Key::Down, &cm);
        env.sync(&mut w, &Phase::Ready, &[update("b"), update("c")]);
        assert_eq!(w.selected().map(|u| u.name.as_str()), Some("b"));
    }

    #[test]
    fn an_empty_list_without_packagekit_is_not_called_up_to_date() {
        let env = Env::new();
        let mut w = Window::new(None, Family::Debian);
        env.sync(&mut w, &Phase::Ready, &[]);
        assert_eq!(message(&w), "Your computer is up to date.");
        w.skipped.packages = true;
        env.sync(&mut w, &Phase::Ready, &[]);
        assert_eq!(message(&w), "No updates were found.");
        assert_eq!(
            label(&w, "progress"),
            "System packages are not checked because PackageKit is not installed."
        );
        env.sync(&mut w, &Phase::Ready, &[update("a")]);
        assert!(message(&w).contains("1 update"), "{}", message(&w));
    }

    #[test]
    fn each_source_gets_a_heading_and_an_unchecked_update_stays_unchecked() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None, Family::Debian);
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
            w.list.rows.rows[4].cells,
            ["core24", "20250504 → 20261106", "Update"]
        );
        assert_eq!(
            w.list.rows.rows[5].cells,
            ["Integrated Webcam", "1.2.2 → 1.2.4", "Update"]
        );
        assert_eq!(w.list.rows.rows[2].cells[2], "Application (user)");
        assert_eq!(w.list.rows.rows[3].cells[2], "Runtime (system)");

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
    fn on_arch_the_system_packages_are_checked_and_unchecked_together() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let names =
            |w: &Window| -> Vec<String> { w.checked().into_iter().map(|u| u.name).collect() };
        let others = ["Editor", "Platform", "core24", "Integrated Webcam"];
        let ups = mixed();
        let mut w = Window::new(None, Family::Arch);
        env.sync(&mut w, &Phase::Ready, &ups);
        assert_eq!(
            w.list.groups[0].title,
            "System packages are updated together"
        );
        w.list_key(&form::Key::Space, &cm);
        assert_eq!(names(&w), others);
        assert_eq!(
            w.list.checks,
            Some(vec![false, false, true, true, true, true])
        );

        let mut more = ups.clone();
        more.push(update("curl"));
        model::sort(&mut more);
        env.sync(&mut w, &Phase::Ready, &more);
        assert_eq!(names(&w), others, "a package found later stays out too");
        let mut renewed: Vec<Update> = (more.iter())
            .filter(|u| u.origin != Origin::Package)
            .cloned()
            .collect();
        renewed.push(update("linux"));
        model::sort(&mut renewed);
        env.sync(&mut w, &Phase::Ready, &renewed);
        assert_eq!(names(&w), others, "so do they once the first ones are gone");
        env.sync(&mut w, &Phase::Ready, &more);
        w.list_key(&form::Key::Down, &cm);
        w.list_key(&form::Key::Space, &cm);
        assert_eq!(names(&w).len(), more.len(), "any of them checks them all");

        for _ in 0..2 {
            w.list_key(&form::Key::Down, &cm);
        }
        w.list_key(&form::Key::Space, &cm);
        assert_eq!(
            names(&w),
            [
                "bash",
                "curl",
                "zlib",
                "Platform",
                "core24",
                "Integrated Webcam"
            ],
            "a Flatpak has a box of its own"
        );
    }

    #[test]
    fn a_row_a_picked_update_needs_is_checked_again() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None, Family::Debian);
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
        let mut w = Window::new(None, Family::Debian);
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
        assert_eq!(widths, [275, 272, 185], "the columns grow with the text");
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

    #[test]
    fn the_version_column_widens_to_its_widest_version_and_name_keeps_its_least() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let pairs = [
            ("159.0.8154.58", "159.0.8154.80"),
            ("159.0.8154.58", "159.0.8154.107"),
            ("3.24.41-4ubuntu1.2", "3.24.41-4ubuntu1.3"),
        ];
        for (i, (current, version)) in [Interface::Classic, Interface::Blue, Interface::Glass]
            .into_iter()
            .flat_map(|i| pairs.map(|p| (i, p)))
        {
            let forms = reprisekit::interfaces::theme_for(i);
            let text = TextRenderer::load(&forms.fonts);
            let cm = forms.controls();
            let snap = Update {
                id: "chromium".into(),
                name: "chromium".into(),
                current: current.into(),
                version: version.into(),
                origin: Origin::Snap,
                ..update("chromium")
            };
            let flatpak = Update {
                id: "app/org.example.Editor/x86_64/stable".into(),
                name: "Editor".into(),
                origin: Origin::App(Install::System),
                ..update("Editor")
            };
            let mut w = Window::new(None, Family::Debian);
            let asked = forms.text.size(CLIENT);
            w.fit(asked, forms.text, &cm);
            w.sync(&Phase::Ready, &[snap, flatpak], false, &text, &forms);
            let mut c = Canvas::new(asked.0 as u32, asked.1 as u32);
            let ((), short) = reprisekit::pins::shortened_text(|| {
                w.draw(&mut c, &text, &forms, &forms, &Phase::Ready);
            });
            let short: Vec<_> = short.iter().map(|s| s.text.as_str()).collect();
            assert!(
                short.is_empty(),
                "{i:?} {version}: nothing is cut, not {short:?}"
            );
            let widths: Vec<i32> = w.list.columns.iter().map(|c| c.width).collect();
            assert!(
                widths[0] >= NAME_MIN,
                "{i:?} {version}: Name keeps {NAME_MIN}, not {widths:?}"
            );
            assert_eq!(widths.iter().sum::<i32>(), COLUMN_W.iter().sum::<i32>());
        }
    }

    fn long_version() -> Update {
        Update {
            id: "libgtk-3-0".into(),
            name: "libgtk-3-0".into(),
            current: "3.24.41-4ubuntu1.2".into(),
            version: "3.24.41-4ubuntu1.3".into(),
            origin: Origin::Package,
            ..update("libgtk-3-0")
        }
    }

    #[test]
    fn the_version_column_follows_a_switch_of_look_and_text_size() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let rows = [long_version()];
        let mut w = Window::new(None, Family::Debian);
        for (i, pct) in [
            (Interface::Classic, 100),
            (Interface::Glass, 200),
            (Interface::Blue, 150),
        ] {
            let forms = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            let text = TextRenderer::load(&forms.fonts);
            let asked = forms.text.size(CLIENT);
            w.fit(asked, forms.text, &forms.controls());
            w.sync(&Phase::Ready, &rows, false, &text, &forms);
            let mut c = Canvas::new(asked.0 as u32, asked.1 as u32);
            let ((), short) = reprisekit::pins::shortened_text(|| {
                w.draw(&mut c, &text, &forms, &forms, &Phase::Ready);
            });
            let short: Vec<_> = short.iter().map(|s| s.text.as_str()).collect();
            assert!(
                short.is_empty(),
                "{i:?} at {pct}%: nothing is cut, not {short:?}"
            );
        }
    }

    #[test]
    fn what_an_update_may_do_shows_whole_in_every_look_and_size() {
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let told = crate::access::told(&crate::access::Access::ALL);
        let row = Update {
            summary: told.clone(),
            ..long_version()
        };
        let asks = Phase::Needs(0, 1);
        let ended = |told: &str| Phase::Failed(tr!("install-late", why = told));
        let long = format!("{told} {}", "word ".repeat(120).trim_end());
        let cases = [(asks, told), (ended(&long), long)];
        let mut grew = 0;
        for ((phase, told), look) in cases.iter().flat_map(|case| {
            [Interface::Classic, Interface::Blue, Interface::Glass].map(|look| (case, look))
        }) {
            for (size, pct) in [(CLIENT, 100), (LEAST, 100), (LEAST, 150)] {
                let forms = reprisekit::interfaces::theme_for(look).with_text_size(pct);
                let (text, cm) = (TextRenderer::load(&forms.fonts), forms.controls());
                let at = format!("{phase:?}, {look:?}, {size:?} at {pct}%");
                let mut w = Window::new(None, Family::Debian);
                let mut size = forms.text.size(size);
                let sync = |w: &mut Window, size| {
                    w.fit(size, forms.text, &cm);
                    let rows = std::slice::from_ref(&row);
                    w.sync(phase, rows, false, &text, &forms);
                };
                sync(&mut w, size);
                if w.lacks() > 0 {
                    grew += 1;
                    size.1 += forms.text.len(w.lacks());
                    sync(&mut w, size);
                }
                assert_eq!(w.lacks(), 0, "{at}");
                let about = w.form.item("about").unwrap();
                let Control::Lines(lines) = &about.control else {
                    panic!("{at}");
                };
                assert!(lines.join(" ").ends_with(told), "{at}: {lines:?}");
                assert!(about.rect.height >= lines.len() as i32 * LINE_H, "{at}");
                let progress = w.form.item("progress").unwrap().rect;
                assert!(about.rect.bottom() <= progress.y, "{at}");
                assert!(w.list_at(TextUnits::ONE).bottom() <= about.rect.y, "{at}");
                let lay = listview::layout(&w.list, w.list_at(forms.text), &cm);
                assert!(lay.body.height >= 3 * cm.list_row, "{at}");
                let mut c = Canvas::new(size.0 as u32, size.1 as u32);
                let ((), short) = reprisekit::pins::shortened_text(|| {
                    w.draw(&mut c, &text, &forms, &forms, phase);
                });
                let short: Vec<_> = short.iter().map(|s| s.text.as_str()).collect();
                assert!(!short.iter().any(|s| told.contains(s)), "{at}: {short:?}");
                let programs = forms.text.rect(w.form.item("programs").unwrap().rect);
                let y = programs.y + programs.height / 2;
                let across = (programs.x..programs.right()).map(|x| c.get(x, y));
                let label = across.collect::<BTreeSet<_>>().len() > 2;
                assert!(label, "{at}: the text says to click Programs...");
                w.sync(
                    &Phase::Ready,
                    std::slice::from_ref(&row),
                    false,
                    &text,
                    &forms,
                );
                assert_eq!(w.cut.told, 0, "{at}: the list has its room again");
            }
        }
        assert!(grew > 0, "the least window has to grow");
    }

    #[test]
    fn a_dragged_column_keeps_its_width_when_the_rows_change() {
        reprisekit::pins::fonts();
        let forms = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
        let (text, cm) = (TextRenderer::load(&forms.fonts), forms.controls());
        let mut w = Window::new(None, Family::Debian);
        w.fit(forms.text.size(CLIENT), forms.text, &cm);
        let lay = listview::layout(&w.list, w.list_rect(), &cm);
        let edge = lay.header.x + lay.col_w(&w.list.columns[0]);
        let y = lay.header.y + lay.header.height / 2;
        for ev in [
            ListInput::Press(edge, y),
            ListInput::Motion(edge - 40, y),
            ListInput::Release(edge - 40, y),
        ] {
            w.list_pointer(ev, &cm);
        }
        let dragged: Vec<i32> = w.list.columns.iter().map(|c| c.width).collect();
        w.sync(&Phase::Ready, &[long_version()], false, &text, &forms);
        let after: Vec<i32> = w.list.columns.iter().map(|c| c.width).collect();
        assert_eq!(after, dragged, "the dragged widths stay");
    }

    /// A 960x540 output at scale 2 leaves the window about 944x420 under Glass and 466 px of
    /// height under Classic.
    #[test]
    fn a_small_client_keeps_every_item_inside_and_three_rows_in_the_list() {
        use reprisekit::interface::Interface;
        let env = Env::new();
        for (i, pct) in [Interface::Classic, Interface::Blue, Interface::Glass]
            .into_iter()
            .flat_map(|i| [100, 125, 150, 175, 200].map(|pct| (i, pct)))
        {
            let forms = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            let cm = forms.controls();
            let asked = forms.text.size(CLIENT);
            let short = [466, 420].map(|h| (asked.0.min(944), h));
            for (width, height) in short.into_iter().chain([forms.text.size(LEAST)]) {
                let at = format!("{i:?} at {pct}% in {width}x{height}");
                let mut w = Window::new(None, Family::Debian);
                w.fit((width, height), forms.text, &cm);
                w.sync(&Phase::Ready, &mixed(), false, &env.text, &forms);
                let mut c = Canvas::new(width as u32, height as u32);
                w.draw(&mut c, &env.text, &forms, &forms, &Phase::Ready);
                let rect = |id: &str| w.form.rect(id).unwrap();
                for id in ["message", "progress", "check", "programs", "act", "close"] {
                    let r = rect(id);
                    assert!(
                        r.right() <= width && r.bottom() <= height,
                        "{at}: {id} is {r:?}"
                    );
                }
                assert!(rect("check").right() < rect("programs").x, "{at}");
                assert!(rect("programs").right() < rect("act").x, "{at}");
                let mut due = Window::new(None, Family::Debian);
                due.fit((width, height), forms.text, &cm);
                let phase = Phase::Installed(Restart::System);
                due.sync(&phase, &mixed(), false, &env.text, &forms);
                assert!(due.restart_beside);
                let end = match &due.form.item("programs").unwrap().control {
                    Control::Blank => "check",
                    _ => "programs",
                };
                let beside = due.form.rect("restart").unwrap();
                assert!(beside.right() <= width && beside.bottom() <= height, "{at}");
                assert!(
                    due.form.rect(end).unwrap().right() < beside.x,
                    "{at}: Restart Now covers {end}"
                );
                let list = w.list_rect();
                assert!(list.right() <= width, "{at}: the list is {list:?}");
                assert!(
                    rect("message").bottom() <= list.y && rect("icon").bottom() <= list.y,
                    "{at}: the list starts at {}",
                    list.y
                );
                let lay = listview::layout(&w.list, list, &cm);
                assert!(
                    lay.body.height >= 3 * cm.list_row,
                    "{at}: the list's body is {} px tall",
                    lay.body.height
                );
                assert!(lay.hscroll.is_none(), "{at}: the columns fit the list");
                let (about, progress) = (rect("about"), rect("progress"));
                let bar = forms.text.rect(w.bar());
                if about.height > 0 {
                    assert!(list.bottom() <= about.y && about.bottom() <= progress.y);
                }
                assert!(
                    list.bottom() <= progress.y,
                    "{at}: the list ends at {}",
                    list.bottom()
                );
                assert!(progress.bottom() <= bar.y && bar.bottom() <= rect("check").y);
                assert!(bar.right() <= width, "{at}: the bar is {bar:?}");

                w.fit(asked, forms.text, &cm);
                w.draw(&mut c, &env.text, &forms, &forms, &Phase::Ready);
                assert_eq!(
                    w.list_rect(),
                    forms.text.rect(LIST),
                    "{at}: the client it asked for gets the whole list"
                );
                let widths: Vec<i32> = w.list.columns.iter().map(|c| c.width).collect();
                assert_eq!(widths, COLUMN_W, "{at}: and its columns");
            }
        }
    }

    #[test]
    fn a_larger_client_gives_its_room_to_the_list_the_version_and_then_the_name() {
        let env = Env::new();
        let forms = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
        let cm = forms.controls();
        let mut w = Window::new(None, Family::Debian);
        let ups = [Update {
            current: "freedesktop-sdk-26.08.5".into(),
            version: "freedesktop-sdk-26.08.6".into(),
            ..update("Codecs Extra Extension")
        }];
        let widths = |w: &Window| -> Vec<i32> { w.list.columns.iter().map(|c| c.width).collect() };
        let mut fit = |dw: i32, dh: i32| {
            w.fit((CLIENT.0 + dw, CLIENT.1 + dh), forms.text, &cm);
            w.sync(&Phase::Ready, &ups, false, &env.text, &forms);
            (
                w.list_rect(),
                widths(&w),
                w.form.rect("close").unwrap(),
                w.version,
            )
        };
        let (_, small, at, version) = fit(0, 0);
        assert!(small[1] < version, "the version is cut at first");
        let (list, wide, close, _) = fit(400, 200);
        assert_eq!(
            (list.width, list.height),
            (LIST.width + 400, LIST.height + 200)
        );
        assert_eq!(wide[1], version, "the version shows whole");
        assert_eq!(wide[0], small[0] + 400 - (version - small[1]));
        assert_eq!(wide[2], small[2]);
        assert_eq!((close.x, close.y), (at.x + 400, at.y + 200));
        assert_eq!(fit(0, 0).1, small, "and back");
    }

    #[test]
    fn a_dragged_column_keeps_its_share_when_the_client_narrows_and_grows_back() {
        let forms = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
        let cm = forms.controls();
        let mut w = Window::new(None, Family::Debian);
        w.fit(forms.text.size(CLIENT), forms.text, &cm);
        let lay = listview::layout(&w.list, w.list_rect(), &cm);
        let edge = lay.header.x + lay.col_w(&w.list.columns[0]);
        let y = lay.header.y + lay.header.height / 2;
        assert_eq!(w.list_shape(edge, y, &cm), Shape::ColResize);
        for ev in [
            ListInput::Press(edge, y),
            ListInput::Motion(edge + 122, y),
            ListInput::Release(edge + 122, y),
        ] {
            w.list_pointer(ev, &cm);
        }
        assert_eq!(
            w.list.columns[0].width, 300,
            "the Name column's divider drags"
        );
        w.fit((CLIENT.0 - 60, CLIENT.1), forms.text, &cm);
        let narrow: Vec<i32> = w.list.columns.iter().map(|c| c.width).collect();
        assert!(
            narrow[0] > 260,
            "the dragged column narrows with the list: {narrow:?}"
        );
        w.fit(forms.text.size(CLIENT), forms.text, &cm);
        let back: Vec<i32> = w.list.columns.iter().map(|c| c.width).collect();
        assert_eq!(back[0], 300, "and grows back with it: {back:?}");
    }

    #[test]
    fn esc_puts_a_dragged_column_back_and_a_hidden_window_lets_go() {
        let forms = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Classic);
        let cm = forms.controls();
        let mut w = Window::new(None, Family::Debian);
        w.fit(forms.text.size(CLIENT), forms.text, &cm);
        let lay = listview::layout(&w.list, w.list_rect(), &cm);
        let edge = lay.header.x + lay.col_w(&w.list.columns[0]);
        let y = lay.header.y + lay.header.height / 2;
        let width = w.list.columns[0].width;
        w.list_pointer(ListInput::Press(edge, y), &cm);
        w.list_pointer(ListInput::Motion(edge + 40, y), &cm);
        assert_eq!(w.list.columns[0].width, width + 40);
        assert_eq!(
            w.list_key(&form::Key::Escape, &cm),
            Some(Outcome::Redraw),
            "the list takes Esc from the window"
        );
        assert_eq!(w.list.columns[0].width, width);

        w.list_pointer(ListInput::Press(edge, y), &cm);
        w.let_go();
        assert_eq!(
            w.list_pointer(ListInput::Motion(edge + 40, y), &cm),
            None,
            "no button is held"
        );
        assert_eq!(w.list.columns[0].width, width);
    }

    #[test]
    fn a_list_cut_short_keeps_the_selected_update_in_view() {
        let env = Env::new();
        let forms = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass)
            .with_text_size(200);
        let cm = forms.controls();
        let asked = forms.text.size(CLIENT);
        let mut w = Window::new(None, Family::Debian);
        w.fit(asked, forms.text, &cm);
        let ups = mixed();
        w.sync(&Phase::Ready, &ups, false, &env.text, &forms);
        w.form.drawn_with(&forms.paint());
        let last = ups.len() - 1;
        let lay = listview::layout(&w.list, w.list_rect(), &cm);
        w.list.select(Some(last), &lay);
        w.fit((944, 420), forms.text, &cm);
        let lay = listview::layout(&w.list, w.list_rect(), &cm);
        let b = w.list.check_rect(&lay, last);
        assert!(
            b.y >= lay.body.y && b.bottom() <= lay.body.bottom(),
            "the last update's box {b:?} sits in the body {:?}",
            lay.body
        );
    }

    #[test]
    fn tab_runs_from_the_list_through_the_buttons_and_back() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None, Family::Debian);
        env.sync(&mut w, &Phase::Ready, &[update("a")]);
        assert!(w.list_focus);
        w.list_key(&form::Key::Tab { back: false }, &cm);
        assert!(!w.list_focus);
        assert_eq!(w.form.focus(), w.form.index_of("check"));
        assert_eq!(w.event(form::Event::Pressed("programs")), Outcome::Programs);
        assert_eq!(w.list_key(&form::Key::Space, &cm), None);
        w.list_key(&form::Key::Tab { back: true }, &cm);
        assert!(w.list_focus);
        assert_eq!(w.form.focus(), None);
    }

    #[test]
    fn the_grouped_list_draws_its_headings_and_boxes() {
        let env = Env::new();
        let cm = env.theme.look.controls_at_100();
        let mut w = Window::new(None, Family::Debian);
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
        let mut w = Window::new(None, Family::Debian);
        env.sync(&mut w, &phase, &ups);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        w.draw(&mut c, &env.text, &env.theme, &env.theme, &phase);
        reprisekit::raster::write_preview(&c, "reprise-updates.png");
    }

    #[test]
    fn a_message_cut_to_its_lines_keeps_the_language_of_its_whole_text() {
        let env = Env::new();
        let mut w = Window::new(None, Family::Debian);
        let failed = format!("漢字 {}の", "word ".repeat(100));
        env.sync(&mut w, &Phase::Failed(failed), &[]);
        assert!(
            !message(&w).contains('の'),
            "the kana is past the kept lines"
        );
        assert!(message(&w).ends_with("..."), "{}", message(&w));
        let lang = w.form.item("message").and_then(|i| i.lang);
        assert_eq!(lang, Some(reprisekit::text::Lang::Ja));
    }
}
