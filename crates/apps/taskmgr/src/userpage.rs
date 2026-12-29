//! The Users page on [`TaskMgr`]: its list, its jobs, and what the [`users`] threads post back.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender};

use repriseapp::ctxmenu::item;
use repriseapp::detailslist::List;
use repriseapp::oneshot::MsgBox;
use repriseapp::{Poster, Reply};
use reprisekit::controls::listview::{self, Column};
use reprisekit::controls::menu::MenuItem;

use reprisekit::tr;

use crate::columns::turned;
use crate::users::{self, Job, May, Msg, Route, Row, Verb};
use crate::{Act, Ask, Page, Reach, TaskMgr};

/// The Users columns by their names in the state file, in table order.
pub const COL_KEYS: [&str; 5] = ["user", "full_name", "id", "status", "session"];

pub const FULL_NAME: usize = 1;
pub const FULL_NAME_W: i32 = 160;
pub const SESSION: usize = 4;

pub struct UsersPage {
    pub list: List,
    pub rows: Vec<Row>,
    /// What polkit may let this user do to others' sessions.
    pub may: May,
    /// The logind session the compositor runs in, read at start ([`crate::own_session`]).
    pub own: Option<String>,
    pub uid: u32,
    pub busy: HashSet<String>,
    /// The column sorted by, and whether ascending.
    pub sort: (usize, bool),
    pub reader: Option<Sender<()>>,
    pub rx: Receiver<Msg>,
    pub run_job: fn(Job, Poster<Msg>),
    /// Runs from the page's first showing on, once the window started.
    pub follow: Option<fn(Poster<Msg>)>,
    pub post: Poster<Msg>,
}

impl UsersPage {
    pub fn new(uid: u32) -> UsersPage {
        let (post, rx) = Poster::channel(repriseapp::waker());
        let mut list = List::new(vec![
            Column::new(&tr!("col-user-login"), 110),
            Column::new(&tr!("col-user-full-name"), FULL_NAME_W),
            Column::new(&tr!("col-session-id"), 50),
            Column::new(&tr!("column-status"), 90),
            Column::new(&tr!("col-session-client"), 160),
        ]);
        list.view.frame = true;
        list.view.sort = Some((0, true));
        list.view.sorts = true;
        list.view.full_row = true;
        UsersPage {
            list,
            rows: Vec::new(),
            may: May::default(),
            own: None,
            uid,
            busy: HashSet::new(),
            reader: None,
            sort: (0, true),
            post,
            rx,
            run_job: users::run,
            follow: None,
        }
    }
}

impl TaskMgr {
    pub(crate) fn read_users(&self) {
        if let Some(r) = &self.users.reader {
            let _ = r.send(());
        }
    }

    pub(crate) fn selected_session(&self) -> Option<&Row> {
        self.users.list.selected().and_then(|i| self.users.rows.get(i))
    }

    /// None where `verb` is not offered for the selected session, or a job is under way on it.
    pub(crate) fn session_route(&self, verb: Verb) -> Option<Route> {
        let u = &self.users;
        let s = &self.selected_session()?.session;
        let route = users::route(s, verb, u.own.as_deref(), u.uid, u.may);
        route.filter(|_| !u.busy.contains(&s.id))
    }

    /// Withdraws a Log Off question on a session no longer listed.
    pub(crate) fn take_users(&mut self, rows: Vec<Row>, may: May) {
        self.users.may = may;
        self.users.list.view.note = None;
        let keep = self.selected_session().map(|r| r.session.id.clone());
        self.asks.withdraw(|a| match a {
            Ask::LogOff(job) => !rows.iter().any(|r| r.session.id == job.id),
            _ => false,
        });
        self.users.rows = rows;
        self.show_users(keep);
    }

    /// `keep` stays selected.
    fn show_users(&mut self, keep: Option<String>) {
        let (col, ascending) = self.users.sort;
        let rows = &mut self.users.rows;
        if ascending {
            rows.sort_by_cached_key(|r| users::sort_key(r, col));
        } else {
            rows.sort_by_cached_key(|r| Reverse(users::sort_key(r, col)));
        }
        self.users.list.view.rows = (rows.iter())
            .map(|r| listview::Row::new(None, r.cells()).keyed(&r.session.id))
            .collect();
        let at = keep.and_then(|id| rows.iter().position(|r| r.session.id == id));
        self.users.list.view.selection.set_only(at);
        let n = rows.len();
        self.users.list.view.clamp_top(n.saturating_sub(1));
        self.refit = true;
    }

    pub(crate) fn sort_users(&mut self, col: usize) {
        self.users.sort = turned(self.users.sort, col, true);
        self.users.list.view.sort = Some(self.users.sort);
        let keep = self.selected_session().map(|r| r.session.id.clone());
        self.show_users(keep);
        self.persist();
    }

    pub(crate) fn session_menu(&self) -> Option<Vec<(MenuItem, Option<Act>)>> {
        let uid = self.selected_session()?.session.uid;
        let asks_admin = self.asks_admin(Reach::Session { uid });
        let row = |label: String, verb: Verb| {
            let live = self.session_route(verb).is_some();
            (item(&label, live).shield(asks_admin), Some(Act::Session(verb)))
        };
        Some(vec![
            row(tr!("users-disconnect"), Verb::Disconnect),
            row(tr!("users-log-off"), Verb::LogOff),
        ])
    }

    pub(crate) fn session_verb(&mut self, verb: Verb) -> Reply {
        let (Some(route), Some(r)) = (self.session_route(verb), self.selected_session()) else {
            return Reply::none();
        };
        let s = &r.session;
        let theirs = s.uid != self.users.uid;
        let asks_admin = self.asks_admin(Reach::Session { uid: s.uid });
        let job = Job { verb, id: s.id.clone(), user: named(r), route };
        if verb == Verb::Disconnect {
            self.run_user_job(job);
            return Reply::redraw();
        }
        let whose = if theirs { "theirs" } else { "mine" };
        let text = match job.route {
            Route::Compositor => tr!("log-off-own-text"),
            _ => tr!(
                "log-off-text",
                whose = whose,
                user = job.user.as_str(),
                session = job.id.as_str()
            ),
        };
        let b = MsgBox::warn(
            tr!("warning-title"),
            text,
            Some(repriseapp::box_icon(repriseapp::WARNING_ICON)),
        )
        .yes_no(1)
        .shielded(asks_admin);
        self.asks.ask(b, Ask::LogOff(job));
        Reply::redraw()
    }

    pub(crate) fn run_user_job(&mut self, job: Job) {
        self.users.busy.insert(job.id.clone());
        (self.users.run_job)(job, self.users.post.clone());
    }

    pub(crate) fn user_msgs(&mut self) {
        let got: Vec<Msg> = self.users.rx.try_iter().collect();
        let mut reread = false;
        for m in got {
            match m {
                Msg::Changed => reread = true,
                Msg::Listed { rows, may } => self.take_users(rows, may),
                Msg::Unread => self.users.list.view.note = Some(tr!("sessions-unread")),
                Msg::Done(job, r) => {
                    self.users.busy.remove(&job.id);
                    if let Err(Some(told)) = r {
                        let why = reprisebus::told_text!(told);
                        let user = job.user.as_str();
                        let text = match job.verb {
                            Verb::LogOff => tr!("log-off-failed", user = user, why = why),
                            Verb::Disconnect => tr!("disconnect-failed", user = user, why = why),
                        };
                        let icon = Some(repriseapp::box_icon(repriseapp::ERROR_ICON));
                        self.errors.show(&tr!("title"), text, icon);
                    }
                    reread = true;
                }
            }
        }
        if reread && self.page() == Page::Users {
            self.read_users();
        }
    }

    pub(crate) fn users_shown(&mut self) {
        if self.page() != Page::Users {
            return;
        }
        if let Some(follow) = self.users.follow.take() {
            follow(self.users.post.clone());
            let (post, own) = (&self.users.post, &self.users.own);
            self.users.reader.get_or_insert_with(|| users::spawn(post.clone(), own.clone()));
        }
        self.read_users();
    }
}

fn named(r: &Row) -> String {
    match r.full_name.trim() {
        "" => r.session.user.clone(),
        name => format!("{name} ({})", r.session.user),
    }
}

#[cfg(test)]
pub(crate) mod tests;
