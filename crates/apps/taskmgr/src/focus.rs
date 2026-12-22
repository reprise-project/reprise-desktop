//! Where the keyboard is on the open page. Tab steps through the tab strip, the filter row over
//! the page's list, the list (the Performance page's sidebar), the Performance pane's sensors list
//! or scrolling figures, and the page's buttons and check boxes, then round to the strip;
//! Shift+Tab steps back.
//! A stop the page lacks is passed over, and one that goes away (figures that stop scrolling, a
//! control that greys) hands the keyboard on. A click on a list, the sensors or a form control, or
//! a control's access key, gives it the keyboard; turning the page hands it to the list unless the
//! strip holds it.

use repriseapp::{Ctx, KeyInput, Reply};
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

/// The Tab order. The form comes twice: its controls over the list ([`OVER_LIST`]), then the rest.
const RING: [(Stop, bool); 5] = [
    (Stop::Strip, false),
    (Stop::Form, true),
    (Stop::List, false),
    (Stop::Pane, false),
    (Stop::Form, false),
];

/// The form controls that sit over the page's list, ahead of the others in the form.
const OVER_LIST: [&str; 2] = [pages::FILTER, pages::FAILED];

/// The Performance pane's part that takes the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanePart {
    Sensors(Rect),
    /// The figures column, while it scrolls.
    Figures(FigureColumn),
}

impl TaskMgr {
    /// The stop holding the keyboard: a clicked filter field holds it too, and a pane part gone
    /// since hands it to the list.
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
        (pl.column)
            .filter(|c| c.view.bar.is_some())
            .map(PanePart::Figures)
    }

    /// Gives `stop` the keyboard, taking it and the focus rectangles from the others.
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

    /// Tab, or Shift+Tab with `back`.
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

    /// Focuses the first of the form's stops over the list (`over`) or of the others, the last
    /// with `back`. False when there is none.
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

    /// Turns on the focus ring of the list or sensors holding the keyboard, as the keyboard does.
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

    /// While a page's list holds the keyboard it is on a row ([`repriseapp::detailslist::List::hold_keys`]).
    /// Whether that changed it.
    pub(crate) fn land_list_keys(&mut self) -> bool {
        if self.keys != Stop::List || self.filter_focused() {
            return false;
        }
        on_list!(self, |l| l.hold_keys(true)).unwrap_or(false)
    }

    /// Hands the keyboard on from a stop that went away: a focused control that greyed moves to
    /// the form's next stop, or its previous, and any other gone stop hands it to the list.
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

    /// A form control a click or its access key focused takes the keyboard.
    pub(crate) fn form_took_focus(&mut self) {
        if self.form.focus().is_some() && self.keys != Stop::Form {
            self.focus(Stop::Form);
        }
    }

    /// A key on the focused strip: Left and Up turn back a page, Right and Down on, Home and End
    /// to the first and the last.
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
