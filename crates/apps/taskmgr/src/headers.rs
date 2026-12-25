//! The columns of the Applications, Processes, Services and Networking lists: the header menu, a
//! dragged title and Select Columns. A column shown again goes last.

use repriseapp::headermenu::{self, HeaderAct};
use repriseapp::{Ctx, Reply};
use reprisekit::controls::listview::Column;
use reprisekit::raster::Rect;

use crate::apptree::Col as TreeCol;
use crate::columns::{Cols, Column as ProcColumn, Shown, at};
use crate::netpage::Col as NetCol;
use crate::selectcols;
use crate::svcpage::SvcCol;
use crate::{Act, Page, TaskMgr};

impl TaskMgr {
    /// By their rows in the page's table ([`Cols::SPECS`]); None where they are fixed.
    pub(crate) fn shown_cols(&self, page: Page) -> Option<Vec<usize>> {
        fn rows<C: Cols>(shown: &Shown<C>) -> Vec<usize> {
            shown.order.iter().map(|&c| at(c)).collect()
        }
        Some(match page {
            Page::Applications => rows(&self.app_cols),
            Page::Processes => rows(&self.columns),
            Page::Services => rows(&self.svc.cols),
            Page::Networking => rows(&self.net.cols),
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

    /// A column still shown keeps its width.
    pub(crate) fn set_cols(&mut self, page: Page, cols: Vec<usize>, ctx: &mut Ctx) {
        let Some(before) = self.shown_cols(page) else {
            return;
        };
        let mut widths: Vec<(usize, i32)> = match self.list_columns(page) {
            Some(list) => before.into_iter().zip(list.iter().map(|c| c.width)).collect(),
            None => Vec::new(),
        };
        // Processes and Services read the widths the user set back as they show their columns.
        self.note_widths();
        if matches!(page, Page::Processes | Page::Services) {
            widths.clear();
        }
        match page {
            Page::Applications => {
                self.app_cols.set(cols.iter().map(|&i| TreeCol::SPECS[i].col));
                self.show_app_columns();
            }
            Page::Processes => {
                self.columns.set(cols.iter().map(|&i| ProcColumn::SPECS[i].col));
                self.show_columns();
            }
            Page::Services => {
                self.svc.cols.set(cols.iter().map(|&i| SvcCol::SPECS[i].col));
                self.show_svc_columns();
                self.refit = true;
            }
            Page::Networking => {
                self.net.cols.set(cols.iter().map(|&i| NetCol::SPECS[i].col));
                self.net.cols.show(&mut self.net.list.view);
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
        if page == Page::Applications {
            let keep = self.selected_line().map(|l| l.key.clone());
            self.relines(keep, ctx);
        }
        self.persist();
    }

    /// The first column stays.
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

    /// None off a title or divider.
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

    pub(crate) fn header_act(&mut self, a: HeaderAct<usize>, ctx: &mut Ctx) -> Reply {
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
        self.note_widths();
        // The list's filling column ([`TaskMgr::fit_lists`]) takes up the change.
        self.refit = true;
        Reply { redraw: fitted == Some(true), ..Reply::none() }
    }
}

#[cfg(test)]
#[path = "headers_tests.rs"]
mod tests;
