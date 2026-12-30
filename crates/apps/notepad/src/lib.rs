#[cfg(test)]
reprisebus::test_session!();

mod codepage;
mod dialogs;
mod document;
mod drop;
mod file;
mod filedlg_host;
mod find;
mod font;
mod input;
mod keeping;
mod menu;
mod opening;
mod paged;
mod pending;
mod print;
mod saving;
mod settings;
mod window;

reprisekit::strings!("notepad");

use dialogs::{Ask, goto_form};
use document::{
    ENCODINGS, Encoding, Format, READ_AS, Undecodable, encode, encoding_id, open_failed_text,
    read_recovered, recovery_dir, shown_encoding,
};
use drop::Hover;
use menu::menus;
use pending::{Pending, PendingAction};
use repriseapp::about::AboutBox;
use repriseapp::asks::{Answer, Asks};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::jobbox::{JobBox, Woke};
use repriseapp::keys::AltArm;
use repriseapp::keys::{dialog_input, fields_before, name_fields};
use repriseapp::listjob::thread;
use repriseapp::oneshot::MsgBox;
use repriseapp::print::Printing;
use repriseapp::recent::{MenuFiles, Recent};
use repriseapp::stamp::{Seen, Stamp};
use repriseapp::{
    App, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Child, Ctx, DropForm, Event, Extended, FileDrop,
    KeyInput, MAIN, PointerInput, Reply, Start, Waker, WinId,
};
use reprisefs::archivecopy::{Sum, ZipEntry, ZipOrigin};
use reprisefs::recovery::Claim;
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{self, Axis, ScrollHit};
use reprisekit::controls::editmenu;
use reprisekit::controls::filedlg::{CLIENT, DlgMode, Fields, FileDlg};
use reprisekit::controls::finddlg;
use reprisekit::controls::fontdlg;
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menu::{MenuItem, MenuTree};
use reprisekit::controls::menubar::{self, Action, Bar, Key};

use reprisekit::controls::multiedit::{self, Metrics, MultiEdit, MultiKey, View};
use reprisekit::controls::scrollbar::ThumbDrag;
use reprisekit::controls::statusbar::{self, Panel, StatusBar};
use reprisekit::look::widgets::draw_scroll_corner;
use reprisekit::pointer::{DoubleClick, RowCarry};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{TextRenderer, access_key};
use reprisekit::textedit::{EditKey, TextEdit, keysym};
use reprisekit::tr;
use settings::Settings;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use window::{EditFont, edit_font};

const GOTO: WinId = WinId::named("goto");
const GOTO_CLIENT: (i32, i32) = (268, 95);

const FIND: WinId = WinId::named("find");

const REPLACE_WIN: WinId = WinId::named("replace");
const ASK: WinId = WinId::named("ask");
const OPEN: WinId = WinId::named("open");
const SAVEAS: WinId = WinId::named("saveas");
const FONT: WinId = WinId::named("font");

struct Notepad {
    edit: MultiEdit,
    view: View,
    /// The text area's shape at the last draw, and whether the caret's row was in view
    /// ([`Notepad::hold_caret`]).
    caret_seen: Option<(window::Shape, bool)>,
    metrics: Metrics,
    mono: EditFont,
    settings: Settings,
    /// What the file was last read or written as ([`settings::save`]).
    saved_settings: Arc<Mutex<Settings>>,
    /// Why they were first not written.
    unsaved_settings: Arc<OnceLock<String>>,
    told_unsaved_settings: bool,
    /// None keeps `settings` for this run only.
    settings_path: Option<PathBuf>,
    bar: Bar,
    path: Option<std::path::PathBuf>,
    /// The file of a zip that the document was copied out of, and whether a Yes to updating the zip
    /// was given, after which saves update it without asking.
    zip_entry: Option<(ZipEntry, bool)>,
    /// The password-protected zip the document came out of: saves cannot update it and offer Save
    /// As.
    locked_zip: Option<PathBuf>,
    /// The read of `zip_entry` and `locked_zip` while it runs ([`read_origin`]).
    origin_read: Option<OriginRead>,
    /// The save into `zip_entry`'s zip while it runs, with its progress box.
    zip_save: JobBox,
    /// What `zip_save` writes: `zip_entry` as seen once it landed.
    zip_writes: Option<Sum>,
    /// `path` as it was opened or last saved; a save asks first when the file no longer matches.
    stamp: Option<Stamp>,
    /// Where the recovery file of the document goes ([`reprisefs::recovery::beside`]).
    beside: Option<PathBuf>,
    /// What the file was opened or last saved with; a save writes it.
    format: Format,
    /// Where the held selection drag's pointer last was; ticks scroll from there.
    dragging: Option<(i32, i32)>,
    thumb: ThumbDrag,
    /// Left presses in the text, paired into the double click that selects a word.
    text_clicks: DoubleClick<()>,
    /// Alt's release activates the menu bar unless anything came in between.
    alt_arm: AltArm,
    /// Percent (View > Zoom).
    zoom: u32,
    /// Ctrl+wheel rows not yet a whole notch.
    zoom_rows: RowCarry,
    goto: Option<Form>,
    /// Find ([`FIND`]) or Replace ([`REPLACE_WIN`]).
    finder: Option<(WinId, Form)>,
    /// Format > Font while it is open.
    font: Option<Form>,
    font_sample: Option<repriseapp::fontdlg::Sample>,
    last_query: Option<(String, multiedit::FindOpts)>,
    /// Replace with as Replace last acted on it, for the next Replace.
    last_with: String,
    about: AboutBox,
    /// The Find or Replace window holds the keyboard, so the edit keeps showing a found match.
    find_focused: Option<WinId>,
    /// The dialog whose event is being handled, else `MAIN`: a box raised meanwhile covers it, and
    /// gives the keyboard back to it. A box raised by another box's answer covers what that box
    /// covered.
    event_win: WinId,
    /// The window `Ctx` is aimed at in the event or draw being handled.
    aimed: WinId,
    /// The main window's client size: a dialog's event lays the text out in it, as its `Ctx` holds
    /// the dialog's size.
    main_size: Option<(i32, i32)>,
    pending: Pending,
    asks: Asks<Ask>,
    rescue_dir: Option<PathBuf>,
    /// The recovery file of the document shown, claimed so no other Notepad offers it, and deleted
    /// once the document is saved or discarded ([`keeping`]).
    rescued: Option<Claim>,
    keeping: keeping::Keeping,
    /// Runs the jobs on the settings file and the recovery dir in order, off the loop.
    home: Option<reprisexdg::worker::Worker>,
    /// Declined recovery files still on their way to the Recycle Bin: a refusal is told on a wake.
    recycling: Vec<(String, reprisexdg::worker::Answer<std::io::Result<()>>)>,
    /// A recovery file answered Yes, opened on the wake its read lands on.
    recovering: Option<(PathBuf, reprisexdg::worker::Answer<file::Rescue>)>,
    /// Recovery files answered Yes that open in windows of their own once no box is up
    /// ([`Notepad::open_accepted`]). A Notepad that ends before leaves them for the next start.
    accepted: Vec<Claim>,
    typing: file::Typing,
    /// Its box holds the windows' input back until the read answers.
    opening: Option<opening::Opening>,
    /// No on Save changes, held while the Open dialog is up: the text goes once a file shows, and
    /// stays through a Cancel or a failure.
    discarding: Option<u64>,
    /// Holds the next open's read until a test sends.
    #[cfg(test)]
    open_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// Looks at and writes the files saves name, in order, off the loop ([`saving`]).
    saves: Option<reprisexdg::worker::Worker>,
    /// Its box holds the windows' input back until the job answers.
    saving: Option<saving::Saving>,
    wrote: repriseapp::stamp::Wrote,
    /// A save whose write was under way when Cancel came ([`Notepad::still_writing`]).
    unstopped: Option<(saving::Step, PathBuf)>,
    /// Holds the next save's job until a test sends.
    #[cfg(test)]
    save_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// The last write queued on `home`; a close waits for it, and so for every write before it.
    writes: Option<reprisexdg::worker::Answer<()>>,
    /// Quit waits, hidden, for the writes on `home` until then.
    closing: Option<std::time::Instant>,
    /// Holds the rescue's write until a test sends.
    #[cfg(test)]
    rescue_gate: Option<std::sync::mpsc::Receiver<()>>,
    recent: Recent,
    menu_files: MenuFiles,
    open: Option<FileDlg>,
    saveas: Option<FileDlg>,
    host: Host,
    hover: Option<Hover>,
    /// Text drops waiting for their data, by where each landed.
    landed: std::collections::HashMap<repriseapp::DropId, reprisekit::controls::multiedit::Pos>,
    context: Option<editmenu::Menu>,
    printing: Printing,
    /// A file over the open limit, shown read-only; `edit` holds the page shown.
    paged: Option<paged::Paged>,
    /// The windows take no input while a walk across the pages runs.
    walking: Option<paged::Walking>,
    /// Holds the next walk until a test sends.
    #[cfg(test)]
    walk_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// [`Notepad::holds_log_off`] after the last event, read by the log off question off the main
    /// thread.
    unsaved: Arc<Mutex<Option<String>>>,
}

impl Notepad {
    pub(crate) fn dirty(&self) -> bool {
        self.edit.modified()
    }

    fn tell_unsaved(&self) {
        *reprisebus::mutex::lock(&self.unsaved) = self.holds_log_off();
    }

    /// Whether the recovery file has the unsaved text, and which text it is: its file's folder or,
    /// with no file, its first words. Also a recovered text that no answer took yet.
    fn holds_log_off(&self) -> Option<String> {
        const WORDS_CHARS: usize = 28;
        const LINES: usize = 100;
        if !self.dirty() {
            return self.asks.iter().find_map(|(_, ask)| match ask {
                Ask::Recovered(claim, name) if claim.lasts() => {
                    Some(tr!("logout-recovered", name = name.as_str()))
                }
                _ => None,
            });
        }
        let kept = match self.kept() {
            true => "yes",
            false => "no",
        };
        if let Some(path) = &self.path {
            let folder = reprisefs::launcher::folder_name(path);
            return Some(tr!("logout-in-folder", kept = kept, folder = folder));
        }
        let lines = self.edit.lines().iter().take(LINES);
        Some(match file::first_words(lines, WORDS_CHARS) {
            Some(words) => tr!("logout-words", kept = kept, words = words),
            None => tr!("logout-unsaved"),
        })
    }

    fn new(path: Option<PathBuf>) -> Notepad {
        let settings = Settings::default();
        let mono = edit_font(&settings);
        let bar = Bar::with_trees(menus());
        let mut np = Notepad {
            edit: MultiEdit::new(""),
            format: Format::default(),
            view: View::default(),
            caret_seen: None,
            metrics: Metrics::default(),
            mono,
            settings,
            saved_settings: Arc::default(),
            unsaved_settings: Arc::default(),
            told_unsaved_settings: false,
            settings_path: None,
            bar,
            stamp: None,
            beside: None,
            zip_entry: None,
            locked_zip: None,
            origin_read: None,
            zip_save: JobBox::default(),
            zip_writes: None,
            path: None,
            dragging: None,
            thumb: ThumbDrag::default(),
            text_clicks: DoubleClick::default(),
            alt_arm: AltArm::default(),
            zoom: 100,
            zoom_rows: RowCarry::default(),
            goto: None,
            finder: None,
            font: None,
            font_sample: None,
            last_query: None,
            last_with: String::new(),
            about: AboutBox::default(),
            find_focused: None,
            event_win: MAIN,
            aimed: MAIN,
            main_size: None,
            pending: Pending::default(),
            asks: Asks::new(ASK),
            rescue_dir: recovery_dir(),
            rescued: None,
            keeping: Default::default(),
            home: None,
            recycling: Vec::new(),
            recovering: None,
            accepted: Vec::new(),
            typing: file::Typing::default(),
            opening: None,
            discarding: None,
            #[cfg(test)]
            open_gate: None,
            saves: None,
            saving: None,
            wrote: Default::default(),
            unstopped: None,
            #[cfg(test)]
            save_gate: None,
            writes: None,
            closing: None,
            #[cfg(test)]
            rescue_gate: None,
            recent: Recent::at(DESKTOP, None),
            menu_files: MenuFiles::new(menu::row::RECENT),
            open: None,
            saveas: None,
            host: Host::default(),
            hover: None,
            landed: Default::default(),
            context: None,
            printing: Printing::new(&tr!("name")).with_headers(),
            paged: None,
            walking: None,
            #[cfg(test)]
            walk_gate: None,
            unsaved: Arc::default(),
        };
        np.host.picks_missing = true;
        np.sync_toggles();
        if let Some(p) = path {
            np.open_file(p, None, opening::Missing::Asks);
        }
        np.sync_menus();
        np
    }

    fn follow(&mut self, ctx: &Ctx) {
        self.metrics.follow_look(&ctx.theme.controls());
        let px = reprisekit::theme::text_px(fontdlg::px(self.settings.size), ctx.text_size);
        let px = ((px * self.zoom + 50) / 100).max(1);
        self.metrics.font_px = px;
        self.metrics.bold = self.settings.bold;
        self.metrics.line_h = Metrics::for_font(self.mono.get(), px).line_h;
    }

    /// The file's, or Untitled.
    fn doc_name(&self) -> String {
        (self.path.as_deref())
            .and_then(Path::file_name)
            .map_or_else(|| tr!("untitled"), |n| n.to_string_lossy().into_owned())
    }

    /// The edit's own window, or its Find or Replace window, holds the keyboard.
    fn edit_focused(&self, ctx: &Ctx) -> bool {
        ctx.theme.active || self.find_focused.is_some_and(|w| self.finder_form(w).is_some())
    }

    fn finder_form(&self, win: WinId) -> Option<&Form> {
        self.finder.as_ref().filter(|(w, _)| *w == win).map(|(_, f)| f)
    }

    /// The form that is all `win` draws.
    fn fields_form(&self, win: WinId) -> Option<&Form> {
        match win {
            GOTO => self.goto.as_ref(),
            _ => self.finder_form(win),
        }
    }

    fn file_dlg(&self, win: WinId) -> Option<&FileDlg> {
        match win {
            OPEN => self.open.as_ref(),
            SAVEAS => self.saveas.as_ref(),
            _ => None,
        }
    }
}

impl App for Notepad {
    fn title(&self) -> String {
        let name = match self.dirty() {
            true => reprisekit::kit_tr!("unsaved-name", name = self.doc_name()),
            false => self.doc_name(),
        };
        match self.paged {
            Some(_) => tr!("window-title-read-only", name = name),
            None => tr!("window-title", name = name),
        }
    }
    fn app_id(&self) -> String {
        "reprise.notepad".into()
    }
    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size((568, 328))
    }

    fn start(&mut self, _waker: Waker) -> Start {
        self.recent.start();
        Start::Continue
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let u = ctx.form_units();
        let mut kids = Vec::new();
        if self.goto.is_some() {
            kids.push(Child::modal(GOTO, tr!("title-go-to"), u.size(GOTO_CLIENT)));
        }
        if let Some((win, _)) = self.finder {
            let (title, client) = match win {
                FIND => (reprisekit::kit_tr!("find-title"), finddlg::FIND_CLIENT),
                _ => (tr!("title-replace"), finddlg::REPLACE_CLIENT),
            };
            kids.push(Child::sheet(win, title, u.size(client)));
        }
        if self.font.is_some() {
            kids.push(repriseapp::fontdlg::child(FONT, u));
        }
        kids.extend(self.about.child(ctx));
        if self.open.is_some() {
            kids.push(Child::resizable(
                OPEN,
                tr!("title-open"),
                self.open.as_ref().map_or(CLIENT, FileDlg::client),
            ));
        }
        if self.saveas.is_some() {
            kids.push(Child::resizable(
                SAVEAS,
                reprisekit::kit_tr!("save-as"),
                self.saveas.as_ref().map_or(CLIENT, FileDlg::client),
            ));
        }
        kids.extend(self.printing.children(ctx));
        kids.extend(self.zip_save.child(ctx));
        kids.extend(self.asks.child(ctx));
        kids
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Handoff(h) = &ev {
            self.printing.handoff(h.clone());
        }
        self.aim(win, ctx);
        self.follow(ctx);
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
        let was = (win == MAIN && named).then(|| self.main_shown(ctx));
        let fields = (self.fields_form(win)).and_then(|f| fields_before(f, &ev, ctx));
        let resized = ev == Event::Resized;
        // A save marks the text it wrote saved, an open replaces it and a walk shows its page when
        // they land: no window changes it meanwhile but the box of the job.
        let held = self.walk_holds(&ev) || self.opening() || self.saving();
        let busy =
            self.zip_save.running() && !self.zip_save.owns(win) || held && !self.asks.owns(win);
        if busy && repriseapp::jobbox::is_input(&ev) {
            return Reply::none();
        }
        // The edit shows its selection while Find or Replace has the keyboard, so their focus
        // redraws it too.
        let find_focus = match (win, &ev) {
            (FIND | REPLACE_WIN, Event::Focus(on)) => Some(*on),
            _ => None,
        };
        if let Some(on) = find_focus {
            self.find_focused = on.then_some(win);
        }
        let printed = win == MAIN && matches!(ev, Event::Wake) && self.printing.wake();
        let woke = win == MAIN && matches!(ev, Event::Wake);
        let recycled = woke && self.take_recycled();
        let unsaved = woke && self.tell_unsaved_settings();
        let listed = woke && self.recent.wake();
        if recycled || unsaved {
            self.closing = None;
        }
        if woke
            && self.closing.is_some_and(|by| {
                // A document write ends whatever the wait: a quit mid-write could leave the
                // file half written.
                !self.still_writing() && (!self.writing() || std::time::Instant::now() >= by)
            })
        {
            if self.writing() {
                log::error!("notepad: quit with writes still out; home does not answer");
            }
            return Reply::quit();
        }
        let recovered = woke.then(|| self.take_recovering()).flatten();
        let opened = woke.then(|| self.take_opening()).flatten();
        let written = woke.then(|| self.take_saving()).flatten();
        let saved = match (win, &ev) {
            (MAIN, Event::Wake) => self.zip_save.wake(),
            _ => Woke::Nothing,
        };
        self.event_win = match win {
            GOTO | FIND | REPLACE_WIN | FONT | OPEN | SAVEAS => win,
            w if self.asks.owns(w) => self.parent(w).unwrap_or(MAIN),
            _ => MAIN,
        };
        let reply = match win {
            GOTO => self.goto_event(ev, ctx),
            FIND | REPLACE_WIN => self.finder_event(win, ev, ctx),
            FONT => self.font_event(ev, ctx),
            w if self.zip_save.owns(w) => self.zip_save.event(&ev, ctx),
            w if self.printing.owns(w) => self.print_event(w, ev, ctx),
            w if self.asks.owns(w) => self.ask_event(w, ev, ctx),
            w if self.about.owns(w) => self.about.event(&ev, &ctx.text, &ctx.forms()),
            OPEN => self.open_event(ev, ctx),
            SAVEAS => self.saveas_event(ev, ctx),
            _ => self.main_event(ev, ctx),
        };
        self.event_win = MAIN;
        let reply = match saved {
            Woke::Nothing => reply,
            Woke::Shown => reply.and(Reply::redraw_all()),
            Woke::Ended(ended) => reply.and(self.zip_saved(ended)),
        };
        let reply = Reply {
            redraw_all: reply.redraw_all
                || find_focus.is_some()
                || printed
                || recycled
                || unsaved
                || listed,
            ..reply
        };
        let mut reply = [recovered, opened, written]
            .into_iter()
            .flatten()
            .fold(reply, Reply::and)
            .and(self.open_accepted());
        // The next frame does this for a new size: a drag passes many widths, and each wraps a
        // large text again.
        if win == MAIN && !resized {
            self.hold_caret(ctx);
        }
        // Selection and text change in many places, so the rows are greyed after every event.
        self.sync_menus();
        self.keep_text(std::time::Instant::now());
        self.tell_unsaved();
        if let Some(was) = was {
            self.name_changed(&mut reply, &was, ctx);
        }
        if let Some(form) = self.fields_form(win) {
            name_fields(&mut reply, form, fields, ctx);
        }
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.aim(win, ctx);
        self.follow(ctx);
        match win {
            GOTO | FIND | REPLACE_WIN => repriseapp::draw_form_of(self, win, c, ctx),
            FONT => self.draw_font(c, ctx),
            w if self.zip_save.owns(w) => self.zip_save.draw(c, ctx),
            w if self.printing.owns(w) => self.printing.draw(w, c, ctx),
            w if self.asks.owns(w) => self.asks.draw(c, &ctx.forms(), &ctx.text),
            w if self.about.owns(w) => self.about.draw(c, &ctx.forms(), &ctx.text),
            _ => {
                if win == MAIN {
                    self.hold_caret(ctx);
                }
                self.draw_main(c, ctx);
            }
        }
    }
}

impl Extended for Notepad {
    fn hold_opens_menu(&mut self, win: WinId, (x, y): (i32, i32), ctx: &Ctx) -> bool {
        win == MAIN && self.dragging.is_some() && self.edit_layout(ctx).inner.contains(x, y)
    }

    fn fonts_landed(&mut self, ctx: &mut Ctx) {
        self.reload_fonts(ctx);
    }

    /// An Untitled window starts again empty.
    fn reopen(&self, win: WinId) -> Option<String> {
        let path = std::path::absolute(self.path.as_ref().filter(|_| win == MAIN)?).ok()?;
        path.to_str().map(String::from)
    }

    fn emergency(&mut self) {
        self.rescue();
    }

    /// Quit waits for the writes still out.
    fn hidden(&self) -> bool {
        self.closing.is_some()
    }

    fn draw_failed(&mut self, error: &str) -> Reply {
        self.fail(&tr!("draw-failed", error = error));
        Reply::redraw()
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        if self.printing.owns(win) {
            return self.printing.parent(win);
        }
        let open = |w: WinId| match w {
            GOTO => self.goto.is_some(),
            FIND | REPLACE_WIN => self.finder_form(w).is_some(),
            FONT => self.font.is_some(),
            OPEN => self.open.is_some(),
            SAVEAS => self.saveas.is_some(),
            _ => false,
        };
        Some(self.asks.parent(win).filter(|&w| open(w)).unwrap_or(MAIN))
    }

    fn min_size(&self, win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
        self.file_dlg(win).map(FileDlg::min_client)
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != MAIN {
            return repriseapp::reader_popup(self, win, ctx);
        }
        if self.bar.open.is_some() {
            return Some(Box::new(&mut self.bar));
        }
        Some(Box::new(&mut self.context))
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let form = match win {
            GOTO => self.goto.as_mut()?,
            FIND | REPLACE_WIN => self.finder_form_mut(win)?,
            FONT => self.font.as_mut()?,
            w if self.printing.owns(w) => return self.printing.drop_form(w),
            _ => return None,
        };
        Some(DropForm { form, px: None })
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let dlg = match win {
            OPEN => self.open.as_mut()?,
            SAVEAS => self.saveas.as_mut()?,
            _ => return None,
        };
        Some(FileDrop { dlg, host: &mut self.host })
    }

    fn reader(&mut self, win: WinId, act: repriseapp::Reader, ctx: &Ctx) -> bool {
        match (win, act) {
            (repriseapp::MAIN, repriseapp::Reader::Select { anchor, caret, .. }) => {
                self.edit.select(self.edit.pos_of(anchor), self.edit.pos_of(caret));
                true
            }
            _ => repriseapp::reader_forms(self, win, act, ctx),
        }
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        self.aim(win, ctx);
        self.follow(ctx);
        match win {
            GOTO | FIND | REPLACE_WIN => repriseapp::access_form_of(self, win, tree, ctx),
            FONT => self.access_font(tree, ctx),
            w if self.zip_save.owns(w) => self.zip_save.access(tree, ctx),
            w if self.printing.owns(w) => self.printing.access(w, tree, ctx),
            w if self.asks.owns(w) => self.asks.access(tree, &ctx.text, &ctx.forms()),
            w if self.about.owns(w) => self.about.access(tree, &ctx.text, &ctx.forms()),
            _ => self.access_main(tree, ctx),
        }
    }
}

const DESKTOP: &str = "reprise-notepad.desktop";
/// Opens the recovery file that follows, in place of offering the files kept.
const RECOVERED: &str = "--recovered";

/// `args`: a file to open, or [`RECOVERED`] and a recovery file.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let mut args = args.into_iter().map(std::path::PathBuf::from);
    let (path, recovered) = match args.next() {
        Some(flag) if flag.as_os_str() == RECOVERED => (None, args.next()),
        path => (path, None),
    };
    let mut notepad = Notepad::new(path.clone());
    notepad.recent = Recent::new(DESKTOP);
    notepad.settings_path = settings::path();
    notepad.load_settings();
    if let Some(p) = notepad.path.clone() {
        notepad.recent.record(&p);
    }
    match recovered {
        Some(file) => notepad.open_recovered(file, None),
        None if reprisebus::instance::restored(DESKTOP) => notepad.offer_own(path.as_deref()),
        None => notepad.offer_recovered(),
    }
    notepad.tell_unsaved();
    let (unsaved, wake) = (notepad.unsaved.clone(), repriseapp::waker().waking());
    reprisebus::inhibit::on_query_end(move || {
        // The next answer sees whether the recovery file is still there.
        wake();
        reprisebus::mutex::lock(&unsaved).clone()
    });
    repriseapp::run(Box::new(notepad)).unwrap_or_else(|e| e.exit());
}

/// What the zip that `path` was copied out of lets its saves do. Read on a thread: its central
/// directory and the copy may be large or on a slow mount.
fn read_origin(path: Option<&Path>) -> Option<OriginRead> {
    let path = path?;
    let zip = reprisefs::archivecopy::origin(path)?;
    let path = path.to_path_buf();
    let read = move || reprisefs::archivecopy::zip_origin(&path);
    Some((zip, thread("notepad-origin", None, read)))
}

/// The zip, and what [`read_origin`]'s thread reads of it.
type OriginRead = (PathBuf, std::sync::mpsc::Receiver<Option<ZipOrigin>>);

/// How long a save or close waits for [`read_origin`].
const ORIGIN_WAIT: std::time::Duration = std::time::Duration::from_millis(200);

impl Notepad {
    /// Waits up to [`ORIGIN_WAIT`]. A read still under way is kept for the next ask, and until then
    /// a save says the zip is still being read.
    fn origin_known(&mut self) {
        let Some((zip, rx)) = self.origin_read.take() else {
            return;
        };
        match rx.recv_timeout(ORIGIN_WAIT) {
            Ok(Some(ZipOrigin::Updatable(entry))) => self.zip_entry = Some((entry, false)),
            Ok(Some(ZipOrigin::Locked(zip))) => self.locked_zip = Some(zip),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => self.origin_read = Some((zip, rx)),
            Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
        }
    }

    /// Forgets where the document before was and the zip it came out of, and starts reading the one
    /// `path` came out of.
    fn adopt_origin(&mut self, path: Option<&Path>) {
        self.beside = None;
        self.zip_entry = None;
        self.locked_zip = None;
        self.origin_read = read_origin(path);
    }
}

#[cfg(test)]
mod tests;
