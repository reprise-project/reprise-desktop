//! The Users page on [`TaskMgr`]: its list, Log Off (asked first) and Disconnect on the selected
//! session, and what the [`users`] threads post back.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};

use repriseapp::detailslist::List;
use repriseapp::oneshot::MsgBox;
use repriseapp::{Ctx, Reply};
use reprisekit::controls::listview::{self, Column};
use reprisekit::controls::msgbox::Fields;
use reprisekit::tr;

use crate::users::{self, Allowed, Job, May, Msg, Post, Route, Row, Verb};
use crate::{Ask, Page, TaskMgr};

/// The Users columns by their names in the state file, in table order.
pub const COL_KEYS: [&str; 5] = ["user", "full_name", "id", "status", "session"];

/// The column that takes the room the others leave, and its own width.
pub const FULL_NAME: usize = 1;
pub const FULL_NAME_W: i32 = 160;

pub struct UsersPage {
    pub list: List,
    /// Every row read, sorted as the list shows them.
    pub rows: Vec<Row>,
    /// What polkit may let this user do to others' sessions.
    pub may: May,
    /// The logind session the compositor runs in, read at start ([`crate::own_session`]).
    pub own: Option<String>,
    /// The user Task Manager runs as.
    pub uid: u32,
    /// The sessions a job is under way on, by id.
    pub busy: HashSet<String>,
    /// The column sorted by, and whether ascending.
    pub sort: (usize, bool),
    pub reader: Option<Sender<()>>,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    /// A job off the event loop ([`users::run`]).
    pub run_job: fn(Job, Post),
    /// Follows logind's changes ([`users::follow`]), from the page's first showing.
    pub follow: fn(Post),
    pub post: Option<Post>,
    pub following: bool,
}

impl UsersPage {
    pub fn new(uid: u32) -> UsersPage {
        let (tx, rx) = channel();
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
            may: May::ALL,
            own: None,
            uid,
            busy: HashSet::new(),
            reader: None,
            sort: (0, true),
            tx,
            rx,
            run_job: users::run,
            follow: users::follow,
            post: None,
            following: false,
        }
    }
}

impl TaskMgr {
    fn users_post(&self, ctx: &Ctx) -> Post {
        Post {
            tx: self.users.tx.clone(),
            wake: ctx.wake.clone(),
        }
    }

    pub(crate) fn read_users(&self) {
        if let Some(r) = &self.users.reader {
            let _ = r.send(());
        }
    }

    pub(crate) fn selected_session(&self) -> Option<&Row> {
        self.users
            .list
            .selected()
            .and_then(|i| self.users.rows.get(i))
    }

    /// What the buttons may do on the selected session; nothing while a job is under way on it.
    pub(crate) fn session_allowed(&self) -> Allowed {
        match self.selected_session() {
            Some(r) if !self.users.busy.contains(&r.session.id) => {
                users::allowed(r, self.users.own.as_deref(), self.users.uid, self.users.may)
            }
            _ => Allowed::default(),
        }
    }

    /// Takes a fresh read, withdrawing a Log Off question on a session no longer listed.
    pub(crate) fn take_users(&mut self, rows: Vec<Row>, may: May) {
        self.users.may = may;
        let keep = self.selected_session().map(|r| r.session.id.clone());
        self.asks.withdraw(|a| match a {
            Ask::LogOff(job) => !rows.iter().any(|r| r.session.id == job.id),
            _ => false,
        });
        self.users.rows = rows;
        self.show_users(keep);
    }

    /// Sorts the rows into the list, `keep` selected.
    fn show_users(&mut self, keep: Option<String>) {
        let (col, ascending) = self.users.sort;
        let rows = &mut self.users.rows;
        if ascending {
            rows.sort_by_cached_key(|r| users::sort_key(r, col));
        } else {
            rows.sort_by_cached_key(|r| Reverse(users::sort_key(r, col)));
        }
        self.users.list.view.rows = (rows.iter())
            .map(|r| listview::Row {
                icon: None,
                cells: r.cells(),
            })
            .collect();
        let at = keep.and_then(|id| rows.iter().position(|r| r.session.id == id));
        self.users.list.view.selection.set_only(at);
        let n = rows.len();
        self.users.list.view.clamp_top(n.saturating_sub(1));
    }

    pub(crate) fn sort_users(&mut self, col: usize) {
        let ascending = match self.users.sort {
            (old, asc) if old == col => !asc,
            _ => true,
        };
        self.users.sort = (col, ascending);
        self.users.list.view.sort = Some((col, ascending));
        let keep = self.selected_session().map(|r| r.session.id.clone());
        self.show_users(keep);
        self.persist();
    }

    /// `verb` on the selected session: Log Off asks first, Disconnect runs at once.
    pub(crate) fn session_verb(&mut self, verb: Verb, ctx: &mut Ctx) -> Reply {
        let allowed = self.session_allowed();
        let live = match verb {
            Verb::LogOff => allowed.log_off,
            Verb::Disconnect => allowed.disconnect,
        };
        let Some(r) = self.selected_session().filter(|_| live) else {
            return Reply::none();
        };
        let s = &r.session;
        let job = Job {
            verb,
            id: s.id.clone(),
            user: named(r),
            route: users::route(s, verb, self.users.own.as_deref(), self.users.uid),
            mine: s.uid == self.users.uid,
        };
        if verb == Verb::Disconnect {
            self.run_user_job(job, ctx);
            return Reply::redraw();
        }
        let whose = if job.mine { "mine" } else { "theirs" };
        let text = match job.route {
            Route::Compositor => tr!("log-off-own-text"),
            _ => tr!(
                "log-off-text",
                whose = whose,
                user = job.user.as_str(),
                session = job.id.as_str()
            ),
        };
        // logind ends the user's own sessions unasked.
        let asks_admin = job.route == Route::Logind && !job.mine && !self.admin;
        let b = MsgBox::new(
            tr!("warning-title"),
            Fields {
                text,
                icon: Some(ctx.box_icon(repriseapp::WARNING_ICON)),
                buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                default: 1,
                min_text_h: None,
                min_w: 0,
                max_w: repriseapp::dialog_max_w(),
                shield: [asks_admin, false, false],
            },
        )
        .sounding(repriseapp::sound::Event::Warning);
        self.asks.ask(b, Ask::LogOff(job));
        Reply::redraw()
    }

    pub(crate) fn run_user_job(&mut self, job: Job, ctx: &Ctx) {
        self.users.busy.insert(job.id.clone());
        (self.users.run_job)(job, self.users_post(ctx));
    }

    /// Takes what the threads posted: rows, ended jobs (telling a failure), and logind's changes,
    /// which read the rows again while the page shows.
    pub(crate) fn user_msgs(&mut self, ctx: &mut Ctx) {
        let got: Vec<Msg> = self.users.rx.try_iter().collect();
        let mut reread = false;
        for m in got {
            match m {
                Msg::Changed => reread = true,
                Msg::Listed { rows, may } => self.take_users(rows, may),
                Msg::Done(job, r) => {
                    self.users.busy.remove(&job.id);
                    if let Err(Some(told)) = r {
                        let why = reprisebus::told_text!(told);
                        let user = job.user.as_str();
                        let text = match job.verb {
                            Verb::LogOff => tr!("log-off-failed", user = user, why = why),
                            Verb::Disconnect => tr!("disconnect-failed", user = user, why = why),
                        };
                        let icon = Some(ctx.box_icon(repriseapp::ERROR_ICON));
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

    /// The Users page opened: its rows are read afresh, and logind's changes followed from now
    /// on.
    pub(crate) fn users_shown(&mut self) {
        if self.page() != Page::Users {
            return;
        }
        if !self.users.following
            && let Some(post) = self.users.post.clone()
        {
            self.users.following = true;
            (self.users.follow)(post);
        }
        self.read_users();
    }
}

/// The session's user as a box names them: the full name with the login, or the login alone.
fn named(r: &Row) -> String {
    match r.full_name.trim() {
        "" => r.session.user.clone(),
        name => format!("{name} ({})", r.session.user),
    }
}

#[cfg(test)]
pub(crate) mod tests;
