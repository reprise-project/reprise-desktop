//! Where the keyboard is on the open page. Tab steps through [`RING`], passing over a stop the page
//! lacks; a stop that goes away hands the keyboard on. Turning the page hands it to the list unless
//! the strip holds it.

use repriseapp::{Ctx, KeyInput, Reader, Reply, formscroll};
use reprisekit::raster::Rect;
use reprisekit::textedit::keysym;

use crate::perf::{self, FigureColumn};
use crate::{Page, TaskMgr, pages};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stop {
    Strip,
    #[default]
    List,
    Pane,
    Form,
}

/// The form comes twice: its controls over the list ([`OVER_LIST`]), then the rest.
const RING: [(Stop, bool); 5] = [
    (Stop::Strip, false),
    (Stop::Form, true),
    (Stop::List, false),
    (Stop::Pane, false),
    (Stop::Form, false),
];

const OVER_LIST: [&str; 2] = [pages::FILTER, pages::FAILED];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanePart {
    Sensors(Rect),
    /// The figures column, while it scrolls.
    Figures(FigureColumn),
}

impl TaskMgr {
    pub(crate) fn holder(&self, lay: &pages::Layout) -> Stop {
        if self.filter_focused() {
            return Stop::Form;
        }
        let part = lay.perf.as_ref().and_then(|pl| self.pane_part(pl));
        match self.keys {
            Stop::Pane if part.is_none() => Stop::List,
            Stop::Form if self.form.focus().is_none() => Stop::List,
            k => k,
        }
    }

    pub(crate) fn pane_part(&self, pl: &perf::Layout) -> Option<PanePart> {
        if let Some(r) = pl.sensors
            && !self.perf.sensors.view.rows.is_empty()
        {
            return Some(PanePart::Sensors(r));
        }
        (pl.column).filter(|c| c.view.bar.is_some()).map(PanePart::Figures)
    }

    pub(crate) fn focus(&mut self, stop: Stop) {
        self.keys = stop;
        self.tabs.focused = stop == Stop::Strip;
        if stop != Stop::Form {
            self.form.set_focus(None);
        }
        if stop != Stop::List {
            on_list!(self, |l| l.view.focus_ring = false);
            self.perf.list.focus_ring = false;
        }
        if stop != Stop::Pane {
            self.perf.sensors.view.focus_ring = false;
        }
    }

    pub(crate) fn tab(&mut self, back: bool, ctx: &Ctx) -> Reply {
        pages::follow_form(self, ctx);
        let lay = pages::layout(self, ctx);
        let at = self.holder(&lay);
        let over = at == Stop::Form && self.over_list();
        if at == Stop::Form && self.form.tab_no_wrap(back) && self.over_list() == over {
            self.focus(Stop::Form);
            return Reply::redraw();
        }
        let n = RING.len();
        let mut i = RING.iter().position(|&s| s == (at, over)).unwrap_or(0);
        loop {
            i = if back { (i + n - 1) % n } else { (i + 1) % n };
            let (stop, over) = RING[i];
            let here = match stop {
                Stop::Strip | Stop::List => true,
                Stop::Pane => (lay.perf.as_ref()).is_some_and(|pl| self.pane_part(pl).is_some()),
                Stop::Form => self.enter_form(over, back),
            };
            if here {
                self.focus(stop);
                break;
            }
        }
        self.ring();
        Reply::redraw()
    }

    fn over_list(&self) -> bool {
        (self.form.focus()).is_some_and(|i| OVER_LIST.contains(&self.form.items[i].id))
    }

    /// Focuses the form's first stop over the list (`over`) or after it, the last with `back`.
    fn enter_form(&mut self, over: bool, back: bool) -> bool {
        let from_end = back && !over;
        if !self.form.focus_edge(from_end) {
            return false;
        }
        if over && back {
            while self.over_list() && self.form.tab_no_wrap(false) {}
            if !self.over_list() {
                self.form.tab_no_wrap(true);
            }
        }
        while !over && !back && self.over_list() {
            if !self.form.tab_no_wrap(false) {
                return false;
            }
        }
        self.over_list() == over
    }

    pub(crate) fn ring(&mut self) {
        match self.keys {
            Stop::List if self.page() == Page::Performance => self.perf.list.focus_ring = true,
            Stop::List => {
                on_list!(self, |l| l.view.focus_ring = true);
            }
            Stop::Pane => self.perf.sensors.view.focus_ring = true,
            Stop::Strip | Stop::Form => {}
        }
    }

    /// While a page's list holds the keyboard it is on a row; true when this put it there.
    pub(crate) fn land_list_keys(&mut self) -> bool {
        if self.keys != Stop::List || self.filter_focused() {
            return false;
        }
        on_list!(self, |l| l.hold_keys(true)).unwrap_or(false)
    }

    /// A greyed control hands the keyboard to the form's next or previous stop, any other gone stop
    /// to the list.
    pub(crate) fn follow_stop(&mut self, lay: &pages::Layout) {
        if self.keys == Stop::Form {
            self.form.hand_on_parked();
        }
        let at = self.holder(lay);
        if at != self.keys {
            self.focus(at);
            self.ring();
        }
    }

    pub(crate) fn form_took_focus(&mut self) {
        if self.form.focus().is_some() && self.keys != Stop::Form {
            self.focus(Stop::Form);
        }
    }

    pub(crate) fn main_reader(&mut self, act: Reader, ctx: &Ctx) -> bool {
        pages::follow_form(self, ctx);
        let lay = pages::layout(self, ctx);
        let sensors = lay.perf.as_ref().and_then(|perf| perf.sensors);
        let devices = lay.perf.as_ref().map(|perf| perf.list);
        match act {
            Reader::Reveal { row, view: false, .. } if let Some(r) = lay.list => {
                on_list!(self, |l| l.reveal(row, r, ctx)).unwrap_or(false)
            }
            Reader::Reveal { at: (x, y), row, view: false, .. }
                if let Some(r) = sensors.filter(|r| r.contains(x, y)) =>
            {
                self.perf.sensors.reveal(row, r, ctx)
            }
            Reader::Reveal { at: (x, y), row, view: false, .. }
                if let Some(r) = devices.filter(|r| r.contains(x, y)) =>
            {
                self.perf.list.reveal(row, r, &ctx.theme.controls())
            }
            _ => {
                let changed = formscroll::reader(None, &mut self.form, act, ctx);
                self.form_took_focus();
                changed
            }
        }
    }

    pub(crate) fn strip_key(&mut self, k: &KeyInput) -> Option<Reply> {
        let (open, last) = (self.tabs.open, self.tabs.labels.len().saturating_sub(1));
        let to = match k.sym {
            keysym::LEFT | keysym::KP_LEFT | keysym::UP | keysym::KP_UP => open.saturating_sub(1),
            keysym::RIGHT | keysym::KP_RIGHT | keysym::DOWN | keysym::KP_DOWN => {
                (open + 1).min(last)
            }
            keysym::HOME | keysym::KP_HOME => 0,
            keysym::END | keysym::KP_END => last,
            _ => return None,
        };
        if to != open {
            self.tabs.open = to;
            self.page_shown();
        }
        Some(Reply::redraw())
    }
}
