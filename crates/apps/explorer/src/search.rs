//! The toolbar's Search field. As it is typed in, the folder shown narrows to the names holding
//! its text, and the items its terms admit ([`reprisefs::search::terms`]), once the text has held
//! still [`NARROW_AFTER`]; an emptied field shows the whole
//! folder at once. The narrowing filters the folder's last listing in memory, so typing reads
//! nothing; an item New makes stays shown until its name's edit ends. A narrowing that leaves
//! nothing says so and points at Enter. Enter runs [`reprisefs::search`] rooted at the folder
//! shown, subfolders included, on a listing thread, and its results take the folder's place in
//! the view until the field is emptied, Escape, Back or a navigation, each of which empties the
//! field. A refresh searches again for the same text. New over results ends the search: the item
//! is made in the folder's listing, where its rename field opens, as the results would neither
//! name it past the folder's names nor list it. While the field takes the keyboard, its terms list
//! ([`reprisekit::controls::searchterms`]) offers the terms' keys and values.

use crate::commands::Command;
use crate::place::{self, Listed, Place};
use crate::{AfterRead, Explorer, Focus, NoteAct, Read};
use repriseapp::listicons::ReadIcons;
use repriseapp::{Ctx, Reply};
use reprisefs::apps::MimeDb;
use reprisefs::mimetree::MimeTree;
use reprisefs::netshare::Share;
use reprisefs::search::Query;
use reprisefs::search::terms::{self, Calendar, Kind, Period, SizeRange, Terms};
use reprisekit::controls::droplist;
use reprisekit::controls::searchterms::{TermKey, TermValue};
use reprisekit::controls::shellview;
use reprisekit::raster::Rect;
use reprisekit::tr;
use reprisexdg::worker::StopOnDrop;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

/// A folder change re-runs the search no sooner than this after the last run started.
pub(crate) const RERUN_AFTER: Duration = Duration::from_secs(5);
/// How long the field's text holds still before the folder narrows to it.
pub(crate) const NARROW_AFTER: Duration = Duration::from_millis(250);

/// The field's text as a narrowing of the folder shown: the view keeps the names holding
/// `applied`, which follows the text `seen` in the field once `due` has passed, and `made`.
#[derive(Default)]
pub(crate) struct Narrow {
    pub applied: String,
    seen: String,
    due: Option<Instant>,
    /// An item New made, shown whatever the text until an edit of its name has opened and ended,
    /// or the text changes.
    made: Option<PathBuf>,
    /// An edit of `made`'s name has opened.
    made_edited: bool,
}

impl Narrow {
    /// Shows the item New made at `path` whatever the text ([`Narrow::made`]).
    pub(crate) fn hold(&mut self, path: PathBuf) {
        (self.made, self.made_edited) = (Some(path), false);
    }

    /// The part of `whole` the view shows ([`reprisefs::search::name_matches`]): matching names
    /// the terms admit, the item made and the one named `editing`, in the groups still holding one.
    pub(crate) fn view(&self, whole: &Read, editing: Option<&Path>) -> (Listed, ReadIcons) {
        let terms = Terms::parse(&self.applied, &Calendar::local());
        let tree = MimeTree::shared();
        let keep: Vec<bool> = (whole.listed.items.iter())
            .map(|it| {
                let folder = it.is_folder();
                let kind = Kind::of(folder, it.program.is_some(), it.mime.as_deref(), &tree);
                (reprisefs::search::name_matches(&terms.name, &it.name)
                    && terms.admits(kind, folder, it.size, it.modified))
                    || self.made.as_ref() == Some(&it.path)
                    || editing == Some(it.path.as_path())
            })
            .collect();
        (whole.listed.keeping(&keep), whole.icons.keeping(&keep))
    }
}

/// What was searched for and where.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asked {
    pub place: Place,
    pub text: String,
}

/// A search under way; dropping it stops the tool.
struct Running {
    serial: u64,
    asked: Asked,
    _cancel: StopOnDrop,
}

/// A search just started, for its thread.
pub(crate) struct Started {
    pub serial: u64,
    pub query: Query,
    pub cancel: Arc<AtomicBool>,
}

/// The search's state: the run under way, and what the view's results answer.
#[derive(Default)]
pub(crate) struct Search {
    serial: u64,
    running: Option<Running>,
    shown: Option<Asked>,
    /// The folder changed since the last run started, which searches again once it lands and
    /// [`RERUN_AFTER`] has passed.
    stale: bool,
    /// The folder changed, or a read of it was dropped, since this search began: ending it
    /// relists. Unlike `stale`, a re-run leaves it set.
    changed: bool,
    last_start: Option<Instant>,
    /// The re-run deadline a wake was asked for.
    armed: Option<Instant>,
    reach: Reach,
}

/// How far a search came.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Reach {
    #[default]
    All,
    /// It stopped at [`Query::limit`].
    Limit,
    /// It stopped after [`Query::budget`], of these seconds.
    Time(u64),
    NoTool,
}

/// What a held folder change asks for ([`Search::take_stale`]).
#[derive(Debug, PartialEq)]
pub(crate) enum Stale {
    None,
    Now,
    /// A wake at this instant, asked once per deadline.
    WakeAt(Instant),
}

impl Search {
    /// Whether Enter searches `place`'s folder and its subfolders: not in Computer, the Recycle
    /// Bin or a compressed folder.
    pub fn searches(place: &Place) -> bool {
        Self::root(place).is_some()
    }

    fn root(place: &Place) -> Option<PathBuf> {
        place.path().filter(|_| *place != Place::RecycleBin)
    }

    /// Starts a search for `text` under `place`'s folder, stopping one under way; its terms read
    /// kinds through `globs`. `None` for blank text or a place with no folder (Computer, the
    /// Recycle Bin).
    pub fn start(
        &mut self,
        place: &Place,
        text: &str,
        hidden: bool,
        globs: &Arc<MimeDb>,
    ) -> Option<Started> {
        let text = text.trim();
        let root = Self::root(place)?;
        if text.is_empty() {
            return None;
        }
        self.serial += 1;
        self.stale = false;
        self.last_start = Some(Instant::now());
        let terms = Terms::parse(text, &Calendar::local());
        let mut query = Query::folder(&terms.name, &root);
        terms.narrow(&mut query.filter, globs);
        query.filter.hidden = hidden;
        let stop = StopOnDrop::default();
        let cancel = stop.flag();
        self.running = Some(Running {
            serial: self.serial,
            asked: Asked { place: place.clone(), text: text.to_string() },
            _cancel: stop,
        });
        Some(Started { serial: self.serial, query, cancel })
    }

    /// Stops the run under way and drops the results; true when either was there.
    pub fn cancel(&mut self) -> bool {
        let had = self.running.is_some() || self.shown.is_some();
        self.running = None;
        self.shown = None;
        self.stale = false;
        self.changed = false;
        had
    }

    /// The run `serial` answered: true when it is the latest, whose results the view now shows.
    pub fn landed(&mut self, serial: u64, reach: Reach) -> bool {
        match self.running.take_if(|r| r.serial == serial) {
            Some(r) => {
                self.shown = Some(r.asked.clone());
                self.reach = reach;
                true
            }
            None => false,
        }
    }

    /// The folder watch saw a change: true when a run is under way or its results are shown,
    /// which keeps the change for [`Search::take_stale`] instead of restarting the walk.
    pub fn hold_change(&mut self) -> bool {
        let held = self.running.is_some() || self.shown.is_some();
        self.stale |= held;
        self.changed |= held;
        held
    }

    /// Whether a held change searches again: not while a run is under way, and not before
    /// [`RERUN_AFTER`] from the last run's start.
    pub fn take_stale(&mut self, now: Instant) -> Stale {
        if !self.stale || self.running.is_some() {
            return Stale::None;
        }
        let due = self.last_start.map_or(now, |t| t + RERUN_AFTER);
        if now >= due {
            self.stale = false;
            return Stale::Now;
        }
        match self.armed.replace(due) {
            Some(t) if t == due => Stale::None,
            _ => Stale::WakeAt(due),
        }
    }

    /// What the view's results answer.
    pub fn shown(&self) -> Option<&Asked> {
        self.shown.as_ref()
    }

    /// The run under way, else the results shown.
    pub fn asked(&self) -> Option<&Asked> {
        (self.running.as_ref().map(|r| &r.asked)).or(self.shown.as_ref())
    }

    /// Whether a run is under way.
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    /// Whether the listing this search started over may be out of date.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// A read of the folder was dropped for a run: the listing the run started over may be out
    /// of date.
    pub fn missed_read(&mut self) {
        self.changed = true;
    }

    /// What stands in place of the count of the items, given as `objects`.
    pub fn said(&self, objects: usize) -> Option<String> {
        if self.running() {
            return Some(tr!("search-running"));
        }
        self.shown.as_ref()?;
        match self.reach {
            Reach::All => None,
            Reach::Limit => Some(tr!("search-only-first", objects = objects)),
            Reach::Time(seconds) => Some(tr!("search-out-of-time", seconds = seconds)),
            Reach::NoTool => Some(reprisefs::search::no_tool()),
        }
    }

    /// The window's title while a search runs or its results are shown.
    pub fn caption(&self, shares: &[Share]) -> Option<String> {
        let a = self.asked()?;
        Some(tr!("search-caption", place = a.place.title_in(shares)))
    }
}

/// The title of a window opened to search the place titled `place`, before a search runs.
pub(crate) fn opened_caption(place: String) -> String {
    tr!("search-opened-caption", place = place)
}

/// The places the no-match note's buttons search again, in [`again_labels`]' order: the whole
/// file system, then home.
fn again_places() -> [Place; 2] {
    [Place::Folder(PathBuf::from("/")), Place::Home]
}

/// The no-match note's buttons.
pub(crate) fn again_labels() -> Vec<String> {
    vec![tr!("search-again-computer"), tr!("search-again-home")]
}

/// The terms list's keys and their values, each typing its term's English word.
pub(crate) fn term_keys() -> Vec<TermKey> {
    let values = |words: Vec<(&str, String)>| {
        (words.into_iter())
            .map(|(text, label)| TermValue { label, text: text.to_string() })
            .collect()
    };
    let kinds = Kind::ALL.map(|k| {
        let label = match k {
            Kind::Folder => tr!("search-kind-folder"),
            Kind::Document => tr!("search-kind-document"),
            Kind::Picture => tr!("search-kind-picture"),
            Kind::Music => tr!("search-kind-music"),
            Kind::Video => tr!("search-kind-video"),
            Kind::Program => tr!("search-kind-program"),
            Kind::Archive => tr!("search-kind-archive"),
        };
        (k.name(), label)
    });
    let sizes = SizeRange::ALL.map(|r| {
        let label = match r {
            SizeRange::Empty => tr!("search-size-empty"),
            SizeRange::Tiny => tr!("search-size-tiny"),
            SizeRange::Small => tr!("search-size-small"),
            SizeRange::Medium => tr!("search-size-medium"),
            SizeRange::Large => tr!("search-size-large"),
            SizeRange::Huge => tr!("search-size-huge"),
        };
        (r.name(), label)
    });
    let periods = Period::ALL.map(|p| {
        let label = match p {
            Period::Today => tr!("search-modified-today"),
            Period::Yesterday => tr!("search-modified-yesterday"),
            Period::Week => tr!("search-modified-week"),
            Period::Month => tr!("search-modified-month"),
            Period::Year => tr!("search-modified-year"),
        };
        (p.name(), label)
    });
    vec![
        TermKey {
            label: tr!("search-term-kind"),
            key: terms::KIND.into(),
            values: values(kinds.into()),
        },
        TermKey {
            label: tr!("search-term-size"),
            key: terms::SIZE.into(),
            values: values(sizes.into()),
        },
        TermKey {
            label: tr!("search-term-modified"),
            key: terms::MODIFIED.into(),
            values: values(periods.into()),
        },
    ]
}

/// A search's answer, read on its thread.
pub(crate) struct Found {
    serial: u64,
    reach: Reach,
    read: Read,
}

/// The tool behind a search: its paths, or None when no tool searches the folder.
pub(crate) type Runner = fn(&Query, &AtomicBool) -> Option<reprisefs::search::Found>;

impl Explorer {
    /// Follows the field's text after an event at `now`: a change narrows the folder
    /// [`NARROW_AFTER`] later, an emptied field at once; typing while a search runs or shows
    /// waits for Enter, and emptying the field ends it. The listing's reply, and whether a tick
    /// is wanted.
    pub(crate) fn follow_search_text(&mut self, now: Instant, ctx: &mut Ctx) -> (Reply, bool) {
        let text = self.navrow.search.text().trim();
        if text != self.narrow.seen {
            let after = if text.is_empty() { Duration::ZERO } else { NARROW_AFTER };
            self.narrow.seen = text.to_string();
            if text.is_empty()
                && let Some(left) = self.cancel_search(ctx)
            {
                return (left, false);
            }
            self.narrow.due = (self.search.asked().is_none()).then_some(now + after);
        }
        if let Some(made) = self.narrow.made.as_deref() {
            let editing = (self.sv.edit.as_ref())
                .and_then(|(i, _)| self.items.get(*i))
                .is_some_and(|it| it.path == made);
            if editing {
                self.narrow.made_edited = true;
            } else if self.narrow.made_edited {
                (self.narrow.made, self.narrow.made_edited) = (None, false);
                if !self.narrow.applied.is_empty() {
                    return (self.renarrow(ctx), self.narrow.due.is_some());
                }
            }
        }
        let Some(due) = self.narrow.due else {
            return (Reply::none(), false);
        };
        // A read of a place navigated to lands first.
        let elsewhere = (self.reading.as_ref()).is_some_and(|r| r.key.0 != self.place);
        if now < due || elsewhere {
            return (Reply::none(), true);
        }
        self.narrow.due = None;
        if self.narrow.applied == self.narrow.seen {
            return (Reply::none(), false);
        }
        self.narrow.applied = self.narrow.seen.clone();
        (self.narrow.made, self.narrow.made_edited) = (None, false);
        (self.renarrow(ctx), false)
    }

    /// The Search field, in the nav row under the shell layout, else in the toolbar band.
    pub(crate) fn search_rect(&self, ctx: &Ctx) -> Option<Rect> {
        match self.shell_layout(ctx) {
            Some(sl) => Some(sl.row.search),
            None => crate::window::search_field(self, ctx),
        }
    }

    /// The terms list's place under the Search field while it shows.
    pub(crate) fn terms_layout(&self, ctx: &Ctx) -> Option<droplist::Layout> {
        let field = self.search_rect(ctx)?;
        droplist::open_layout(&self.terms.list, field, None, &ctx.theme.controls())
    }

    /// The terms list follows the Search field: it shows while the field takes the keyboard, as
    /// wide as its rows need. Whether it changed.
    pub(crate) fn follow_terms(&mut self, ctx: &Ctx) -> bool {
        let focused = self.keyboard && self.focus == Focus::Search;
        let changed = self.terms.follow(focused, self.navrow.search.text());
        let (row_h, px) = (ctx.theme.controls().combo_row, ctx.theme.fonts.size_px);
        let need = droplist::rows_need(&self.terms.list, row_h, &ctx.text, px);
        changed | (std::mem::replace(&mut self.terms.list.min_width, need) != need)
    }

    /// A key for the terms list while the Search field takes the keyboard.
    pub(crate) fn terms_key(&mut self, k: &reprisekit::controls::form::Key) -> bool {
        self.terms.key(&mut self.navrow.search.edit, k)
    }

    /// A press at (`x`, `y`) on the terms list takes the row under it; `Some` when it was on
    /// the list.
    pub(crate) fn terms_press(&mut self, x: i32, y: i32, ctx: &Ctx) -> Option<Reply> {
        let lay = self.terms_layout(ctx)?;
        let row = droplist::list_hit(&self.terms.list, &lay, x, y)?;
        if let Some(i) = row {
            self.terms.take(&mut self.navrow.search.edit, i);
        }
        Some(Reply::redraw())
    }

    /// The pointer at (`x`, `y`) lights the terms list's row under it: whether it is on the list,
    /// and whether the light moved.
    pub(crate) fn terms_hover(&mut self, x: i32, y: i32, ctx: &Ctx) -> (bool, bool) {
        let Some(lay) = self.terms_layout(ctx) else {
            return (false, false);
        };
        let lit = self.terms.list.hover(droplist::hit(&self.terms.list, &lay, x, y));
        (lay.list.contains(x, y), lit)
    }

    /// Ctrl+F and F3: the keyboard goes to the Search field, its text selected.
    pub(crate) fn search_focus(&mut self) -> Reply {
        self.focus = Focus::Search;
        self.navrow.search.focus();
        Reply::redraw()
    }

    /// Enter in the Search field: searches the folder shown for the field's text, the caret left in
    /// the field to refine it; an answer later than the listing wait lands on a wake
    /// ([`Explorer::take_search`]).
    pub(crate) fn run_search(&mut self, ctx: &mut Ctx) -> Reply {
        let text = self.navrow.search.text().to_string();
        self.search_for(&text, ctx)
    }

    fn search_for(&mut self, text: &str, ctx: &mut Ctx) -> Reply {
        let hidden = self.folders.show_hidden;
        let Some(started) = self.search.start(&self.place, text, hidden, &self.globs) else {
            return Reply::none();
        };
        self.narrow.applied.clear();
        self.narrow.due = None;
        if let Some(r) = self.reading.take() {
            if r.key.0 == self.place {
                self.search.missed_read();
            }
            self.leave(r);
        }
        self.search_begun = self.departures.begin();
        let run = self.search_run;
        let globs = self.globs.clone();
        let place = self.place.clone();
        let scale = ctx.icons.scale();
        let sizes = shellview::listing_px(self.sv.mode, ctx.theme.text);
        let read = move || {
            let Started { serial, query, cancel } = started;
            let at = Instant::now() + query.budget;
            let found = run(&query, &cancel);
            let reach = match &found {
                None => Reach::NoTool,
                Some(found) if found.paths.len() >= query.limit => Reach::Limit,
                Some(found) if found.cut => Reach::Time(query.budget.as_secs()),
                Some(_) => Reach::All,
            };
            let halt = reprisefs::listing::Halt { at, cancel: &cancel };
            let items =
                reprisefs::listing::items_at(&found.unwrap_or_default().paths, &globs, Some(halt));
            let icons = ReadIcons::read(&items, sizes, scale);
            Found {
                serial,
                reach,
                read: Read {
                    place,
                    listed: Listed {
                        items,
                        groups: Vec::new(),
                        error: None,
                        zip_writes: false,
                        extract_to: None,
                        hidden: 0,
                    },
                    icons,
                    sizes,
                    templates: None,
                },
            }
        };
        match self.read_job(ctx, read) {
            Ok(found) => self.show_found(found, ctx),
            Err(job) => {
                self.search_job = Some(job);
                self.drop_removed(ctx);
                if self.note_act == NoteAct::SearchAgain {
                    let text = tr!("search-running");
                    self.show_note(
                        Some(shellview::Note { text, ..Default::default() }),
                        NoteAct::None,
                    );
                }
                self.refresh_chrome(ctx);
                Reply::redraw()
            }
        }
    }

    /// What this window removed leaves the results now, as the search that looks again may take
    /// seconds.
    fn drop_removed(&mut self, ctx: &mut Ctx) {
        let keep: Vec<bool> = self.items.iter().map(|it| !self.departures.took(&it.path)).collect();
        if self.search.shown().is_some() && keep.contains(&false) {
            let shown = self.shown_read(ctx);
            let (listed, icons) = (shown.listed.keeping(&keep), shown.icons.keeping(&keep));
            self.put_kept(listed, icons, shown.sizes, ctx);
        }
    }

    /// The results shown take the names `steps` gave, as [`Explorer::drop_removed`] takes others out.
    pub(crate) fn results_follow_renames(&mut self, steps: &[(PathBuf, PathBuf)]) {
        if self.search.shown().is_none() {
            return;
        }
        // By the name now, as a file in a ring takes two steps.
        let mut was: HashMap<&Path, &Path> = HashMap::new();
        for (from, to) in steps {
            let first = was.remove(from.as_path()).unwrap_or(from);
            was.insert(to, first);
        }
        let now: HashMap<&Path, &Path> = was.into_iter().map(|(now, was)| (was, now)).collect();
        for i in 0..self.items.len() {
            let path = &self.items[i].path;
            let Some((was, to)) = path.ancestors().find_map(|p| Some((p, *now.get(p)?))) else {
                continue;
            };
            if was != path {
                self.items[i].path = to.join(path.strip_prefix(was).expect("an ancestor"));
                self.sv.entries[i].folder =
                    self.items[i].path.parent().map(place::shown).unwrap_or_default();
                continue;
            }
            self.departures.taken_again(to);
            self.items[i].path = to.to_path_buf();
            self.items[i].name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.sv.entries[i].name = self.row_name(&self.items[i]);
        }
        self.resort();
    }

    /// Shows a search that answered late ([`Explorer::run_search`]).
    pub(crate) fn take_search(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let found = self.search_job.as_ref()?.take()?;
        self.search_job = None;
        Some(self.show_found(found, ctx))
    }

    /// The results of the run `found` answers, unless a newer run, Escape or a navigation came
    /// since. Results for the text already shown (a refresh) keep the selection and scroll.
    fn show_found(&mut self, found: Found, ctx: &mut Ctx) -> Reply {
        let again = self.search.shown().cloned();
        if !self.search.landed(found.serial, found.reach) || found.read.place != self.place {
            return Reply::none();
        }
        self.departures.landed(self.search_begun);
        let renamed = self.renamed.take();
        let reply = match again.as_ref() == self.search.shown() {
            true => {
                let renamed = renamed.filter(|(_, picked)| *picked == self.selection_paths());
                let shown = self.keeping_view(ctx, |ex, ctx| ex.show_read(found.read, ctx));
                if let Some((to, _)) = renamed {
                    // One whose new name is no match is not picked, nor is the next item.
                    self.select_paths(&to);
                    self.refresh_chrome(ctx);
                }
                shown
            }
            false => self.show_read(found.read, ctx),
        };
        reply.and(self.rerun_stale(ctx).unwrap_or_default())
    }

    /// Searches again for a held folder change once it is due, or asks for a wake when it will be.
    pub(crate) fn rerun_stale(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        match self.search.take_stale(Instant::now()) {
            Stale::None => None,
            Stale::Now => self.search_again(ctx),
            Stale::WakeAt(at) => {
                ctx.wake.wake_after(at.saturating_duration_since(Instant::now()));
                None
            }
        }
    }

    /// Escape and Back: [`Explorer::end_search`], relisting when results were shown or the folder
    /// changed since the search began.
    pub(crate) fn cancel_search(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let relist = self.search.shown().is_some() || self.search.changed();
        let ended = self.end_search(ctx)?;
        Some(match relist {
            true => ended.and(self.refresh(ctx)),
            false => ended,
        })
    }

    /// Empties the field. With the focus in it, it would open its list of terms over the folder.
    pub(crate) fn leave_search_field(&mut self) {
        self.navrow.search.clear();
        if self.focus == Focus::Search {
            self.focus = Focus::View;
        }
    }

    /// Stops a search under way or drops its results, and empties the field. A run that showed
    /// nothing puts back the whole listing it started over. `None` when there was neither.
    pub(crate) fn end_search(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let shown = self.search.shown().is_some();
        if !self.search.cancel() {
            return None;
        }
        self.search_job = None;
        self.leave_search_field();
        self.refresh_chrome(ctx);
        Some(match shown {
            true => Reply::redraw(),
            false => self.renarrow(ctx).and(Reply::redraw()),
        })
    }

    /// Back is on while results are shown: it leaves them for the folder searched.
    pub(crate) fn can_back(&self) -> bool {
        self.history.can_back() || self.search.shown().is_some()
    }

    /// Back's drop: with results shown, the folder searched (which Back returns to) heads the
    /// places behind, nearest first.
    pub(crate) fn back_rows(&self) -> Vec<(String, Command)> {
        let leave = (self.search.shown()).map(|a| (self.title_of(&a.place), Command::Back));
        leave.into_iter().chain(self.place_rows(-1)).collect()
    }

    /// The places ahead, or behind with `way` -1, nearest first.
    pub(crate) fn place_rows(&self, way: isize) -> Vec<(String, Command)> {
        let row = |n| Some((self.title_of(self.history.peek(n)?), Command::Go(n)));
        (1..).map_while(|n| row(n * way)).collect()
    }

    /// Puts `note` over the view, its buttons doing `act`.
    pub(crate) fn show_note(&mut self, note: Option<shellview::Note>, act: NoteAct) {
        self.sv.note = note;
        self.note_act = act;
    }

    /// The view's note's button `i` was pressed.
    pub(crate) fn note_pressed(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        match self.note_act {
            NoteAct::Password => self.ask_zip_key_again(ctx),
            NoteAct::SearchAgain => self.search_again_in(i, ctx),
            NoteAct::None => Reply::none(),
        }
    }

    /// The no-match note's button `i` goes to its place and searches it for the field's text
    /// once the place's listing lands.
    fn search_again_in(&mut self, i: usize, ctx: &mut Ctx) -> Reply {
        let text = self.navrow.search.text().trim().to_string();
        let Some(place) = again_places().into_iter().nth(i).filter(|_| !text.is_empty()) else {
            return Reply::none();
        };
        let reply = self.go(place.clone(), ctx);
        reply.and(self.once_listed(place, AfterRead::Search(text), ctx))
    }

    /// Searches the place shown for `text`, put in the field: the no-match note's search once its
    /// place's listing lands.
    pub(crate) fn search_in_place(&mut self, text: String, ctx: &mut Ctx) -> Reply {
        self.navrow.search.clear();
        self.navrow.search.key(reprisekit::textedit::EditKey::Insert(text));
        self.run_search(ctx)
    }

    /// Whether a New waits for the folder's listing: a search runs or shows, or the listing a New
    /// over results waits on has not landed, so the view still holds the results.
    pub(crate) fn new_waits(&self) -> bool {
        self.search.asked().is_some()
            || (self.reading.as_ref()).is_some_and(|r| r.key.0 == self.place && !r.after.is_empty())
    }

    /// New `cmd` while a search runs or shows: the search ends as Escape ends it, and `cmd` runs
    /// on the folder's listing, now or once that read lands ([`Explorer::once_listed`]). One New
    /// waits at a time: another press meanwhile is dropped, as it would be named before the
    /// first is made.
    pub(crate) fn new_out_of_search(&mut self, cmd: Command, ctx: &mut Ctx) -> Reply {
        let waiting = (self.reading.as_ref())
            .is_some_and(|r| r.after.iter().any(|a| matches!(a, AfterRead::New(_))));
        if waiting {
            return Reply::none();
        }
        let left = self.cancel_search(ctx).unwrap_or_default();
        let place = self.place.clone();
        left.and(self.once_listed(place, AfterRead::New(cmd), ctx))
    }

    /// A refresh while a search is under way or shown searches again for the same text.
    pub(crate) fn search_again(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let text = self.search.asked()?.text.clone();
        Some(self.search_for(&text, ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    fn folder(p: &str) -> Place {
        Place::Folder(PathBuf::from(p))
    }

    #[test]
    fn a_search_needs_text_and_a_folder() {
        let mut s = Search::default();
        assert!(s.start(&folder("/data"), "  ", false, &Arc::default()).is_none());
        assert!(s.start(&Place::Computer, "notes", false, &Arc::default()).is_none());
        assert!(s.start(&Place::RecycleBin, "notes", false, &Arc::default()).is_none());
        assert!(!s.running());
        let run = s.start(&folder("/data"), " notes ", true, &Arc::default()).expect("a run");
        assert_eq!(run.query.text, "notes", "the text is trimmed");
        assert_eq!(run.query.root, PathBuf::from("/data"));
        assert_eq!(run.query.depth, None, "every level under the folder");
        assert!(run.query.filter.hidden);
        assert!(s.running());
    }

    #[test]
    fn a_new_search_stops_the_one_under_way_whose_answer_is_then_dropped() {
        let mut s = Search::default();
        let first = s.start(&folder("/data"), "a", false, &Arc::default()).expect("first");
        let second = s.start(&folder("/data"), "ab", false, &Arc::default()).expect("second");
        assert!(first.cancel.load(Ordering::Relaxed), "the first run stops");
        assert!(!second.cancel.load(Ordering::Relaxed));
        assert!(!s.landed(first.serial, Reach::All), "its answer is dropped");
        assert!(s.landed(second.serial, Reach::All));
        assert_eq!(s.shown(), Some(&Asked { place: folder("/data"), text: "ab".into() }));
        assert!(!s.running());
        assert_eq!(s.caption(&[]).as_deref(), Some("Search results in data"));
    }

    #[test]
    fn a_change_during_a_run_is_held_and_searches_once_more_after_it_lands() {
        let mut s = Search::default();
        assert!(!s.hold_change(), "no run: the change refreshes at once");
        let run = s.start(&folder("/data"), "a", false, &Arc::default()).expect("a run");
        let later = Instant::now() + RERUN_AFTER;
        assert!(s.hold_change());
        assert!(s.hold_change(), "every change during the run is held");
        assert_eq!(s.take_stale(later), Stale::None, "not while the run is under way");
        assert!(s.landed(run.serial, Reach::All));
        assert_eq!(s.take_stale(later), Stale::Now, "the landed run searches once more");
        assert_eq!(s.take_stale(later), Stale::None);
        let run = s.start(&folder("/data"), "a", false, &Arc::default()).expect("a run");
        assert!(s.hold_change());
        let fresh = s.start(&folder("/data"), "a", false, &Arc::default()).expect("a new run");
        assert_eq!(
            s.take_stale(later + RERUN_AFTER),
            Stale::None,
            "a new run already sees the change"
        );
        assert!(!s.landed(run.serial, Reach::All) && s.landed(fresh.serial, Reach::All));
    }

    #[test]
    fn a_held_change_searches_again_five_seconds_after_the_last_run_started() {
        let mut s = Search::default();
        let before = Instant::now();
        let run = s.start(&folder("/data"), "a", false, &Arc::default()).expect("a run");
        assert!(s.hold_change());
        assert!(s.landed(run.serial, Reach::All));
        let Stale::WakeAt(at) = s.take_stale(Instant::now()) else {
            panic!("a re-run right after a landing waits for a wake");
        };
        assert!(at >= before + RERUN_AFTER && at <= Instant::now() + RERUN_AFTER);
        assert_eq!(s.take_stale(Instant::now()), Stale::None, "one wake per deadline");
        assert!(s.hold_change(), "results shown: the change is held too");
        assert_eq!(s.take_stale(at), Stale::Now, "due once the 5 s are up");
        assert_eq!(s.take_stale(at), Stale::None);
    }

    #[test]
    fn cancel_stops_the_run_and_drops_the_results() {
        let mut s = Search::default();
        assert!(!s.cancel(), "nothing to cancel");
        let run = s.start(&folder("/data"), "a", false, &Arc::default()).expect("a run");
        assert!(s.cancel());
        assert!(run.cancel.load(Ordering::Relaxed));
        assert!(!s.landed(run.serial, Reach::All), "a cancelled run never shows");
        let run = s.start(&folder("/data"), "a", false, &Arc::default()).expect("a run");
        assert!(s.landed(run.serial, Reach::All));
        assert!(s.cancel());
        assert_eq!(s.shown(), None);
        assert_eq!(s.caption(&[]), None);
    }
}
