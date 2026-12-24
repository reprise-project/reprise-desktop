#[cfg(test)]
reprisebus::test_session!();

mod input;
mod store;

reprisekit::strings!("notes");

use repriseapp::asks::{Answer, Asks};
use repriseapp::oneshot::{MsgBox, NoticeBox};
use repriseapp::{App, Caption, Child, Ctx, Event, Extended, MAIN, Reply, WinId};
use reprisebus::instance::{self, Claim};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::editmenu;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menu::MenuCtx;
use reprisekit::controls::msgbox;
use reprisekit::controls::multiedit::{self, Metrics, MultiEdit, View};
use reprisekit::controls::scrollbar::ThumbDrag;
use reprisekit::controls::stickynote::{self, Colour, Strip};
use reprisekit::frame::Grip;
use reprisekit::look::Paint;
use reprisekit::pointer::DoubleClick;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use reprisexdg::worker::Worker;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use store::{Autosave, Saved};

const BUS_NAME: &str = "org.reprise.Notes";
/// What an autostart's start hands a copy already running: nothing to do.
const RESTORE_ACTION: &str = "restore";
/// A new note's client size at 100% text, logical px.
const NOTE_SIZE: (i32, i32) = (200, 180);
const MIN_NOTE: (i32, i32) = (120, 80);
/// How long the loop waits on the notes folder, which may lie on a network mount that stopped
/// answering, before it goes on without it. Tests wait as long as it takes.
const HOME_WAIT: Duration = if cfg!(test) {
    Duration::from_secs(60)
} else {
    reprisexdg::worker::WAIT
};
/// The note text's px at 100% text size.
const TEXT_PX: u32 = 13;
/// The most chars of a note's window title, its "..." included.
const TITLE_CHARS: usize = 40;

struct Note {
    id: String,
    win: WinId,
    edit: MultiEdit,
    view: View,
    colour: Colour,
    size: (i32, i32),
    strip: Strip,
    /// Where the held selection drag's pointer last was; ticks scroll from there.
    dragging: Option<(i32, i32)>,
    thumb: ThumbDrag,
    clicks: DoubleClick<()>,
    /// The window has the keyboard: its caret shows.
    focused: bool,
    save: Autosave,
    /// The questions over this note.
    asks: Asks<Ask>,
    /// Why its last save that failed did.
    unsaved_for: String,
    /// Says this note could not be saved.
    error: NoticeBox,
    /// Made before the kept notes were read: its id may be a kept note's, so its writes leave a
    /// file the read found alone.
    unchecked: bool,
}

/// What a note asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ask {
    Delete,
    /// A note could not be saved and the program was closed; Yes closes it all the same.
    CloseUnsaved,
}

/// What a note's window shows: kept over an event, so the answer can name what differs after it
/// ([`Notes::name_changed`]).
#[derive(PartialEq)]
struct NoteShown {
    edit: multiedit::Shown,
    colour: Colour,
    strip: Strip,
    menu: bool,
}

/// Whether the start's read found note `id`.
fn is_kept(kept_ids: &Mutex<HashSet<String>>, id: &str) -> bool {
    (kept_ids.lock().unwrap_or_else(PoisonError::into_inner)).contains(id)
}

impl Note {
    fn saved(&self) -> Saved {
        Saved {
            id: self.id.clone(),
            text: self.edit.text(),
            colour: self.colour,
            size: Some(self.size),
        }
    }

    fn is_empty(&self) -> bool {
        self.edit.lines().iter().all(|l| l.trim().is_empty())
    }

    fn title(&self) -> String {
        let first = self
            .edit
            .lines()
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.is_empty());
        match first {
            Some(l) => reprisekit::elide::shorten(l.to_string(), TITLE_CHARS),
            None => tr!("untitled"),
        }
    }
}

struct Notes {
    /// Where the notes are kept; None (no home) keeps them for this run only.
    dir: Option<PathBuf>,
    notes: Vec<Note>,
    /// The number the next note's window takes ([`repriseapp::window_id`]).
    next_win: usize,
    metrics: Metrics,
    /// The right-click menu, open on note `menu_win`.
    menu: Option<editmenu::Menu>,
    menu_win: WinId,
    /// The last save failed: a note's error box shows once until a save goes through.
    failing: bool,
    requests: Option<instance::Requests>,
    /// The colours of notes the user made whose token has not come: each shows on its
    /// `Event::Handoff`.
    asked: std::collections::VecDeque<Colour>,
    /// Started by autostart: with no notes kept, end at once.
    restoring: bool,
    /// The theme and font message boxes size their windows with, as of the last event.
    forms: Theme,
    dialog_text: Rc<TextRenderer>,
    warn_icon: Option<Canvas>,
    /// The icon scale `warn_icon` was fetched at.
    icons_scale: i32,
    /// Reads and writes the notes folder, in order, off the loop.
    home: Worker,
    /// The loop's waker for `home`'s jobs, once the loop runs.
    home_wake: Arc<OnceLock<repriseapp::Waker>>,
    /// What `home` answered past its wait, taken on a wake.
    late: Arc<Mutex<Late>>,
    /// The start's read of the notes folder has not landed.
    loading: bool,
    /// The ids of the note files the start's read found, readable or not, set on `home` before
    /// any later job runs there.
    kept_ids: Arc<Mutex<HashSet<String>>>,
    /// Quit came while writes were still out: the notes are hidden and the program ends once
    /// `home` wrote them.
    closing: bool,
    /// Yes to closing although a note cannot be saved: the end asks no more.
    let_go: bool,
    /// The look a note draws in on a dark Blue or Glass, so its scroll bar is as pale as the note.
    light_theme: fn() -> Option<Theme>,
}

/// What the notes folder answered past the loop's wait.
#[derive(Default)]
struct Late {
    /// The kept notes, once the start's read of the folder lands.
    loaded: Option<Vec<Saved>>,
    /// The notes written past the wait, by id, with why for a write that failed.
    written: Vec<(String, Result<(), String>)>,
}

impl Notes {
    /// The program over the notes kept in `dir`, read for [`HOME_WAIT`]; past it they come on
    /// the wake the read lands on.
    fn new(dir: Option<PathBuf>, restoring: bool) -> Notes {
        let mut n = Notes::bare(dir, restoring);
        n.load();
        n
    }

    fn bare(dir: Option<PathBuf>, restoring: bool) -> Notes {
        let home_wake: Arc<OnceLock<repriseapp::Waker>> = Arc::default();
        let wake = home_wake.clone();
        let home = Worker::waking("notes-home", move || {
            if let Some(w) = wake.get() {
                w.wake();
            }
        });
        Notes {
            notes: Vec::new(),
            next_win: 0,
            metrics: Metrics {
                bars_always: false,
                flat: true,
                wrap: true,
                ..Metrics::default()
            },
            menu: None,
            menu_win: MAIN,
            failing: false,
            requests: None,
            asked: Default::default(),
            restoring,
            forms: Theme::default(),
            dialog_text: Rc::new(TextRenderer::load(&Default::default())),
            warn_icon: None,
            icons_scale: 0,
            dir,
            home,
            home_wake,
            late: Arc::default(),
            loading: false,
            kept_ids: Arc::default(),
            closing: false,
            let_go: false,
            light_theme: repriseapp::light_theme,
        }
    }

    fn late(&self) -> std::sync::MutexGuard<'_, Late> {
        self.late.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads the kept notes on `home`; past [`HOME_WAIT`] they come through [`Notes::take_late`].
    fn load(&mut self) {
        let Some(dir) = self.dir.clone() else {
            return;
        };
        let late = self.late.clone();
        let land = move |saved| {
            late.lock().unwrap_or_else(PoisonError::into_inner).loaded = Some(saved);
        };
        let kept_ids = self.kept_ids.clone();
        let read = move || {
            *kept_ids.lock().unwrap_or_else(PoisonError::into_inner) = store::ids(&dir);
            store::load(&dir)
        };
        match (self.home).ask_or_leave("load", HOME_WAIT, read, land) {
            Some(saved) => _ = self.loaded(saved),
            None => {
                log::warn!("the notes folder does not answer; its notes show once it does");
                self.loading = true;
            }
        }
    }

    /// Adds the kept notes `saved`; with none to show, a login start ends. A note made before
    /// the read whose id a note file has, readable or not (the clock stepped back), takes a
    /// fresh id and is written under it.
    fn loaded(&mut self, saved: Vec<Saved>) -> Reply {
        let mut kept = (self.kept_ids.lock().unwrap_or_else(PoisonError::into_inner)).clone();
        kept.extend(saved.iter().map(|s| s.id.clone()));
        let clashing: Vec<WinId> = (self.notes.iter())
            .filter(|n| kept.contains(&n.id))
            .map(|n| n.win)
            .collect();
        for n in &mut self.notes {
            n.unchecked = false;
        }
        for win in clashing {
            let id = self.fresh_id(|id| kept.contains(id));
            if let Some(n) = self.note_mut(win) {
                log::warn!("note {} is a kept note's id; it is kept as {id}", n.id);
                n.id = id;
            }
            self.write(win);
        }
        for s in saved {
            self.add(s);
        }
        Reply {
            quit: self.restoring && self.notes.is_empty(),
            ..Reply::redraw_all()
        }
    }

    /// On a wake: the notes read and the writes done past the loop's wait.
    fn take_late(&mut self) -> Reply {
        let (loaded, written) = {
            let mut late = self.late();
            (late.loaded.take(), std::mem::take(&mut late.written))
        };
        let mut reply = Reply::none();
        if let Some(saved) = loaded {
            self.loading = false;
            reply = self.loaded(saved);
        }
        for (id, written) in written {
            let Err(why) = written else {
                self.failing = false;
                continue;
            };
            if let Some(win) = self.notes.iter().find(|n| n.id == id).map(|n| n.win) {
                self.write_failed(win, &why);
                reply.redraw_all = true;
            }
        }
        reply
    }

    fn add(&mut self, s: Saved) -> WinId {
        let win = repriseapp::window_id(self.next_win);
        self.next_win += 1;
        self.notes.push(Note {
            id: s.id,
            win,
            edit: MultiEdit::new(&s.text),
            view: View::default(),
            colour: s.colour,
            size: s.size.unwrap_or(self.forms.text.size(NOTE_SIZE)),
            strip: Strip::default(),
            dragging: None,
            thumb: ThumbDrag::default(),
            clicks: DoubleClick::default(),
            focused: false,
            save: Autosave::default(),
            asks: Asks::new(win.named_in("confirm")).over(win),
            unsaved_for: String::new(),
            error: NoticeBox::new(win.named_in("error")).over(win),
            unchecked: false,
        });
        win
    }

    /// The note whose question or error box is in window `win`.
    fn asking(&self, win: WinId) -> Option<&Note> {
        (self.notes.iter()).find(|n| n.asks.owns(win) || n.error.owns(win))
    }

    fn note(&self, win: WinId) -> Option<&Note> {
        self.notes.iter().find(|n| n.win == win)
    }

    fn note_mut(&mut self, win: WinId) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| n.win == win)
    }

    /// [`Notes::new_note`] at the user's act (its +, Ctrl+N or New): asks for a token on that
    /// input first, as a note maps with the keyboard only with one ([`Notes::handed`]).
    fn new_note_raised(&mut self, colour: Colour) -> Reply {
        self.asked.push_back(colour);
        Reply {
            handoffs: 1,
            ..Reply::none()
        }
    }

    /// The token for the oldest note asked for came: the note shows with it.
    fn handed(&mut self, handoff: instance::Handoff) -> Reply {
        let Some(colour) = self.asked.pop_front() else {
            return Reply::none();
        };
        let win = self.new_note(colour);
        Reply {
            activate: Some((win, handoff)),
            ..Reply::redraw_all()
        }
    }

    /// A new empty note in `colour`, written at once so it is kept even if nothing is typed.
    fn new_note(&mut self, colour: Colour) -> WinId {
        // An id is the clock's milliseconds, so one kept but not shown is older than now, unless
        // the clock stepped back while the kept notes are unread.
        let id = self.fresh_id(|_| false);
        let win = self.add(Saved {
            id,
            text: String::new(),
            colour,
            size: None,
        });
        let unchecked = self.loading;
        if let Some(n) = self.note_mut(win) {
            n.unchecked = unchecked;
        }
        self.write(win);
        win
    }

    /// An id from the clock that no shown note has and `taken` refuses.
    fn fresh_id(&self, taken: impl Fn(&str) -> bool) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        store::new_id(now, |id| taken(id) || self.notes.iter().any(|n| n.id == id))
    }

    /// Saves note `win` on `home`. A failed save stays pending, so it is tried again after the
    /// next pause, and the first failure since a save went through shows the error box. A save
    /// past [`HOME_WAIT`] tells its failure on a wake; while home is stuck only the note's last
    /// save waits behind it.
    fn write(&mut self, win: WinId) {
        let (Some(dir), Some(n)) = (self.dir.clone(), self.note(win)) else {
            return;
        };
        let (saved, id, unchecked) = (n.saved(), n.id.clone(), n.unchecked);
        let late = self.late.clone();
        let landed = id.clone();
        let land = move |written: Option<std::io::Result<()>>| {
            let Some(written) = written else {
                return;
            };
            let mut late = late.lock().unwrap_or_else(PoisonError::into_inner);
            late.written
                .push((landed, written.map_err(|e| e.to_string())));
        };
        let key = format!("note-{id}");
        let kept_ids = self.kept_ids.clone();
        // None: the id is a kept note's, and `loaded` writes the note under a fresh one.
        let write = move || {
            let clash = unchecked && is_kept(&kept_ids, &saved.id);
            (!clash).then(|| store::write(&dir, &saved))
        };
        match self.home.ask_or_leave(&key, HOME_WAIT, write, land) {
            Some(None) => {}
            Some(Some(Ok(()))) => self.failing = false,
            Some(Some(Err(e))) => self.write_failed(win, &e.to_string()),
            None => {
                log::warn!("note {id}: the notes folder does not answer; it is saved once it does")
            }
        }
    }

    /// Note `win`'s save failed for `why`: it stays pending, and the first failure since a save
    /// went through shows the error box.
    fn write_failed(&mut self, win: WinId, why: &str) {
        let Some(n) = self.note_mut(win) else {
            return;
        };
        log::warn!("note {}: could not save: {why}", n.id);
        n.save.changed(Instant::now());
        n.unsaved_for = why.to_string();
        if !std::mem::replace(&mut self.failing, true) {
            let text = tr!("save-failed", error = why);
            let icon = self.warn_icon.clone();
            if let Some(n) = self.note_mut(win) {
                n.error.show(&tr!("name"), text, icon);
            }
        }
    }

    /// Note `win` changed: its write waits for a pause.
    fn changed(&mut self, win: WinId) {
        if let Some(n) = self.note_mut(win) {
            n.save.changed(Instant::now());
        }
    }

    /// Writes every note whose pause came; whether any still waits.
    fn save_due(&mut self, now: Instant) -> bool {
        let due: Vec<WinId> = (self.notes.iter_mut())
            .filter_map(|n| n.save.due(now).then_some(n.win))
            .collect();
        for w in due {
            self.write(w);
        }
        self.notes.iter().any(|n| n.save.pending())
    }

    /// Writes every note with a change waiting, now.
    fn save_all(&mut self) {
        let waiting: Vec<WinId> = (self.notes.iter_mut())
            .filter_map(|n| n.save.flush().then_some(n.win))
            .collect();
        for w in waiting {
            self.write(w);
        }
    }

    /// The x on `win`: an empty note goes at once, one with text asks first.
    fn ask_delete(&mut self, win: WinId) -> Reply {
        let Some(n) = self.note(win) else {
            return Reply::none();
        };
        if n.is_empty() {
            return self.delete(win);
        }
        if !n.asks.is_empty() {
            return Reply::none();
        }
        self.ask(win, Ask::Delete, tr!("confirm-delete"), 0);
        Reply::redraw_all()
    }

    /// Asks `text` over note `win`, with Yes and No, `default` the one Enter presses.
    fn ask(&mut self, win: WinId, ask: Ask, text: String, default: usize) {
        let icon = self.warn_icon.clone();
        let Some(n) = self.note_mut(win) else {
            return;
        };
        let fields = msgbox::Fields {
            text,
            icon,
            buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
            default,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        let b = MsgBox::new(tr!("name"), fields).sounding(repriseapp::sound::Event::Warning);
        n.asks.ask(b, ask);
    }

    /// Note `win` and its files go; the program ends with the last note.
    fn delete(&mut self, win: WinId) -> Reply {
        let Some(i) = self.notes.iter().position(|n| n.win == win) else {
            return Reply::none();
        };
        let n = self.notes.remove(i);
        if let Some(dir) = self.dir.clone() {
            // In the note's place, so a save of it left behind a stuck job does not bring it back.
            let key = format!("note-{}", n.id);
            let kept_ids = self.kept_ids.clone();
            let remove = move || {
                if !(n.unchecked && is_kept(&kept_ids, &n.id)) {
                    store::remove(&dir, &n.id);
                }
            };
            self.home.ask_or_leave(&key, HOME_WAIT, remove, |()| {});
        }
        if self.menu_on(win) {
            self.menu = None;
        }
        if self.notes.is_empty() {
            return self.end();
        }
        Reply::redraw_all()
    }

    /// Quits once `home` wrote what is still out; until then the notes are hidden. A note whose
    /// save failed keeps the program open and asks first.
    fn end(&mut self) -> Reply {
        if !self.let_go
            && let Some(n) = self.notes.iter().find(|n| n.save.pending())
        {
            let (win, why) = (n.win, n.unsaved_for.clone());
            self.closing = false;
            self.ask_close_unsaved(win, why);
            return Reply::redraw_all();
        }
        // In this order: a write that failed since the last wake is told once `home` is idle.
        if self.home.idle() && self.late().written.is_empty() {
            return Reply {
                quit: true,
                ..Reply::none()
            };
        }
        log::warn!("the notes folder does not answer; Notes ends once its notes are written");
        self.closing = true;
        Reply::redraw_all()
    }

    /// Asks over note `win`, unsaved for `why`, whether to close all the same, once for all the
    /// notes that cannot be saved. The question says what their error boxes do.
    fn ask_close_unsaved(&mut self, win: WinId, why: String) {
        for n in &mut self.notes {
            while n.error.is_shown() {
                n.error.close();
            }
        }
        let asked = |n: &Note| n.asks.iter().any(|(_, a)| *a == Ask::CloseUnsaved);
        if !self.notes.iter().any(asked) {
            self.ask(win, Ask::CloseUnsaved, tr!("close-unsaved", error = why), 1);
        }
    }

    /// Yes to closing with a note unsaved: one more try, and what still fails is lost.
    fn close_unsaved(&mut self) -> Reply {
        self.let_go = true;
        self.save_all();
        self.end()
    }

    /// Another start asked for a window: a new note, raised with its token. An autostart's
    /// start asks for nothing.
    fn requests(&mut self) -> Reply {
        let mut reply = Reply::none();
        while let Some(req) = self.requests.as_ref().and_then(instance::Requests::next) {
            if req
                .action
                .as_ref()
                .is_some_and(|(a, _)| a == RESTORE_ACTION)
            {
                continue;
            }
            let colour = self.notes.last().map_or(Colour::default(), |n| n.colour);
            let win = self.new_note(colour);
            reply = Reply {
                activate: Some((win, req.handoff)),
                ..Reply::redraw_all()
            };
        }
        reply
    }

    fn follow(&mut self, ctx: &Ctx) {
        self.forms = ctx.forms();
        self.dialog_text = ctx.text.clone();
        self.metrics.follow_look(&ctx.theme.controls());
        let px = reprisekit::theme::text_px(TEXT_PX, ctx.text_size);
        self.metrics.font_px = px;
        self.metrics.line_h = px as i32 + 3;
    }

    fn menu_on(&self, win: WinId) -> bool {
        self.menu.is_some() && self.menu_win == win
    }

    fn menu_ctx<'a>(&self, ctx: &'a Ctx) -> MenuCtx<'a> {
        MenuCtx {
            text: &ctx.text,
            theme: &ctx.theme,
            px: ctx.theme.fonts.size_px,
            within: ctx.menu_within(),
        }
    }

    fn client(ctx: &Ctx) -> Rect {
        Rect::new(0, 0, ctx.size.0, ctx.size.1)
    }

    fn edit_layout(&self, n: &Note, ctx: &Ctx) -> multiedit::Layout {
        let text = stickynote::layout(Notes::client(ctx), ctx.theme.text).text;
        multiedit::layout(&ctx.text, &self.metrics, &n.edit, text, 1)
    }

    fn note_shown(&self, win: WinId, ctx: &Ctx) -> Option<NoteShown> {
        let n = self.note(win)?;
        let el = self.edit_layout(n, ctx);
        let caret = reprisekit::textedit::Caret::new(n.focused, ctx.caret_on);
        Some(NoteShown {
            edit: multiedit::shown(&ctx.text, &self.metrics, &n.edit, n.view, &el, caret, 1),
            colour: n.colour,
            strip: n.strip,
            menu: self.menu_on(win),
        })
    }

    /// Has `reply` name the rects of the note's text that show otherwise since `was`, in place of
    /// its whole window, when nothing else does, or say that nothing does.
    fn name_changed(&self, win: WinId, reply: &mut Reply, was: &NoteShown, ctx: &Ctx) {
        let Some(now) = self.note_shown(win, ctx).filter(|_| !reply.redraw_all) else {
            return;
        };
        if !reply.redraw {
            reply.unchanged = now == *was && !now.menu;
            return;
        }
        let outside = |s: &NoteShown| (s.colour, s.strip);
        if was.menu || now.menu || outside(was) != outside(&now) {
            return;
        }
        let rects = now.edit.changed(&was.edit, &ctx.text);
        if !rects.is_empty() {
            reply.redraw = false;
            reply.changed.extend(rects);
        }
    }

    fn draw_note(&self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let Some(n) = self.note(win) else {
            return;
        };
        let light = (self.light_theme)();
        let theme = light.as_ref().unwrap_or(&ctx.theme);
        let look = theme.look.at_scale(c.scale());
        let cs = stickynote::scheme(&theme.colors, n.colour);
        let paint = Paint {
            s: 1,
            cs: &cs,
            look: &look,
            ..ctx.theme.paint()
        };
        stickynote::draw(c, &paint, Notes::client(ctx), n.colour, n.strip);
        let el = self.edit_layout(n, ctx);
        multiedit::draw(
            c,
            &ctx.text,
            &paint,
            &self.metrics,
            &n.edit,
            n.view,
            &el,
            reprisekit::textedit::Caret::new(n.focused, ctx.caret_on),
            None,
        );
        if let Some(menu) = self.menu.as_ref().filter(|_| self.menu_win == win) {
            menu.draw(c, &ctx.theme, &ctx.text, ctx.theme.access_keys);
        }
    }

    fn access_note(&self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let Some(n) = self.note(win) else {
            return;
        };
        stickynote::access(
            &stickynote::layout(Notes::client(ctx), ctx.theme.text),
            tree,
            ROOT,
        );
        let el = self.edit_layout(n, ctx);
        let edit = multiedit::access(
            &n.edit,
            n.view,
            &el,
            &self.metrics,
            &ctx.text,
            tree,
            ROOT,
            "edit",
        );
        if let Some(n) = tree.get_mut(edit) {
            n.set_label(tr!("note-text"));
        }
        let menu = (self.menu.as_ref())
            .filter(|_| self.menu_win == win)
            .map(|m| m.access(tree, ROOT));
        tree.set_focus(menu.unwrap_or(edit));
    }

    /// An event for a box over a note: its error, or a question.
    fn ask_event(&mut self, win: WinId, ev: Event) -> Reply {
        let Notes {
            notes,
            dialog_text: text,
            forms,
            ..
        } = self;
        let Some(n) = (notes.iter_mut()).find(|n| n.asks.owns(win) || n.error.owns(win)) else {
            return Reply::none();
        };
        if n.error.owns(win) {
            return n.error.event(win, &ev, text, forms);
        }
        let note = n.win;
        match n.asks.event(win, &ev, text, forms) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(Ask::Delete, Some(0)) => self.delete(note),
            Answer::Closed(Ask::CloseUnsaved, Some(0)) => self.close_unsaved(),
            Answer::Closed(..) => Reply::redraw_all(),
        }
    }
}

impl App for Notes {
    fn title(&self) -> String {
        tr!("name")
    }

    fn app_id(&self) -> String {
        "reprise.notes".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.forms.text.size(NOTE_SIZE)
    }

    fn children(&self) -> Vec<Child> {
        if self.closing {
            return Vec::new();
        }
        let mut kids: Vec<Child> = (self.notes.iter())
            .map(|n| Child {
                id: n.win,
                title: n.title(),
                size: n.size,
                fixed: false,
                modal: false,
            })
            .collect();
        for n in &self.notes {
            kids.extend(n.asks.child(&self.dialog_text, &self.forms));
            // Not modal: the note stays open to typing and to a close, which asks.
            let told = n.error.child(&self.dialog_text, &self.forms);
            kids.extend(told.map(|c| Child { modal: false, ..c }));
        }
        kids
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        let _ = self.home_wake.set(waker.clone());
        let landed = self.late().loaded.is_some();
        if landed {
            waker.wake();
        }
        if let Some(r) = &self.requests {
            let w = waker.clone();
            r.wake_with(move || w.wake());
            waker.wake();
        }
        if self.notes.is_empty() {
            if !self.restoring {
                self.new_note(Colour::default());
            } else if !self.loading {
                return repriseapp::Start::Exit(0);
            }
        }
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.follow(ctx);
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
        }
        let named = matches!(
            ev,
            Event::Key(_)
                | Event::KeyUp(_)
                | Event::Pointer(_)
                | Event::Pasted(_)
                | Event::PastedPrimary(_)
                | Event::Tick
                | Event::Wake
        );
        let was = named.then(|| self.note_shown(win, ctx)).flatten();
        let mut reply = match (win, ev) {
            (_, Event::Wake) => {
                let late = self.take_late();
                let asked = self.requests();
                if asked.activate.is_some() {
                    self.closing = false;
                    self.let_go = false;
                }
                let quit = late.quit && asked.activate.is_none();
                match self.closing && self.home.idle() {
                    true => self.end(),
                    false => Reply {
                        quit,
                        ..asked.and(late)
                    },
                }
            }
            (_, Event::Handoff(handoff)) => self.handed(handoff),
            (w, ev) if self.asking(w).is_some() => self.ask_event(w, ev),
            (MAIN, Event::CloseRequest) => Reply::redraw(),
            (_, Event::CloseRequest) => {
                self.save_all();
                self.end()
            }
            (w, ev) if self.note(w).is_some() => self.note_event(w, ev, ctx),
            _ => Reply::none(),
        };
        let pending = self.save_due(Instant::now());
        if let Some(was) = was {
            self.name_changed(win, &mut reply, &was, ctx);
        }
        if pending && self.note(win).is_some() {
            reply.tick = true;
        } else if let Some(n) = self.notes.iter().find(|n| n.save.pending()) {
            // `win` is a box, or the hidden main window a wake comes to, which gets no tick.
            reply.tick_wins.push(n.win);
        }
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.follow(ctx);
        if let Some(n) = self.asking(win) {
            if n.asks.owns(win) {
                n.asks.draw(c, &self.forms, &self.dialog_text);
            } else {
                n.error.draw(c, &self.forms, &self.dialog_text);
            }
            return;
        }
        self.draw_note(win, c, ctx);
    }
}

impl Extended for Notes {
    fn hidden(&self) -> bool {
        true
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        let n = self.asking(win)?;
        n.asks.parent(win).or(n.error.parent(win))
    }

    fn caption(&self, win: WinId) -> Caption {
        match self.asking(win) {
            Some(_) => Caption::Prompt,
            None => Caption::None,
        }
    }

    fn grip(&self, win: WinId, (x, y): (i32, i32), (w, h): (i32, i32)) -> Option<Grip> {
        if self.note(win).is_none() || self.menu_on(win) {
            return None;
        }
        stickynote::grip(
            &stickynote::layout(Rect::new(0, 0, w, h), self.forms.text),
            x,
            y,
        )
    }

    fn place_tag(&self, win: WinId) -> Option<String> {
        self.note(win).map(|n| format!("note-{}", n.id))
    }

    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        self.note(win).map(|_| MIN_NOTE)
    }

    fn emergency(&mut self) {
        self.save_all();
    }

    fn popup(&mut self, win: WinId, _ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        (self.menu_win == win).then(|| Box::new(&mut self.menu) as Box<dyn Hosted + '_>)
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        self.follow(ctx);
        if let Some(n) = self.asking(win) {
            if n.asks.owns(win) {
                n.asks.access(tree, &self.dialog_text, &self.forms);
            } else {
                n.error.access(tree, &self.dialog_text, &self.forms);
            }
            return;
        }
        self.access_note(win, tree, ctx);
    }
}

/// Runs the program; `args` are the command line after the program's name. `--restore` is the
/// login's start: it shows the kept notes, or ends at once when there are none.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let restoring = args.iter().any(|a| a == "--restore");
    let action = restoring.then(|| (RESTORE_ACTION.to_string(), Vec::new()));
    let requests = match instance::claim(BUS_NAME, action) {
        Claim::First(r) => Some(r),
        Claim::Handed => return,
        Claim::Alone => None,
    };
    let mut notes = Notes::new(store::dir(), restoring);
    notes.requests = requests;
    notes.forms = repriseapp::start_forms();
    notes.dialog_text = repriseapp::start_text();
    repriseapp::run(Box::new(notes)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
