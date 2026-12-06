//! Task Manager's side of the details sheets: one window per process, each sample fed to the
//! sheets open, and the sheets' events, drawing and access nodes.

use std::time::Instant;

use repriseapp::{Child, Ctx, Event, Reply, WinId};
use reprisekit::access::Tree;
use reprisekit::controls::propsheet;
use reprisekit::raster::Canvas;

use super::lists::Took;
use super::{Outcome, Sheet, Tab};
use crate::sample::{ProcRow, Watch};
use crate::{Page, TaskMgr, worker};

impl TaskMgr {
    /// Details... on the selected process, the selected program's process (the one Go To Process
    /// selects), or the process holding the selected socket.
    pub(crate) fn open_details(&mut self) -> Reply {
        if self.page() == Page::Networking {
            return match self.conn_process().cloned() {
                Some(row) => self.open_details_of(&row),
                None => Reply::none(),
            };
        }
        let program = || {
            let pid = self.process_of(self.selected_app()?)?;
            self.proc_rows.iter().find(|p| p.pid == pid)
        };
        match self.selected_proc().or_else(program).cloned() {
            Some(row) => self.open_details_of(&row),
            None => Reply::none(),
        }
    }

    /// `row`'s sheet, raised where it is already open, else opened and read at once.
    fn open_details_of(&mut self, row: &ProcRow) -> Reply {
        let key = (row.pid, row.start);
        if let Some(s) = self.details.iter().find(|s| s.key == key && !s.ended) {
            return Reply {
                raise: Some(s.win),
                ..Reply::none()
            };
        }
        self.windows_opened += 1;
        let mut sheet = Sheet::new(repriseapp::window_id(self.windows_opened), row);
        let parent = (self.snap.procs.iter()).find(|p| p.pid == row.ppid);
        sheet.show_row(row, parent);
        self.details.push(sheet);
        self.watch_details();
        self.send(worker::Cmd::Now);
        Reply::redraw_all()
    }

    /// Tells the sampler which processes the open sheets show, and which show their sockets.
    fn watch_details(&self) {
        let watch = (self.details.iter())
            .filter(|s| !s.ended)
            .map(|s| Watch {
                key: s.key,
                sockets: s.list_tab() == Some(Tab::Files),
            })
            .collect();
        self.send(worker::Cmd::Watch(watch));
        self.want_readings();
    }

    /// Feeds the last sample to the open sheets. One with no reading follows its list row and
    /// ends once the row goes, unless the whole list came out empty, as a failed `/proc` read gives.
    pub(crate) fn feed_details(&mut self, now: Instant) {
        let mut ended = false;
        let snap = &self.snap;
        for s in self.details.iter_mut().filter(|s| !s.ended) {
            let row = (snap.procs.iter()).find(|p| (p.pid, p.start) == s.key);
            match (snap.details.get(&s.key), row) {
                (Some(Some(r)), row) => {
                    let parent = (snap.procs.iter()).find(|p| p.pid == r.ppid);
                    s.update(now, r, row, parent);
                }
                (None, Some(row)) => {
                    let parent = (snap.procs.iter()).find(|p| p.pid == row.ppid);
                    s.follow_row(row, parent);
                }
                (None, None) if snap.procs.is_empty() => {}
                (Some(None), _) | (None, None) => {
                    s.end();
                    ended = true;
                }
            }
        }
        if ended {
            self.watch_details();
        }
    }

    pub(crate) fn owns_details(&self, win: WinId) -> bool {
        self.details.iter().any(|s| s.win == win)
    }

    pub(crate) fn details_children(&self, theme: &reprisekit::theme::Theme) -> Vec<Child> {
        (self.details.iter())
            .map(|s| Child {
                id: s.win,
                title: s.title(),
                size: theme.text.size(super::CLIENT),
                fixed: true,
                modal: false,
            })
            .collect()
    }

    pub(crate) fn details_event(&mut self, win: WinId, ev: Event, ctx: &Ctx) -> Reply {
        let Some(i) = self.details.iter().position(|s| s.win == win) else {
            return Reply::none();
        };
        let s = &mut self.details[i];
        let files = |s: &Sheet| s.list_tab() == Some(Tab::Files);
        let had_files = files(s);
        let out = match ev {
            Event::CloseRequest => Outcome::Close,
            ev => match s.list_input(&ev, ctx) {
                Took::Taken { redraw: true } => Outcome::Redraw,
                Took::Taken { redraw: false } => Outcome::None,
                Took::Pass { redraw } => {
                    match repriseapp::keys::sheet_input(&mut s.sheet, &ev, ctx).map(|e| s.event(e))
                    {
                        Some(Outcome::None) | None if redraw => Outcome::Redraw,
                        Some(out) => out,
                        None => return Reply::none(),
                    }
                }
            },
        };
        s.sync_lists();
        if files(s) != had_files && !s.ended {
            self.watch_details();
            if !had_files {
                self.send(worker::Cmd::Now);
            }
        }
        match out {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Close => {
                self.details.remove(i);
                self.watch_details();
                Reply::redraw_all()
            }
            Outcome::OpenParent(key) => {
                let parent = (self.snap.procs.iter()).find(|p| (p.pid, p.start) == key);
                match parent.cloned() {
                    Some(row) => self.open_details_of(&row),
                    None => Reply::none(),
                }
            }
        }
    }

    /// Draws sheet window `win`; false when it is none of theirs.
    pub(crate) fn draw_details(&self, win: WinId, c: &mut Canvas, ctx: &Ctx) -> bool {
        let Some(s) = self.details.iter().find(|s| s.win == win) else {
            return false;
        };
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), forms.colors.button_face);
        let p = reprisekit::look::Paint {
            s: 1,
            ..forms.paint()
        };
        propsheet::draw(c, &ctx.text, &p, &s.sheet, true, forms.fonts.size_px);
        s.draw_list(c, ctx, &p, forms.fonts.size_px);
        true
    }

    /// Adds sheet window `win`'s nodes; false when it is none of theirs.
    pub(crate) fn access_details(&self, win: WinId, tree: &mut Tree, ctx: &Ctx) -> bool {
        let Some(s) = self.details.iter().find(|s| s.win == win) else {
            return false;
        };
        let px = ctx.forms().fonts.size_px;
        let panel = repriseapp::oneshot::access_sheet(&s.sheet, tree, &ctx.text, px);
        s.access_list(tree, panel, ctx);
        true
    }
}
