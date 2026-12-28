//! The Privacy page's App Permissions list: the answers programs were given, and its Forget.

use crate::registry::Page;
use crate::wake::touching;
use crate::{SettingsApp, pages, registry, take};
use repriseapp::Reply;
use reprisefs::apps::AppEntry;
use reprisekit::keycap::shown_chord;
use reprisekit::tr;
use std::sync::mpsc::Receiver;

reprisexdg::names! {
    /// Its portal keeps it in the permission store's [`table`](Self::table): under the id
    /// [`name`](Self::name), or one id per restore token for screen sharing and remote control.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Kind {
        Location = "location",
        Camera = "camera",
        Background = "background",
        Screenshot = "screenshot",
        Wallpaper = "wallpaper",
        InputCapture = "input-capture",
        Usb = "usb-devices",
        ScreenCast = "screencast",
        RemoteDesktop = "remote-desktop",
    }
}

impl Kind {
    pub(crate) fn label(self) -> String {
        match self {
            Kind::Location => tr!("permissions-location"),
            Kind::Camera => tr!("permissions-use-the-camera"),
            Kind::Background => tr!("permissions-run-in-background"),
            Kind::Screenshot => tr!("permissions-screenshots"),
            Kind::Wallpaper => tr!("permissions-change-desktop-background"),
            Kind::InputCapture => tr!("permissions-capture-keyboard-and-mouse"),
            Kind::Usb => tr!("permissions-use-usb-devices"),
            Kind::ScreenCast => tr!("permissions-share-the-screen"),
            Kind::RemoteDesktop => tr!("permissions-remote-control"),
        }
    }

    pub(crate) fn table(self) -> &'static str {
        match self {
            Kind::Camera => "devices",
            _ => self.name(),
        }
    }

    fn by_restore_token(self) -> bool {
        matches!(self, Kind::ScreenCast | Kind::RemoteDesktop)
    }

    /// `None` for an answer the portal still asks. A location answer is `[accuracy, last use]`, and
    /// any accuracy but `NONE` allows; the others start with `yes`, `no` or `ask`.
    fn allows(self, values: &[String]) -> Option<bool> {
        let first = values.first().map(String::as_str);
        match (self, first) {
            (Kind::Location, a) => Some(a.is_some_and(|a| a != "NONE")),
            (_, Some("yes")) => Some(true),
            (_, Some("no")) => Some(false),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) app: String,
    pub(crate) values: Vec<String>,
    /// One of its remembered remote control grants also answers permission prompts.
    pub(crate) prompts: bool,
    pub(crate) ids: Vec<String>,
}

/// The values of a table kept under the id of `kind`, by app id.
pub(crate) fn by_id(kind: Kind, apps: Vec<(String, Vec<String>)>) -> Vec<Held> {
    let ids = vec![kind.name().to_string()];
    (apps.into_iter())
        .map(|(app, values)| Held { app, values, prompts: false, ids: ids.clone() })
        .collect()
}

/// Folds a table of restore tokens (token, whether it answers permission prompts, values by app id)
/// into one entry per program, sorted by app id.
pub(crate) fn by_token(
    tokens: impl IntoIterator<Item = (String, bool, impl IntoIterator<Item = (String, Vec<String>)>)>,
) -> Vec<Held> {
    let mut apps = std::collections::BTreeMap::<String, Held>::new();
    for (id, prompts, held) in tokens {
        for (app, values) in held {
            let h = apps.entry(app.clone()).or_insert(Held {
                app,
                values,
                prompts: false,
                ids: Vec::new(),
            });
            h.prompts |= prompts;
            h.ids.push(id.clone());
        }
    }
    let mut out: Vec<Held> = apps.into_values().collect();
    out.iter_mut().for_each(|h| h.ids.sort());
    out
}

/// From Reprise's own location prompt (`location.toml`) or a portal's permission store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PermissionAnswer {
    pub(crate) app: String,
    pub(crate) kind: Kind,
    pub(crate) allow: bool,
    /// It also answers permission prompts ([`Held::prompts`]).
    pub(crate) prompts: bool,
    /// Its permission store ids; none for an answer Reprise's own prompt keeps.
    pub(crate) ids: Vec<String>,
}

/// An answer still to ask is left out.
pub(crate) fn permission_answers(
    agent: std::collections::BTreeMap<String, bool>,
    portal: Vec<(Kind, Vec<Held>)>,
) -> Vec<PermissionAnswer> {
    let agent = agent.into_iter().map(|(app, allow)| PermissionAnswer {
        app,
        kind: Kind::Location,
        allow,
        prompts: false,
        ids: Vec::new(),
    });
    let portal = portal.into_iter().flat_map(|(kind, apps)| {
        apps.into_iter().filter_map(move |h| {
            Some(PermissionAnswer {
                allow: kind.allows(&h.values)?,
                app: h.app,
                kind,
                prompts: h.prompts,
                ids: h.ids,
            })
        })
    });
    agent.chain(portal).collect()
}

impl PermissionAnswer {
    pub(crate) fn label(&self) -> String {
        match self.prompts {
            true => tr!("permissions-remote-control-prompts"),
            false => self.kind.label(),
        }
    }
}

fn tokens(
    kind: Kind,
    entries: Vec<reprisebus::permissions::Entry>,
) -> impl Iterator<Item = (String, bool, std::collections::HashMap<String, Vec<String>>)> {
    entries.into_iter().map(move |e| {
        let prompts =
            kind == Kind::RemoteDesktop && reprisebus::permissions::answers_prompts(&e.data);
        (e.id, prompts, e.apps)
    })
}

/// The tables read before the store stopped answering, and whether it did. A computer without the
/// store has nothing to read.
fn portal_answers() -> (Vec<(Kind, Vec<Held>)>, bool) {
    use reprisebus::permissions::{answers, entries};
    let mut out = Vec::new();
    for kind in Kind::ALL {
        let t = kind.table();
        let held = match kind.by_restore_token() {
            true => reprisebus::session()
                .and_then(|conn| reprisebus::wait(entries(&conn, t)))
                .map(|e| by_token(tokens(kind, e))),
            false => answers(t, kind.name()).map(|apps| by_id(kind, apps)),
        };
        match held {
            Ok(held) => out.push((kind, held)),
            Err(e) if reprisebus::error::not_installed(&e) => break,
            Err(e) => {
                log::warn!("no app permissions from the permission store: {e}");
                return (out, true);
            }
        }
    }
    (out, false)
}

/// The portal leaves another desktop's tokens in the store, and all of them when it can't start, so
/// the store entry goes too. Returns whether the program still shares or controls. Blocking.
fn forget(a: &PermissionAnswer, location_file: &std::path::Path) -> Result<bool, String> {
    if a.ids.is_empty() {
        let forgot = repriseconf::location::forget_in(location_file, &a.app);
        return forgot.map(|()| false).map_err(|e| reprisekit::ioerr::why_ended(&e));
    }
    let table = a.kind.table();
    let goes_on = match a.kind.by_restore_token() {
        true => forget_grants(table, &a.app)?,
        false => None,
    };
    (a.ids.iter()).try_for_each(|id| delete_from_store(table, id, &a.app))?;
    Ok(goes_on.unwrap_or(false))
}

/// Tests record it in [`FORGOTTEN`] under no id, and [`GOES_ON`] answers.
fn forget_grants(table: &str, app: &str) -> Result<Option<bool>, String> {
    #[cfg(test)]
    {
        FORGOTTEN.with_borrow_mut(|f| f.push([table, "", app].map(String::from)));
        Ok(Some(GOES_ON.get()))
    }
    #[cfg(not(test))]
    reprisebus::permissions::forget_grants(table, app)
        .map_err(|e| why(reprisebus::error::to_tell(e, || false)))
}

/// Tests record it in [`FORGOTTEN`] instead.
fn delete_from_store(table: &str, id: &str, app: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        FORGOTTEN.with_borrow_mut(|f| f.push([table, id, app].map(String::from)));
        Ok(())
    }
    #[cfg(not(test))]
    reprisebus::permissions::forget(table, id, app)
        .map_err(|e| why(reprisebus::error::to_tell(e, || false)))
}

#[cfg(not(test))]
fn why(told: Option<reprisebus::polkit::Told>) -> String {
    told.map(|told| reprisebus::told_text!(told)).unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    pub(crate) static FORGOTTEN: std::cell::RefCell<Vec<[String; 3]>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Whether the program a test has the portal forget goes on sharing.
    pub(crate) static GOES_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Debug, Default)]
pub(crate) struct PermissionList {
    pub(crate) answers: Vec<PermissionAnswer>,
    pub(crate) rows: Vec<(String, String, bool)>,
    pub(crate) icons: Vec<Option<String>>,
    /// The store did not give every answer.
    pub(crate) unread: bool,
}

/// Its name and icon. The portals file the programs they could not name under the empty id.
pub(crate) fn program(app: &str, entries: &[AppEntry]) -> (String, Option<String>) {
    match reprisefs::apps::entry_of_app_id(entries, app) {
        Some(e) => (e.name.clone(), e.icon.clone()),
        None if app.is_empty() => (tr!("permissions-unidentified-programs"), None),
        None => (app.into(), None),
    }
}

/// Sorted by the program's name.
fn read_permissions(file: &std::path::Path) -> PermissionList {
    let (portal, unread) = portal_answers();
    let answers = permission_answers(repriseconf::location::load_from(file), portal);
    let entries = if answers.is_empty() {
        Vec::new()
    } else {
        reprisefs::apps::scan(&reprisefs::apps::default_dirs())
    };
    let mut named: Vec<_> = answers
        .into_iter()
        .map(|a| {
            let (name, icon) = program(&a.app, &entries);
            (name, icon, a)
        })
        .collect();
    named.sort_by_cached_key(|(name, ..)| reprisekit::names::natural_key(name));
    let mut list = PermissionList { unread, ..Default::default() };
    for (name, icon, a) in named {
        list.rows.push((name, a.label(), a.allow));
        list.icons.push(icon);
        list.answers.push(a);
    }
    list
}

pub(crate) struct Forgetting {
    answer: PermissionAnswer,
    /// The row's name of the program: the row may go before the job is done.
    name: String,
    done: Receiver<Result<bool, String>>,
}

impl SettingsApp {
    /// Reads the list off the loop when the Privacy page first shows, and again once
    /// `permissions_due`: the permission store can take seconds to answer. The rows stay until a
    /// later answer.
    pub(crate) fn ensure_permissions(&mut self) {
        if !self.permissions_due
            || self.reading_permissions.is_some()
            || registry::open(&self.sheet) != Page::Privacy
        {
            return;
        }
        self.permissions_due = false;
        let first = !std::mem::replace(&mut self.permissions_followed, true);
        if first {
            self.follow_permissions();
            pages::show_permissions_loading(&mut self.permissions);
        }
        let file = self.location_file.clone();
        self.reading_permissions = Some(self.spawn(move || read_permissions(&file)));
        self.sync_forget();
    }

    fn follow_permissions(&mut self) {
        self.follow_file(&self.location_file.clone(), self.permissions_touched.clone());
        let Some(waker) = &self.waker else {
            return;
        };
        let changed = touching(waker, self.permissions_touched.clone());
        std::thread::spawn(move || {
            if let Err(e) = reprisebus::permissions::follow(changed) {
                log::warn!("the permission store is not followed: {e}");
            }
        });
    }

    pub(crate) fn show_permissions(&mut self, found: PermissionList) {
        let picked = (self.permissions.selection.picked())
            .and_then(|i| self.permission_answers.get(i))
            .and_then(|p| {
                let same = |a: &PermissionAnswer| a.app == p.app && a.kind == p.kind;
                found.answers.iter().position(same)
            });
        self.permission_icons = found.icons;
        self.permission_icons_due = true;
        self.permission_answers = found.answers;
        self.permissions.selection.set_only(picked);
        pages::fill_permissions(&mut self.permissions, &found.rows);
        let note = found.unread.then(|| tr!("permissions-unread", key = shown_chord("F5")));
        self.sheet.pages[Page::Privacy.index()].set_lines(pages::PERMISSIONS_NOTE, note.as_slice());
        self.sync_forget();
    }

    pub(crate) fn sync_forget(&mut self) {
        // The loading row can be picked too, and names no answer.
        let picked = self.permissions.selection.picked();
        let on =
            self.forgetting.is_none() && picked.is_some_and(|i| i < self.permission_answers.len());
        self.sheet.pages[Page::Privacy.index()].set_enabled(pages::FORGET, on);
    }

    /// Waits for no Apply. The store and the portal can take seconds, so the job runs off the loop
    /// and the row goes when it is done.
    pub(crate) fn forget_permission(&mut self) -> Reply {
        let Some((answer, row)) = (self.permissions.selection.picked())
            .filter(|_| self.forgetting.is_none())
            .and_then(|i| Some((self.permission_answers.get(i)?, self.permissions.rows.get(i)?)))
        else {
            return Reply::none();
        };
        let (answer, name) = (answer.clone(), row.cells[0].clone());
        let (job, file) = (answer.clone(), self.location_file.clone());
        let done = self.spawn_or_run(move || forget(&job, &file));
        self.forgetting = Some(Forgetting { answer, name, done });
        self.sync_apply();
        Reply::redraw()
    }

    /// True when the page changed.
    pub(crate) fn forget_done(&mut self) -> bool {
        let Some(f) = &self.forgetting else {
            return false;
        };
        let forgot = match take(&f.done) {
            Ok(None) => return false,
            Ok(Some(r)) => r,
            Err(()) => Err("the job ended without a result".into()),
        };
        let Some(Forgetting { answer: a, name, .. }) = self.forgetting.take() else {
            return false;
        };
        match forgot {
            Ok(goes_on) => {
                if let Some(i) = self.permission_answers.iter().position(|x| *x == a) {
                    self.permission_answers.remove(i);
                    self.permission_icons.remove(i);
                    self.permissions.rows.remove(i);
                    self.permissions.selection.set_only(None);
                }
                if goes_on {
                    let text = match a.kind {
                        Kind::RemoteDesktop => tr!("permissions-controls-on", name = name),
                        _ => tr!("permissions-shares-on", name = name),
                    };
                    let over = self.dialog_up().unwrap_or(repriseapp::MAIN);
                    let icon = Some(repriseapp::box_icon(repriseapp::INFO_ICON));
                    (self.error).inform_over(over, &tr!("lib-reprise-settings"), text, icon);
                }
            }
            Err(e) => {
                log::warn!("forget the {} answer for {}: {e}", a.kind.name(), a.app);
                self.fail(&tr!(
                    "permissions-the-answer-could-not-be-forgotten",
                    name = name,
                    why = e
                ));
                self.permissions_due = true;
                self.ensure_permissions();
            }
        }
        self.sync_apply();
        true
    }
}
