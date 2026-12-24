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

use dialogs::{Ask, FormStep, form_event, goto_form, ok_box};
use document::{
    ENCODINGS, Encoding, Format, MAX_RECOVERED_BYTES, READ_AS, Undecodable, encode, encoding_name,
    open_failed_text, read_recovered, recovery_dir, shown_encoding,
};
use drop::Hover;
use menu::menus;
use pending::{Discard, Pending, PendingAction};
use repriseapp::about::AboutBox;
use repriseapp::asks::{Answer, Asks};
use repriseapp::filedlg::{Driven, Host};
use repriseapp::jobbox::{JobBox, Woke};
use repriseapp::keys::AltArm;
use repriseapp::keys::{dialog_key, fields_before, form_clipboard, name_fields};
use repriseapp::oneshot::{self, MsgBox};
use repriseapp::print::Printing;
use repriseapp::recent::{MenuFiles, Recent};
use repriseapp::stamp::{Seen, Stamp};
use repriseapp::{
    App, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Child, Ctx, DropForm, Event, Extended, FileDrop,
    KeyInput, MAIN, PointerInput, Reply, Start, Waker, WinId,
};
use reprisefs::archivecopy::ZipOrigin;
use reprisefs::recovery::Claim;
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{self, Axis, ScrollHit};
use reprisekit::controls::editmenu;
use reprisekit::controls::filedlg::{CLIENT, DlgMode, Fields, FileDlg};
use reprisekit::controls::finddlg;
use reprisekit::controls::fontdlg;
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menu::{MenuCtx, MenuItem, MenuTree};
use reprisekit::controls::menubar::{self, Action, Bar, Key};
use reprisekit::controls::msgbox;
use reprisekit::controls::multiedit::{self, Metrics, MultiEdit, MultiKey, View};
use reprisekit::controls::scrollbar::ThumbDrag;
use reprisekit::controls::statusbar::{self, Panel, StatusBar};
use reprisekit::look::Paint;
use reprisekit::look::widgets::draw_scroll_corner;
use reprisekit::pointer::DoubleClick;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{TextRenderer, access_key};
use reprisekit::textedit::{EditKey, TextEdit, keysym};
use reprisekit::theme::Theme;
use reprisekit::tr;
use settings::Settings;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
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
    /// The text area's shape when the main window last showed it, and whether the caret's row
    /// was in view then ([`Notepad::hold_caret`]).
    caret_seen: Option<(window::Shape, bool)>,
    metrics: Metrics,
    mono: EditFont,
    /// What Notepad keeps between runs: the font, Word Wrap and the status bar.
    settings: Settings,
    /// Where `settings` is kept; None keeps them for this run only.
    settings_path: Option<PathBuf>,
    bar: Bar,
    path: Option<std::path::PathBuf>,
    /// The zip and the path inside it the document was copied out of, which a save of the
    /// copy offers to write into, and whether a Yes to updating the zip was given for this
    /// document, after which its saves update the zip without asking.
    zip_entry: Option<(PathBuf, PathBuf, bool)>,
    /// The password-protected zip the document was copied out of, which its saves cannot
    /// update: they offer Save As, saying why.
    locked_zip: Option<PathBuf>,
    /// The zip the document came out of and the read of `zip_entry` and `locked_zip` while it
    /// runs ([`read_origin`]).
    origin_read: Option<OriginRead>,
    /// The save into `zip_entry`'s zip while it runs, with its progress box.
    zip_save: JobBox,
    waker: Option<Waker>,
    /// `path` as it was opened or last saved; a save asks first when the file no longer matches.
    stamp: Option<Stamp>,
    /// The encoding, BOM and line end the file was opened or last saved with; a save writes them.
    format: Format,
    /// Where the held selection drag's pointer last was; ticks scroll from there.
    dragging: Option<(i32, i32)>,
    thumb: ThumbDrag,
    /// Left presses in the text, paired into the double click that selects a word.
    text_clicks: DoubleClick<()>,
    /// Alt went down and nothing else since; Alt's release activates the menu bar unless anything
    /// took the keyboard in between.
    alt_arm: AltArm,
    status_bar: bool,
    /// The text's size in percent of its own (View > Zoom).
    zoom: u32,
    goto: Option<Form>,
    find: Option<Form>,
    replace: Option<Form>,
    /// Format > Font while it is open, and its sample's face with the family it was loaded for.
    font: Option<Form>,
    font_sample: Option<repriseapp::fontdlg::Sample>,
    last_query: Option<(String, multiedit::FindOpts)>,
    /// Replace with as Replace last acted on it, for the next Replace.
    last_with: String,
    info_icon: Option<Canvas>,
    about: AboutBox,
    /// The window holds the keyboard, so it draws the caret.
    focused: bool,
    /// The Find or Replace window holds the keyboard, so the edit keeps showing a found match.
    find_focused: Option<WinId>,
    /// The dialog whose event is being handled, else `MAIN`: a box raised during it covers that
    /// dialog, so the keyboard goes back there when the box closes. A box raised by another box's
    /// answer covers what that box covered.
    event_win: WinId,
    /// The window `Ctx` is aimed at in the event or draw being handled.
    aimed: WinId,
    /// The main window's client size as of its last event or draw: a dialog's event lays the text
    /// out in it, as its `Ctx` holds the dialog's size.
    main_size: Option<(i32, i32)>,
    app_icon: Option<Canvas>,
    warn_icon: Option<Canvas>,
    /// The icon scale `info_icon`, `app_icon` and `warn_icon` were fetched at.
    icons_scale: i32,
    pending: Pending,
    /// The message boxes, in turn: questions, Not found and errors.
    asks: Asks<Ask>,
    /// Where unsaved text is kept and the next start finds it.
    rescue_dir: Option<PathBuf>,
    /// The recovery file of the document shown: the one it came from, or the one its unsaved text
    /// is kept in ([`keeping`]). Deleted once it is saved or discarded, and claimed so no other
    /// Notepad offers it meanwhile.
    rescued: Option<Claim>,
    keeping: keeping::Keeping,
    /// Reads and writes the settings file and the recovery dir, in order, off the loop: both are
    /// under home ([`Notepad::home`]).
    home: Option<reprisexdg::worker::Worker>,
    /// The waker `home`, `saves` and an open's job wake the loop with once the loop starts.
    home_wake: std::sync::Arc<std::sync::OnceLock<Waker>>,
    /// Declined recovery files still on their way to the Recycle Bin: a refusal is told on a wake.
    recycling: Vec<(String, reprisexdg::worker::Answer<std::io::Result<()>>)>,
    /// A recovery file Yes opens whose read has not answered: it opens on the wake it lands on.
    recovering: Option<(PathBuf, reprisexdg::worker::Answer<file::Rescue>)>,
    /// Recovery files answered Yes that open in windows of their own once no box is up
    /// ([`Notepad::open_accepted`]). A Notepad that ends before leaves them for the next start.
    accepted: Vec<Claim>,
    typing: file::Typing,
    /// The open of a file whose read has not answered: its box holds the windows' input back.
    opening: Option<opening::Opening>,
    /// No on Save changes before an open, held while the Open dialog it opened is up: the text
    /// goes once a file shows, and stays through a Cancel or a failure.
    discarding: Option<Discard>,
    /// Holds the next open's read until a test sends, as a disk that does not answer would.
    #[cfg(test)]
    open_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// Looks at and writes the files saves name, in order, off the loop ([`saving`]).
    saves: Option<reprisexdg::worker::Worker>,
    /// The save whose job has not answered: its box holds the windows' input back.
    saving: Option<saving::Saving>,
    wrote: saving::Wrote,
    /// The step and file of a save whose write was under way when Cancel came
    /// ([`Notepad::still_writing`]).
    unstopped: Option<(saving::Step, PathBuf)>,
    /// Holds the next save's job until a test sends, as a disk that does not answer would.
    #[cfg(test)]
    save_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// The last write queued on `home`; a close waits for it, and so for every write before it.
    writes: Option<reprisexdg::worker::Answer<()>>,
    /// Quit waits, hidden, for the writes still out on `home`, until this deadline.
    closing: Option<std::time::Instant>,
    /// Holds the rescue's write until a test sends, as a recovery dir that does not answer would.
    #[cfg(test)]
    rescue_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// Takes each file opened or saved.
    recent: Recent,
    /// The File menu's recent files.
    menu_files: MenuFiles,
    /// Kept here because `children(&self)` has no `Ctx`.
    dialog_text: Rc<TextRenderer>,
    /// The dialog font's px at 100%; file dialogs stay at it.
    dialog_px: u32,
    /// The forms theme with the dialog font at the text size: Find, Replace, Go To, About and the
    /// message boxes draw and size their windows with it; the main window opens at its text size.
    forms: Theme,
    open: Option<FileDlg>,
    saveas: Option<FileDlg>,
    host: Host,
    hover: Option<Hover>,
    /// Text drops waiting for their data, by where each landed.
    landed: std::collections::HashMap<repriseapp::DropId, reprisekit::controls::multiedit::Pos>,
    /// The text box's right-click menu while it is open.
    context: Option<editmenu::Menu>,
    /// File > Page Setup and Print, and the job last sent.
    printing: Printing,
    /// The file over the open limit shown read-only a page at a time, the page shown in `edit`.
    paged: Option<paged::Paged>,
    /// The walk across the pages of `paged` under way: its windows take no input meanwhile.
    walking: Option<paged::Walking>,
    /// Holds the next walk before its work until a test sends, as a disk that does not answer
    /// would.
    #[cfg(test)]
    walk_gate: Option<std::sync::mpsc::Receiver<()>>,
    /// [`Notepad::holds_log_off`] after the last event, read by the log off question off the main
    /// thread.
    unsaved: Arc<Mutex<Option<String>>>,
}

impl Notepad {
    /// Whether the text differs from the file's: closing asks to save it, and a kill leaves a
    /// recovery file. A file shown a page at a time never differs, unless it is recovered text
    /// not saved anywhere yet.
    pub(crate) fn dirty(&self) -> bool {
        match self.paged {
            Some(_) => self.rescued.is_some(),
            None => self.edit.modified(),
        }
    }

    fn tell_unsaved(&self) {
        *reprisebus::mutex::lock(&self.unsaved) = self.holds_log_off();
    }

    /// Why Notepad holds off a log off: whether its recovery file has the unsaved text, and which
    /// text it is, by its file's folder or, with no file, its first words.
    fn holds_log_off(&self) -> Option<String> {
        const WORDS_CHARS: usize = 28;
        const LINES: usize = 100;
        if !self.dirty() {
            return None;
        }
        let kept = match self.kept() {
            true => "yes",
            false => "no",
        };
        if let Some(folder) = self.path.as_ref().and_then(|p| p.parent()) {
            let name = folder.file_name().unwrap_or(folder.as_os_str());
            let folder = name.to_string_lossy();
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
            settings_path: None,
            bar,
            stamp: None,
            zip_entry: None,
            locked_zip: None,
            origin_read: None,
            zip_save: JobBox::default(),
            waker: None,
            path: None,
            dragging: None,
            thumb: ThumbDrag::default(),
            text_clicks: DoubleClick::default(),
            alt_arm: AltArm::default(),
            status_bar: false,
            zoom: 100,
            goto: None,
            find: None,
            replace: None,
            font: None,
            font_sample: None,
            last_query: None,
            last_with: String::new(),
            info_icon: None,
            about: AboutBox::default(),
            focused: false,
            find_focused: None,
            event_win: MAIN,
            aimed: MAIN,
            main_size: None,
            app_icon: None,
            warn_icon: None,
            icons_scale: 0,
            pending: Pending::default(),
            asks: Asks::new(ASK),
            rescue_dir: recovery_dir(),
            rescued: None,
            keeping: Default::default(),
            home: None,
            home_wake: Default::default(),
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
            dialog_text: repriseapp::start_text(),
            dialog_px: repriseapp::start_px(),
            forms: Theme::default(),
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
        np.sync_toggles();
        if let Some(p) = path {
            np.open_file(p, None, opening::Missing::New);
        }
        np.sync_menus();
        np
    }

    fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("untitled"));
        let name = match self.dirty() {
            true => tr!("unsaved-name", name = name),
            false => name,
        };
        match self.paged {
            Some(_) => tr!("window-title-read-only", name = name),
            None => tr!("window-title", name = name),
        }
    }

    fn follow(&mut self, ctx: &Ctx) {
        self.forms = ctx.forms();
        self.dialog_px = ctx.base_px();
        self.forms.fonts.size_px = self.forms.text.px(self.dialog_px);
        self.metrics.follow_look(&ctx.theme.controls());
        let px = reprisekit::theme::text_px(fontdlg::px(self.settings.size), ctx.text_size);
        let px = ((px * self.zoom + 50) / 100).max(1);
        self.metrics.font_px = px;
        self.metrics.bold = self.settings.bold;
        self.metrics.line_h = Metrics::for_font(self.mono.get(), px).line_h;
    }

    /// Whether the edit draws as focused: its window, or its open Find or Replace window, holds
    /// the keyboard.
    fn edit_focused(&self) -> bool {
        self.focused
            || self
                .find_focused
                .is_some_and(|w| self.find_form(w).is_some())
    }

    /// The Find or Replace form behind `win`.
    fn find_form(&self, win: WinId) -> Option<&Form> {
        match win {
            FIND => self.find.as_ref(),
            REPLACE_WIN => self.replace.as_ref(),
            _ => None,
        }
    }

    /// The form that is all `win` draws.
    fn fields_form(&self, win: WinId) -> Option<&Form> {
        match win {
            GOTO => self.goto.as_ref(),
            _ => self.find_form(win),
        }
    }

    /// The Open or Save As dialog behind `win`.
    fn file_dlg(&self, win: WinId) -> Option<&FileDlg> {
        match win {
            OPEN => self.open.as_ref(),
            SAVEAS => self.saveas.as_ref(),
            _ => None,
        }
    }

    /// `IconCache::get` needs `&mut` and `App::draw` gets `&Ctx`, so icons are fetched here, during
    /// an event, and kept.
    fn prime(&mut self, ctx: &mut Ctx) {
        self.follow(ctx);
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.info_icon = Some(ctx.box_icon(repriseapp::INFO_ICON));
            self.app_icon = ctx.icons.get("accessories-text-editor", 32);
            self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
        }
        for (b, ask) in self.asks.iter_mut() {
            if b.fields.icon.is_none() {
                b.fields.icon = match ask {
                    Ask::NotFound | Ask::Replaced | Ask::Opening | Ask::Saving => {
                        self.info_icon.clone()
                    }
                    _ => self.warn_icon.clone(),
                };
            }
        }
        self.host.icons.prime(&mut ctx.icons);
    }
}

impl App for Notepad {
    fn title(&self) -> String {
        Notepad::title(self)
    }
    fn app_id(&self) -> String {
        "reprise.notepad".into()
    }
    fn initial_size(&self) -> (i32, i32) {
        self.forms.text.size((568, 328))
    }

    fn start(&mut self, waker: Waker) -> Start {
        let _ = self.home_wake.set(waker.clone());
        // A read that landed before the loop ran had no waker to wake.
        if self.recovering.is_some() || self.opening() || self.saving() {
            waker.wake();
        }
        self.recent.start(waker.clone());
        self.waker = Some(waker);
        Start::Continue
    }

    fn children(&self) -> Vec<Child> {
        let mut kids = Vec::new();
        if self.goto.is_some() {
            kids.push(Child {
                id: GOTO,
                title: tr!("title-go-to"),
                size: self.forms.text.size(GOTO_CLIENT),
                fixed: true,
                modal: true,
            });
        }
        if self.find.is_some() {
            kids.push(Child {
                id: FIND,
                title: reprisekit::kit_tr!("find-title"),
                size: self.forms.text.size(finddlg::FIND_CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if self.replace.is_some() {
            kids.push(Child {
                id: REPLACE_WIN,
                title: tr!("title-replace"),
                size: self.forms.text.size(finddlg::REPLACE_CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if self.font.is_some() {
            kids.push(repriseapp::fontdlg::child(FONT, self.forms.text));
        }
        kids.extend(self.about.child(&self.forms));
        if self.open.is_some() {
            kids.push(Child {
                id: OPEN,
                title: tr!("title-open"),
                size: self.open.as_ref().map_or(CLIENT, FileDlg::client),
                fixed: false,
                modal: true,
            });
        }
        if self.saveas.is_some() {
            kids.push(Child {
                id: SAVEAS,
                title: tr!("title-save-as"),
                size: self.saveas.as_ref().map_or(CLIENT, FileDlg::client),
                fixed: false,
                modal: true,
            });
        }
        kids.extend(self.printing.children());
        kids.extend(self.zip_save.child(&self.forms));
        kids.extend(self.asks.child(&self.dialog_text, &self.forms));
        kids
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Handoff(h) = &ev {
            self.printing.handoff(h.clone());
        }
        self.aim(win, ctx);
        self.dialog_text = ctx.text.clone();
        self.prime(ctx);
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
        // The save into a zip writes the text as it was: no window edits or saves meanwhile.
        if self.zip_save.running() && !self.zip_save.owns(win) && repriseapp::jobbox::is_input(&ev)
        {
            return Reply::none();
        }
        // A walk across the pages shows a page when it ends: no window changes one meanwhile.
        if self.walk_holds(&ev) && !self.asks.owns(win) && repriseapp::jobbox::is_input(&ev) {
            return Reply::none();
        }
        // An open replaces the document when it lands: no window changes it meanwhile.
        if self.opening() && !self.asks.owns(win) && repriseapp::jobbox::is_input(&ev) {
            return Reply::none();
        }
        // A save marks the text it wrote saved when it lands: no window changes it meanwhile.
        if self.saving() && !self.asks.owns(win) && repriseapp::jobbox::is_input(&ev) {
            return Reply::none();
        }
        // The keyboard is in a dialog, so a held Alt will be released there.
        if win != MAIN {
            self.alt_arm.interrupt();
        }
        // Selection and text change in many places (the pointer, Find, Replace), so the rows
        // are greyed after every event, before the next draw or menu choice.
        let clip = match win {
            GOTO | FIND | REPLACE_WIN | FONT => self
                .drop_form(win)
                .map(|d| form_clipboard(d.form.focused_edit(), &ev)),
            _ => None,
        };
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
        let listed = woke && self.recent.wake();
        if recycled {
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
            return Reply {
                quit: true,
                ..Default::default()
            };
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
            FIND => self.find_event(ev, ctx),
            REPLACE_WIN => self.replace_event(ev, ctx),
            FONT => self.font_event(ev, ctx),
            w if self.zip_save.owns(w) => self.zip_save.event(&ev, ctx),
            w if self.printing.owns(w) => self.print_event(w, ev, ctx),
            w if self.asks.owns(w) => self.ask_event(w, ev, ctx),
            w if self.about.owns(w) => self.about.event(&ev, &self.dialog_text, &self.forms),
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
        let reply = match clip {
            Some(clip) => reply.with_clipboard(clip),
            None => reply,
        };
        let reply = Reply {
            redraw_all: reply.redraw_all || find_focus.is_some() || printed || recycled || listed,
            ..reply
        };
        let mut reply = [recovered, opened, written]
            .into_iter()
            .flatten()
            .fold(reply, Reply::and)
            .and(self.open_accepted());
        if win == MAIN {
            self.hold_caret(ctx);
        }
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
        self.dialog_text = ctx.text.clone();
        self.follow(ctx);
        let cs = &ctx.theme.colors;
        let forms = ctx.forms();
        match win {
            GOTO => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(f) = &self.goto {
                    form::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..forms.paint()
                        },
                        f,
                        true,
                        forms.fonts.size_px,
                    );
                }
            }
            FIND | REPLACE_WIN => {
                c.fill_rect(c.bounds(), cs.button_face);
                if let Some(f) = self.find_form(win) {
                    form::draw(
                        c,
                        &ctx.text,
                        &Paint {
                            s: 1,
                            ..self.forms.paint()
                        },
                        f,
                        true,
                        self.forms.fonts.size_px,
                    );
                }
            }
            FONT => self.draw_font(c, ctx),
            w if self.zip_save.owns(w) => self.zip_save.draw(c, ctx),
            w if self.printing.owns(w) => self.printing.draw(w, c, ctx),
            w if self.asks.owns(w) => self.asks.draw(c, &self.forms, &self.dialog_text),
            w if self.about.owns(w) => self.about.draw(c, &self.forms, &self.dialog_text),
            OPEN | SAVEAS => {
                if let Some(d) = self.file_dlg(win) {
                    d.draw(
                        c,
                        &self.dialog_text,
                        &Paint {
                            s: 1,
                            ..self.forms.paint()
                        },
                        Rect::new(0, 0, d.client().0, d.client().1),
                        self.forms.fonts.size_px,
                    );
                }
            }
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
    fn fonts_landed(&mut self, ctx: &mut Ctx) {
        self.reload_fonts(ctx);
    }

    /// The file the window shows; an Untitled one starts again empty.
    fn reopen(&self, win: WinId) -> Option<String> {
        let path = std::path::absolute(self.path.as_ref().filter(|_| win == MAIN)?).ok()?;
        path.to_str().map(String::from)
    }

    fn emergency(&mut self) {
        self.rescue();
    }

    /// Quit waits, with no window, for the writes still out.
    fn hidden(&self) -> bool {
        self.closing.is_some()
    }

    fn draw_failed(&mut self, error: &str) -> Reply {
        self.fail(&tr!("draw-failed", error = error));
        Reply::redraw()
    }

    /// A box covers the window it was raised over while that window is open, else `MAIN`.
    fn parent(&self, win: WinId) -> Option<WinId> {
        if self.printing.owns(win) {
            return self.printing.parent(win);
        }
        let open = |w: WinId| match w {
            GOTO => self.goto.is_some(),
            FIND | REPLACE_WIN => self.find_form(w).is_some(),
            FONT => self.font.is_some(),
            OPEN => self.open.is_some(),
            SAVEAS => self.saveas.is_some(),
            _ => false,
        };
        Some(self.asks.parent(win).filter(|&w| open(w)).unwrap_or(MAIN))
    }

    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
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
        let (form, px) = match win {
            GOTO => (self.goto.as_mut()?, None),
            FIND => (self.find.as_mut()?, Some(self.forms.fonts.size_px)),
            REPLACE_WIN => (self.replace.as_mut()?, Some(self.forms.fonts.size_px)),
            FONT => (self.font.as_mut()?, Some(self.forms.fonts.size_px)),
            w if self.printing.owns(w) => return self.printing.drop_form(w),
            _ => return None,
        };
        Some(DropForm { form, px })
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let dlg = match win {
            OPEN => self.open.as_mut()?,
            SAVEAS => self.saveas.as_mut()?,
            _ => return None,
        };
        Some(FileDrop {
            dlg,
            host: &mut self.host,
        })
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        self.aim(win, ctx);
        self.follow(ctx);
        let dt = &self.dialog_text;
        let (forms, fpx) = (&self.forms, self.forms.fonts.size_px);
        match win {
            GOTO => {
                if let Some(f) = &self.goto {
                    oneshot::access_form(f, tree, &ctx.text, ctx.forms().fonts.size_px);
                }
            }
            FIND | REPLACE_WIN => {
                if let Some(f) = self.find_form(win) {
                    oneshot::access_form(f, tree, &ctx.text, fpx);
                }
            }
            FONT => self.access_font(tree),
            w if self.zip_save.owns(w) => self.zip_save.access(tree, ctx),
            w if self.printing.owns(w) => self.printing.access(w, tree, ctx),
            w if self.asks.owns(w) => self.asks.access(tree, dt, forms),
            w if self.about.owns(w) => self.about.access(tree, dt, forms),
            OPEN | SAVEAS => {
                if let Some(d) = self.file_dlg(win) {
                    d.access(tree, Rect::new(0, 0, d.client().0, d.client().1), dt, fpx);
                }
            }
            _ => self.access_main(tree, ctx),
        }
    }
}

const DESKTOP: &str = "reprise-notepad.desktop";
/// The flag before a recovery file whose text Notepad opens in place of offering the files kept.
const RECOVERED: &str = "--recovered";

/// Runs the program; `args` are the command line after the program's name: a file to open, or
/// [`RECOVERED`] and a recovery file.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let mut args = args.into_iter().map(std::path::PathBuf::from);
    let (path, recovered) = match args.next() {
        Some(flag) if flag.as_os_str() == RECOVERED => (None, args.next()),
        path => (path, None),
    };
    let mut notepad = Notepad::new(path);
    notepad.forms = repriseapp::start_forms();
    notepad.recent = Recent::new(DESKTOP);
    notepad.settings_path = settings::path();
    notepad.load_settings();
    if let Some(p) = notepad.path.clone() {
        notepad.recent.record(&p);
    }
    match recovered {
        Some(file) => notepad.open_recovered(file, None),
        None => notepad.offer_recovered(),
    }
    notepad.tell_unsaved();
    let unsaved = notepad.unsaved.clone();
    reprisebus::inhibit::on_query_end(move || reprisebus::mutex::lock(&unsaved).clone());
    repriseapp::run(Box::new(notepad)).unwrap_or_else(|e| e.exit());
}

/// Reads on a thread what the zip the archive copy `path` came out of lets its saves do
/// ([`reprisefs::archivecopy::zip_origin`]), as its central directory may be large or on a slow
/// mount. None for a file that is no archive copy.
fn read_origin(path: Option<&Path>) -> Option<OriginRead> {
    let path = path?;
    let zip = reprisefs::archivecopy::origin(path)?;
    let (tx, rx) = std::sync::mpsc::channel();
    let path = path.to_path_buf();
    std::thread::spawn(move || drop(tx.send(reprisefs::archivecopy::zip_origin(&path))));
    Some((zip, rx))
}

/// The zip an archive copy came out of, and what [`read_origin`]'s thread reads of it.
type OriginRead = (PathBuf, std::sync::mpsc::Receiver<Option<ZipOrigin>>);

/// How long a save or close waits for [`read_origin`] before it goes on without it.
const ORIGIN_WAIT: std::time::Duration = std::time::Duration::from_millis(200);

impl Notepad {
    /// Takes in what [`read_origin`] read, waiting up to [`ORIGIN_WAIT`] for it: a save asks it,
    /// and so does closing. A read still under way is kept for the next ask, and until then a
    /// save says the zip is still being read.
    fn origin_known(&mut self) {
        let Some((zip, rx)) = self.origin_read.take() else {
            return;
        };
        match rx.recv_timeout(ORIGIN_WAIT) {
            Ok(Some(ZipOrigin::Updatable(zip, inner))) => {
                self.zip_entry = Some((zip, inner, false));
            }
            Ok(Some(ZipOrigin::Locked(zip))) => self.locked_zip = Some(zip),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => self.origin_read = Some((zip, rx)),
            Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {}
        }
    }

    /// Forgets the zip the document came out of, and starts reading the one `path` came out of.
    fn adopt_origin(&mut self, path: Option<&Path>) {
        self.zip_entry = None;
        self.locked_zip = None;
        self.origin_read = read_origin(path);
    }
}

#[cfg(test)]
mod tests;
