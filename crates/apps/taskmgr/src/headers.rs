//! The columns of the Applications, Processes, Services and Networking lists on [`TaskMgr`]:
//! what each shows, the header menu, a dragged title and Select Columns. A column shown again
//! goes last.

use repriseapp::headermenu::{self, HeaderAct};
use repriseapp::{Ctx, Reply};
use reprisekit::controls::listview::Column;
use reprisekit::raster::Rect;

use crate::apptree::Col as TreeCol;
use crate::netpage::Col as NetCol;
use crate::selectcols::{self, PickCol};
use crate::svcpage::SvcCol;
use crate::{Act, Page, TaskMgr, columns};

impl TaskMgr {
    /// The columns `page`'s list shows, in order; None where they are fixed.
    pub(crate) fn shown_cols(&self, page: Page) -> Option<Vec<PickCol>> {
        Some(match page {
            Page::Applications => self.app_cols.iter().map(|&c| PickCol::App(c)).collect(),
            Page::Processes => self.columns.iter().map(|&c| PickCol::Proc(c)).collect(),
            Page::Services => self.svc.cols.iter().map(|&c| PickCol::Svc(c)).collect(),
            Page::Networking => self.net.cols.iter().map(|&c| PickCol::Net(c)).collect(),
            Page::Performance | Page::Users => return None,
        })
    }

    fn list_columns(&mut self, page: Page) -> Option<&mut Vec<Column>> {
        match page {
            Page::Applications => Some(&mut self.apps.view.columns),
            Page::Processes => Some(&mut self.procs.view.columns),
            Page::Services => Some(&mut self.svc.list.view.columns),
            Page::Networking => Some(&mut self.net.list.view.columns),
            Page::Performance | Page::Users => None,
        }
    }

    /// Shows `cols` on `page`'s list in their order, its first column first, and keeps them. A
    /// column still shown keeps its width, but for the one that filled the Services list
    /// ([`crate::svcpage::Svc::filler`]).
    pub(crate) fn set_cols(&mut self, page: Page, cols: Vec<PickCol>, ctx: &mut Ctx) {
        let Some(before) = self.shown_cols(page) else {
            return;
        };
        let mut widths: Vec<(PickCol, i32)> = match self.list_columns(page) {
            Some(list) => before
                .into_iter()
                .zip(list.iter().map(|c| c.width))
                .collect(),
            None => Vec::new(),
        };
        if page == Page::Services {
            let (f, _) = self.svc.filler();
            if f < widths.len() {
                widths.remove(f);
            }
        }
        match page {
            Page::Applications => {
                self.app_cols = TreeCol::shown(cols.into_iter().filter_map(PickCol::app));
                self.show_app_columns();
            }
            Page::Processes => {
                // Processes keeps dragged widths in `self.widths`, which `show_columns` reads.
                self.note_widths();
                self.columns = columns::shown(cols.into_iter().filter_map(PickCol::proc));
                self.show_columns();
                widths.clear();
            }
            Page::Services => {
                let picked = cols.into_iter().filter_map(PickCol::svc);
                self.svc.cols = selectcols::first_then(SvcCol::Name, picked);
                self.show_svc_columns();
                self.refit = true;
            }
            Page::Networking => {
                let picked = cols.into_iter().filter_map(PickCol::net);
                self.net.cols = selectcols::first_then(NetCol::Process, picked);
                self.net.show_columns();
                self.refresh_net();
                self.follow_hosts();
                self.refit = true;
            }
            Page::Performance | Page::Users => return,
        }
        let now = self.shown_cols(page).unwrap_or_default();
        if let Some(list) = self.list_columns(page) {
            for (c, col) in now.iter().zip(list.iter_mut()) {
                if let Some(&(_, w)) = widths.iter().find(|(k, _)| k == c) {
                    col.width = w;
                }
            }
        }
        if page == Page::Services {
            self.svc.keep_name_fit();
        }
        if page == Page::Applications {
            let keep = self.selected_line().map(|l| l.key.clone());
            self.relines(keep, ctx);
        }
        self.persist();
    }

    /// A title of `page`'s list dragged from column `from` to `to`; the first column stays.
    pub(crate) fn move_list_column(&mut self, page: Page, from: usize, to: usize, ctx: &mut Ctx) {
        let Some(mut cols) = self.shown_cols(page) else {
            return;
        };
        let n = cols.len();
        if from == 0 || to == 0 || from >= n || to >= n {
            return;
        }
        let c = cols.remove(from);
        cols.insert(to, c);
        self.set_cols(page, cols, ctx);
    }

    /// Select Columns for the open page's list.
    pub(crate) fn open_pick(&mut self) -> Reply {
        let page = self.page();
        let Some(shown) = self.shown_cols(page) else {
            return Reply::none();
        };
        self.pick_for = page;
        let mut pick = selectcols::pick(page, &shown);
        if let (Some(forms), Some(text)) = (&self.forms, &self.text) {
            pick.fit_text(text, forms.fonts.size_px, forms.text);
        }
        self.pick = Some(pick);
        Reply::redraw_all()
    }

    /// A right press at `(x, y)` on a title or divider of the open page's list in `r`: its
    /// header menu. None anywhere else.
    pub(crate) fn open_header_menu(&mut self, x: i32, y: i32, r: Rect, ctx: &Ctx) -> Option<Reply> {
        let page = self.page();
        let shown = self.shown_cols(page)?;
        let col = on_list!(self, |l| l.header_at(x, y, r, ctx)).flatten()?;
        let rows = selectcols::header_rows(page, &shown);
        let menu = (headermenu::header_menu(&rows, col, true).into_iter())
            .map(|(item, act)| (item, act.map(Act::Header)))
            .collect();
        self.popup = repriseapp::ctxmenu::Popup::open(menu, x, y, ctx, false);
        Some(Reply::redraw())
    }

    /// A header menu row, on the open page's list.
    pub(crate) fn header_act(&mut self, a: HeaderAct<PickCol>, ctx: &mut Ctx) -> Reply {
        let page = self.page();
        match a {
            HeaderAct::Toggle(c) => {
                let Some(mut cols) = self.shown_cols(page) else {
                    return Reply::none();
                };
                match cols.iter().position(|&k| k == c) {
                    Some(i) => {
                        cols.remove(i);
                    }
                    None => cols.push(c),
                }
                self.set_cols(page, cols, ctx);
                Reply::redraw()
            }
            HeaderAct::Fit(i) => self.fit_columns(i..i + 1, ctx),
            HeaderAct::FitAll => {
                let n = self.shown_cols(page).map_or(0, |c| c.len());
                self.fit_columns(0..n, ctx)
            }
            HeaderAct::More => self.open_pick(),
        }
    }

    fn fit_columns(&mut self, cols: std::ops::Range<usize>, ctx: &Ctx) -> Reply {
        let fitted = on_list!(self, |l| cols.fold(false, |f, i| l.fit_column(i, ctx) | f));
        if self.page() == Page::Processes {
            self.note_widths();
        }
        // The list's filling column ([`TaskMgr::fit_lists`]) takes up the change.
        self.refit = true;
        Reply {
            redraw: fitted == Some(true),
            ..Reply::none()
        }
    }
}

#[cfg(test)]
#[path = "headers_tests.rs"]
mod tests;
