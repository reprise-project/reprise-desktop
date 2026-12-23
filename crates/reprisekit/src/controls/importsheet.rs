//! The import sheet: another desktop's settings, a checked row per change (its value now and the one
//! it takes) and greyed rows for what has no setting. The list sits beside the form.

use crate::access::{ROOT, Tree, accesskit::NodeId};
use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W};
use crate::controls::form::{self, Form, Item};
use crate::controls::listview::{self, Column, Group, ListView, Rows};
use crate::controls::metrics::ControlMetrics;
use crate::look::Paint;
use crate::pointer::Shape;
use crate::raster::{Canvas, Rect};
use crate::text::{TextRenderer, wrap};
use crate::theme::{TextUnits, Theme};
use std::borrow::Cow;

pub const CLIENT: (i32, i32) = (520, 392);
pub const IMPORT: &str = "import";
pub const CANCEL: &str = "cancel";
pub const CLOSE: &str = "close";
const SOURCE: &str = "source";
const SOURCE_LABEL: &str = "source_label";
const HEAD: &str = "head";
const ABOUT: &str = "about";

const MARGIN: i32 = 12;
const WIDE: i32 = CLIENT.0 - 2 * MARGIN;
const HEAD_Y: i32 = 12;
const HEAD_LINES: usize = 2;
const SOURCE_Y: i32 = 44;
const SOURCE_LABEL_W: i32 = 80;
const SOURCE_W: i32 = 140;
const LIST: Rect = Rect::new(MARGIN, 72, WIDE, 236);
const ABOUT_Y: i32 = LIST.y + LIST.height + 8;
const ABOUT_LINES: usize = 2;
const BUTTON_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const COLUMN_WIDTHS: [i32; 3] = [168, 132, 170];

fn column_titles() -> [String; 3] {
    [
        tr!("importsheet-setting"),
        tr!("importsheet-now"),
        tr!("importsheet-new"),
    ]
}

/// One row: a change Reprise can make, or with `greyed` a setting it found but can't take, `now`
/// then saying why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub what: String,
    pub now: String,
    pub new: String,
    pub greyed: bool,
    /// A greyed row that is a keyboard shortcut, which the Shortcuts page sets.
    pub shortcut: bool,
}

impl Rows for Vec<Line> {
    fn len(&self) -> usize {
        Vec::len(self)
    }
    fn icon(&self, _row: usize) -> Option<&Canvas> {
        None
    }
    fn cell(&self, row: usize, col: usize) -> Cow<'_, str> {
        let Some(l) = self.get(row) else {
            return Cow::Borrowed("");
        };
        Cow::Borrowed(match col {
            0 => &l.what,
            1 => &l.now,
            2 => &l.new,
            _ => "",
        })
    }
    fn greyed(&self, row: usize) -> bool {
        self.get(row).is_some_and(|l| l.greyed)
    }
}

/// A desktop whose settings were found: its changes, then its shortcuts, then the other greyed rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    Asking,
    /// Written; the line says what.
    Done(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// Write [`Sheet::checked`] of [`Sheet::source`], then [`Sheet::done`].
    Import,
    Close,
}

pub struct Sheet {
    pub sources: Vec<Source>,
    /// The source the list shows.
    pub source: usize,
    pub stage: Stage,
    pub form: Form,
    pub list: ListView<Vec<Line>>,
    list_focus: bool,
}

impl Sheet {
    /// The sheet over `sources`, the first one shown, laid out at `forms`' text size.
    pub fn new(sources: Vec<Source>, text: &TextRenderer, forms: &Theme) -> Sheet {
        let mut s = Sheet {
            sources,
            source: 0,
            stage: Stage::Asking,
            form: Form::new(Vec::new()),
            list: ListView {
                columns: column_titles()
                    .iter()
                    .zip(COLUMN_WIDTHS)
                    .map(|(t, w)| Column::new(t, w))
                    .collect(),
                note: Some(tr!("importsheet-nothing-found")),
                ..ListView::default()
            },
            list_focus: true,
        };
        s.fill(&forms.controls());
        s.lay_out(text, forms);
        s
    }

    fn shown(&self) -> Option<&Source> {
        self.sources.get(self.source)
    }

    /// The indices into the shown source's lines of the changes checked.
    pub fn checked(&self) -> Vec<usize> {
        let checks = self.list.checks.as_deref().unwrap_or_default();
        (self.list.rows.iter().enumerate())
            .filter(|(i, l)| !l.greyed && checks.get(*i).copied().unwrap_or(false))
            .map(|(i, _)| i)
            .collect()
    }

    /// The list shows the picked source, every change checked.
    fn fill(&mut self, cm: &ControlMetrics) {
        let lines = self.shown().map(|s| s.lines.clone()).unwrap_or_default();
        let changes = lines.iter().take_while(|l| !l.greyed).count();
        let shortcuts = changes + lines[changes..].iter().take_while(|l| l.shortcut).count();
        self.list.groups = [
            (0..changes, tr!("importsheet-changes")),
            (changes..shortcuts, tr!("importsheet-shortcuts")),
            (
                shortcuts..lines.len(),
                tr!("importsheet-found-but-reprise-has-no-setting"),
            ),
        ]
        .into_iter()
        .filter(|(rows, _)| !rows.is_empty())
        .map(|(rows, title)| Group {
            title,
            first: rows.start,
        })
        .collect();
        self.list.checks = Some(lines.iter().map(|l| !l.greyed).collect());
        self.list.rows = lines;
        self.list.top = 0;
        let lay = listview::layout(&self.list, cm.text.rect(LIST), cm);
        let first = (!self.list.rows.is_empty()).then_some(0);
        self.list.select(first, &lay);
    }

    fn headline(&self) -> String {
        match (&self.stage, self.shown()) {
            (Stage::Done(line), _) => line.clone(),
            (Stage::Asking, None) => tr!("importsheet-reprise-found-no-gnome-or-plasma"),
            (Stage::Asking, Some(src)) if src.lines.iter().any(|l| !l.greyed) => {
                tr!("importsheet-found-these", source = src.name.as_str())
            }
            (Stage::Asking, Some(src)) => tr!(
                "importsheet-found-these-all-set",
                source = src.name.as_str()
            ),
        }
    }

    /// The selected row in full, which its cells may cut short.
    fn about(&self) -> String {
        let Some(l) = self
            .list
            .selection
            .focus
            .and_then(|i| self.list.rows.get(i))
        else {
            return String::new();
        };
        match (l.greyed, l.now.is_empty() || l.now == l.new) {
            (true, _) => tr!(
                "importsheet-found",
                what = l.what.as_str(),
                new = l.new.as_str(),
                now = l.now.as_str()
            ),
            (false, true) => tr!(
                "importsheet-change",
                what = l.what.as_str(),
                new = l.new.as_str()
            ),
            (false, false) => tr!(
                "importsheet-change-now",
                what = l.what.as_str(),
                new = l.new.as_str(),
                now = l.now.as_str()
            ),
        }
    }

    fn ended(&self) -> bool {
        self.sources.is_empty() || matches!(self.stage, Stage::Done(_))
    }

    /// Build the form for the stage at `forms`' text size, keeping the focused item.
    fn lay_out(&mut self, text: &TextRenderer, forms: &Theme) {
        let (u, px) = (forms.text, forms.fonts.size_px);
        let lines = |body: &str, max: usize| -> Vec<String> {
            let mut l = wrap(text, body, u.len(WIDE), px);
            l.truncate(max);
            l.into_iter().map(|l| l.text.into_owned()).collect()
        };
        let head = lines(&self.headline(), HEAD_LINES);
        let head: Vec<&str> = head.iter().map(String::as_str).collect();
        let mut items = vec![Item::lines_at(HEAD, MARGIN, HEAD_Y, WIDE, &head)];
        if self.sources.len() > 1 && !self.ended() {
            let names: Vec<&str> = self.sources.iter().map(|s| s.name.as_str()).collect();
            items.push(Item::label_at(
                SOURCE_LABEL,
                MARGIN,
                SOURCE_Y + 3,
                SOURCE_LABEL_W,
                &tr!("importsheet-import-from"),
            ));
            items.push(Item::combo(
                SOURCE,
                MARGIN + SOURCE_LABEL_W,
                SOURCE_Y,
                SOURCE_W,
                &names,
                names.len(),
            ));
        }
        let about = lines(&self.about(), ABOUT_LINES);
        let about: Vec<&str> = about.iter().map(String::as_str).collect();
        items.push(Item::lines_at(ABOUT, MARGIN, ABOUT_Y, WIDE, &about));
        let right = Rect::new(CLIENT.0 - MARGIN - BUTTON_W, BUTTON_Y, BUTTON_W, BUTTON_H);
        if self.ended() {
            items.push(Item::button(CLOSE, right, &tr!("close"), true, true));
        } else {
            let left = Rect::new(
                right.x - BUTTON_GAP - BUTTON_W,
                BUTTON_Y,
                BUTTON_W,
                BUTTON_H,
            );
            let any = !self.checked().is_empty();
            items.push(Item::button(
                IMPORT,
                left,
                &tr!("importsheet-import"),
                any,
                any,
            ));
            items.push(Item::button(CANCEL, right, &tr!("cancel"), true, !any));
        }
        let focus = self.form.focus().map(|i| self.form.items[i].id);
        self.form = Form::new(items);
        let band_y = BUTTON_Y - form::BAND_ABOVE;
        self.form.band = Some(Rect::new(0, band_y, CLIENT.0, CLIENT.1 - band_y));
        self.form.set_combo(SOURCE, self.source);
        match focus {
            Some(id) if self.form.can_focus(id) => self.form.focus_id(id),
            _ if self.list_focus && !self.ended() => self.form.set_focus(None),
            _ => {
                self.list_focus = false;
                self.form
                    .focus_id(if self.ended() { CLOSE } else { CANCEL });
            }
        }
        self.form.drawn_with(&forms.paint());
    }

    /// Lay the sheet out again when `forms`' text size is not the one it was built for.
    pub fn follow(&mut self, text: &TextRenderer, forms: &Theme) {
        if self.form.units() != forms.text {
            self.lay_out(text, forms);
        }
    }

    /// The import ended, or with no source could not begin: `line` says how, and only Close is
    /// left. When it `wrote`, the list keeps just the rows written, each now as it was imported.
    pub fn done(&mut self, line: String, wrote: bool, text: &TextRenderer, forms: &Theme) {
        if wrote {
            let rows: Vec<Line> = (self.checked().into_iter())
                .filter_map(|i| self.list.rows.get(i).cloned())
                .map(|l| Line {
                    now: l.new.clone(),
                    ..l
                })
                .collect();
            self.list.groups = vec![Group {
                title: tr!("importsheet-imported"),
                first: 0,
            }];
            self.list.checks = None;
            self.list.rows = rows;
            self.list.top = 0;
            self.list.selection = Default::default();
        }
        self.stage = Stage::Done(line);
        self.list_focus = false;
        self.form.set_focus(None);
        self.lay_out(text, forms);
    }

    fn focus_list(&mut self, on: bool) {
        self.list_focus = on;
        self.list.focus_ring = on;
        self.list.inactive = !on;
        if on {
            self.form.set_focus(None);
        }
    }

    fn list_rect(&self, cm: &ControlMetrics) -> Rect {
        cm.text.rect(LIST)
    }

    /// A form event; the host hands Import and Close on.
    pub fn event(&mut self, ev: form::Event, text: &TextRenderer, forms: &Theme) -> Outcome {
        if self.form.focus().is_some() {
            self.focus_list(false);
        }
        match ev {
            form::Event::Pressed(IMPORT) => Outcome::Import,
            form::Event::Default if !self.ended() && !self.checked().is_empty() => Outcome::Import,
            form::Event::Pressed(CANCEL | CLOSE) | form::Event::Default | form::Event::Cancel => {
                Outcome::Close
            }
            form::Event::Changed(SOURCE) => {
                let pick = self.form.combo_selected(SOURCE).unwrap_or(0);
                if pick != self.source {
                    self.source = pick;
                    self.fill(&forms.controls());
                    self.lay_out(text, forms);
                }
                Outcome::Redraw
            }
            form::Event::Changed(_) | form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// A pointer event, if the list takes it: none while the source box's list is open over it,
    /// though a release there still lets go of what the list held.
    pub fn list_pointer(
        &mut self,
        ev: listview::Input,
        text: &TextRenderer,
        forms: &Theme,
    ) -> Option<Outcome> {
        if self.form.popup_open() {
            if matches!(ev, listview::Input::Release(..)) {
                self.list.cancel_pointer();
            }
            return None;
        }
        let cm = forms.controls();
        let list = self.list_rect(&cm);
        let lay = listview::layout(&self.list, list, &cm);
        let took = self.list.pointer(ev, &lay, list, !self.ended())?;
        if matches!(ev, listview::Input::Press(..)) {
            self.focus_list(true);
        }
        Some(self.took(took, text, forms))
    }

    /// The pointer's shape at (`x`, `y`): the column arrow over a list divider and through its
    /// drag, none while the source box's list is open over it.
    pub fn list_shape(&self, x: i32, y: i32, forms: &Theme) -> Shape {
        if self.form.popup_open() {
            return Shape::Default;
        }
        let cm = forms.controls();
        let lay = listview::layout(&self.list, self.list_rect(&cm), &cm);
        self.list.shape(&lay, x, y)
    }

    /// The pointer moved to (`x`, `y`): a cut cell under it tips its whole text. Whether to draw
    /// again.
    pub fn list_rest(&mut self, x: i32, y: i32, text: &TextRenderer, forms: &Theme) -> bool {
        let cm = forms.controls();
        let lay = listview::layout(&self.list, self.list_rect(&cm), &cm);
        self.list.rest_at(&lay, x, y, text, forms.fonts.size_px)
    }

    /// A key, if the list takes it: Tab moves between the list and the form, and in the list the
    /// arrows move the selection, Space flips its check and Esc ends a divider drag.
    pub fn list_key(
        &mut self,
        key: &form::Key,
        text: &TextRenderer,
        forms: &Theme,
    ) -> Option<Outcome> {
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
        let cm = forms.controls();
        let lay = listview::layout(&self.list, self.list_rect(&cm), &cm);
        let took = self.list.key(key, &lay, !self.ended())?;
        Some(self.took(took, text, forms))
    }

    /// The list's checks or selection moved: Import and the line under the list follow.
    fn took(&mut self, took: listview::Took, text: &TextRenderer, forms: &Theme) -> Outcome {
        match took {
            listview::Took::Same => Outcome::None,
            listview::Took::Moved | listview::Took::Toggled(_) => {
                self.lay_out(text, forms);
                Outcome::Redraw
            }
        }
    }

    /// The screen reader nodes: the form's and the list's. Returns the focused node.
    pub fn access(&self, tree: &mut Tree, text: &TextRenderer, forms: &Theme) -> Option<NodeId> {
        let focus = self.form.access(tree, ROOT, text, forms.fonts.size_px);
        let cm = forms.controls();
        let lay = listview::layout(&self.list, self.list_rect(&cm), &cm);
        let row = self
            .list
            .access(&lay, tree, ROOT, "settings", &tr!("importsheet-list"));
        if self.list_focus { Some(row) } else { focus }
    }

    /// A screen reader's ScrollIntoView on row `row`; true when the list moved.
    pub fn reveal(&mut self, row: usize, forms: &Theme) -> bool {
        let cm = forms.controls();
        let lay = listview::layout(&self.list, self.list_rect(&cm), &cm);
        self.list.reveal(row, &lay)
    }

    /// A screen reader's Focus at `x`, `y`: a form control there takes the keyboard from the list.
    pub fn focus_at(&mut self, x: i32, y: i32, text: &TextRenderer, px: u32) -> bool {
        let moved = self.form.focus_at(x, y, text, px) != form::Event::None;
        if moved {
            self.focus_list(false);
        }
        moved
    }

    /// The window's size at `u`.
    pub fn size(u: TextUnits) -> (i32, i32) {
        u.size(CLIENT)
    }
}

/// Paint `s` on `c`, whose top-left is the client's, laid out at `p.text`.
pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, s: &Sheet, px: u32) {
    c.fill_rect(c.bounds(), p.cs.button_face);
    form::draw(c, text, p, &s.form, true, px);
    let cm = p.look.controls_at_100().grown(p.text);
    let lay = listview::layout(&s.list, cm.text.rect(LIST), &cm);
    listview::draw(c, text, &s.form.on_content(p), &s.list, &lay, None, px);
    form::draw_popups(c, text, p, &s.form, px);
}

#[cfg(test)]
#[path = "importsheet_tests.rs"]
mod tests;
