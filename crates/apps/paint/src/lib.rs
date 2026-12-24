#[cfg(test)]
reprisebus::test_session!();

mod art;
mod bitmap;
mod colors;
mod dialogs;
mod doc;
mod effects;
mod file;
mod files;
mod history;
mod input;
mod mapping;
mod menu;
mod print;
mod ribbon;
mod scan;
mod shapes;
mod state;
mod textbox;
mod view;

reprisekit::strings!("paint");

use bitmap::{Bitmap, WHITE};
use doc::{Doc, Tool};
use repriseapp::about::AboutBox;
use repriseapp::asks::Asks;
use repriseapp::colordlg::ColorDialog;
use repriseapp::decode::Decoders;
use repriseapp::filedlg::Host;
use repriseapp::jobbox::{JobBox, Woke};
use repriseapp::keys::AltArm;
use repriseapp::oneshot::{self, MsgBox};
use repriseapp::print::Printing;
use repriseapp::recent::{MenuFiles, Recent};
use repriseapp::stamp::{Seen, Stamp};
use repriseapp::{
    App, Child, Ctx, DropForm, Event, Extended, FileDrop, MAIN, Reply, Start, Waker, WinId,
};
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::FileDlg;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menubar::Bar;
use reprisekit::controls::scrollbar::PageScroll;
use reprisekit::controls::sizehandles;
use reprisekit::look::Paint as Look;
use reprisekit::pointer::{DoubleClick, Interaction};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const PROMPT: WinId = WinId::named("prompt");
const DIALOG: WinId = WinId::named("dialog");
const FONTS: WinId = WinId::named("fonts");
const OPEN: WinId = WinId::named("open");
const SAVEAS: WinId = WinId::named("saveas");
const COLORS: WinId = WinId::named("colors");

/// A fresh picture's size.
const NEW_SIZE: (i32, i32) = (480, 320);

/// What waits on a prompt's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Prompt {
    Error,
    /// Save changes before `Then`; Yes saves first, No goes ahead, Cancel stays.
    SaveChanges(Then),
    Overwrite(PathBuf, reprisefs::stillfile::Still),
    /// The save over the picture's own file loses something it says; Yes saves.
    Loses(reprisefs::stillfile::Still, files::Dest),
    /// Another program wrote the picture's own file, now as seen here; Yes saves over it.
    Changed(reprisefs::stillfile::Still, files::Dest, Seen),
    /// The picture's file takes no writes; OK opens Save As on its name, then `Then` runs.
    ReadOnly(Option<Then>),
    /// The file came out of a zip; Yes writes the picture into it, No opens Save As on its name,
    /// and `Then` runs once either saved.
    Update(Option<Then>),
    /// A recovery file; Yes opens its picture.
    Recovered(PathBuf),
    /// The picture has no file the desktop background can show; OK opens Save As.
    SaveForBackground,
    /// The background-to-be has to grow a lot to cover the screen: its own size, or enlarged.
    SmallBackground(PathBuf),
}

/// What runs once the picture is saved or its changes are let go.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Then {
    New,
    Open,
    /// A file picked in Open.
    Pick(PathBuf),
    Quit,
    Background,
    /// File > From Scanner or Camera...
    Scan,
}

/// The box the keyboard is in where the tool box and colour box show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeysIn {
    Tools,
    Colors,
}

struct Paint {
    doc: Doc,
    tool: Tool,
    /// The tool the color picker goes back to.
    before_pick: Tool,
    path: Option<PathBuf>,
    /// The file at `path` as Paint last read or wrote it.
    stamp: Option<Stamp>,
    /// The zip and the path inside it the picture was copied out of, which a save of the copy
    /// offers to write into, and whether a Yes to updating the zip was given for this picture,
    /// after which its saves update the zip without asking.
    zip_entry: Option<(PathBuf, PathBuf, bool)>,
    /// The save into `zip_entry`'s zip while it runs, with its progress box, and what runs once
    /// it lands.
    zip_save: JobBox,
    zip_then: Option<Then>,
    /// The encoder refused the color profile of the picture being saved ([`Paint::saved`]).
    profile_refused: bool,
    /// The save under way leaves out an Exif that cannot be read and did not ask first
    /// ([`Paint::saved`]).
    exif_unread: bool,
    /// A JPEG XL save's encode while its worker runs.
    encoding: Option<files::Encoding>,
    /// What a JPEG XL's worker encodes with; tests put their own in.
    encoder: files::Encoder,
    /// What an effect's or a resize's worker runs; tests put their own in.
    effect_run: effects::Run,
    /// Effects working on their worker.
    fx: effects::Effects,
    waker: Option<Waker>,
    /// JPEG quality, from Save As.
    quality: u8,
    zoom: mapping::Zoom,
    /// Device px per logical px of the main window's canvas.
    scale: i32,
    /// The output's fractional scale the picture lays out at and shows in the window's layer.
    fraction: Option<f64>,
    /// The picture view shown in the layer, logical px, as the last draw left it clear.
    layer_at: Option<Rect>,
    /// Counts what may have changed the layer's picture: each event but a hover over the main
    /// window, and each change to the text being composed.
    touched: u64,
    /// The pointer's last position on the main window, finer than its events'.
    fine: repriseapp::FinePoint,
    /// The zoom the magnifier picks.
    magnify: i32,
    grid: bool,
    status_bar: bool,
    hscroll: PageScroll,
    vscroll: PageScroll,
    bar: Bar,
    /// The button held down on the picture and the picture pixel it last reached.
    held: Option<(u32, (i32, i32))>,
    /// The pointer over the picture, in picture pixels.
    hover: Option<(i32, i32)>,
    /// A drag on one of the picture's sizing handles.
    sizing: Option<sizehandles::Drag>,
    clicks: DoubleClick<()>,
    /// Presses on the colour box's wells, by well and button.
    well_clicks: DoubleClick<(usize, u32)>,
    /// The last press inside an open drawer, by button. A press pairing with it into a double
    /// click is swallowed: the drawer it was meant for has closed.
    drawer_clicks: DoubleClick<u32>,
    /// The colour box's wells, which Edit Colors can change.
    wells: Vec<reprisekit::theme::Color>,
    /// The config file that takes the desktop background.
    config: PathBuf,
    /// The largest screen's logical size, once known.
    screen: Option<(i32, i32)>,
    /// The main window's client size at its last event, for a key the Fonts bar passes on: `Ctx`
    /// holds the bar's own size then.
    main_size: (i32, i32),
    /// The Color dialog's custom colours.
    custom: state::Custom,
    /// Where the custom colours are kept; `None` keeps them for this run only.
    state_path: Option<PathBuf>,
    /// The custom colours read past the start's wait, once they land.
    custom_late: Arc<Mutex<Option<state::Custom>>>,
    /// The Color dialog changed the custom colours this run: a late read leaves them.
    custom_set: bool,
    /// Reads and writes the files Paint keeps under home, in order, off the loop.
    home: Option<reprisexdg::worker::Worker>,
    /// The loop's waker for `home`'s jobs, once the loop runs.
    home_wake: Arc<std::sync::OnceLock<Waker>>,
    /// Quit came while `home` still held a write: the windows are hidden and Paint ends on the
    /// wake that finds it written.
    closing: bool,
    /// Where `emergency` leaves an unsaved picture and the next start finds it; `None` keeps none.
    rescue_dir: Option<PathBuf>,
    /// The recovery file the picture came from, deleted once it is saved or let go.
    rescued: Option<PathBuf>,
    /// The claims on the recovery files offered and on `rescued`, so no other Paint offers them.
    claims: Vec<reprisefs::recovery::Claim>,
    /// Takes each file opened or saved.
    recent: Recent,
    /// The File menu's recent files.
    menu_files: MenuFiles,
    /// [`Paint::holds_log_off`] after the last event, read on the bus's thread.
    unsaved: Arc<Mutex<Option<String>>>,
    edit_colors: Option<(ColorDialog, colors::Target)>,
    alt_arm: AltArm,
    /// Shift is held, as the last key events had it.
    shift: bool,
    tool_hot: Option<usize>,
    tool_pressed: Option<usize>,
    keys_in: KeysIn,
    /// The tool and the swatch the keyboard is on in their boxes.
    tool_focus: usize,
    well_focus: usize,
    /// The focus marks show: the window opened from the keyboard, or a key came since.
    focus_cue: bool,
    /// The status bar's zoom slider thumb: hot under the pointer, pressed through its drag.
    zoom_thumb: Interaction,
    text: textbox::TextBox,
    fonts: Option<Form>,
    /// The user closed the Fonts toolbar: picking the Text tool leaves it closed.
    fonts_closed: bool,
    /// The press that picked the Fonts bar's Size field is down: its release selects the number,
    /// so that typing replaces it, unless a drag has selected some of it.
    size_pressed: bool,
    families: Vec<String>,
    dialog: Option<(dialogs::Kind, Form)>,
    prompt: Asks<Prompt>,
    /// File > Page Setup and Print, and the job last sent.
    printing: Printing,
    /// What runs after the Save As that a Yes on the save prompt raised.
    after_save: Option<Then>,
    /// No on the Save changes that Open asked, with `Doc::edits` then: the picture goes once a
    /// pick loads, unless it changed since.
    discarding: Option<u64>,
    about: AboutBox,
    open: Option<FileDlg>,
    /// The Open dialog that is up is Edit > Paste From: its pick floats on the picture.
    paste_from: bool,
    saveas: Option<FileDlg>,
    /// The Save As dialog that is up is Edit > Copy To, writing this selection.
    copy_to: Option<Bitmap>,
    host: Host,
    dialog_text: Rc<TextRenderer>,
    dialog_px: u32,
    forms: Theme,
    app_icon: Option<Canvas>,
    warn_icon: Option<Canvas>,
    /// The icon scale `app_icon` and `warn_icon` were fetched at.
    icons_scale: i32,
    glyphs: view::Glyphs,
    /// Shown in place of the menu bar, tool box and colour box under a look with ribbon art.
    ribbon: reprisekit::controls::ribbon::Ribbon,
    ribbon_icons: ribbon::Icons,
    ribbon_seen: Option<ribbon::RibbonInputs>,
    /// The ribbon's Color 2 is picked: a swatch and Edit colors set the second colour.
    slot2: bool,
    /// What a paste reads the clipboard's picture with.
    decoders: Decoders,
    /// The scan dialog's scanners and job while it is up.
    scan: Option<scan::Scan>,
    /// What the scan dialog runs; tests put their own in.
    scan_backend: scan::Backend,
}

impl Paint {
    fn new(path: Option<PathBuf>) -> Paint {
        let mut failed = None;
        let blank = || Doc::new(Bitmap::new(NEW_SIZE.0, NEW_SIZE.1, WHITE));
        let (doc, path, stamp) = match path {
            None => (blank(), None, None),
            Some(p) => match file::open(&p) {
                Ok((doc, stamp)) => (doc, Some(p), stamp),
                Err(e) => {
                    failed = Some((p, e));
                    (blank(), None, None)
                }
            },
        };
        let mut paint = Paint {
            doc,
            tool: Tool::Pencil,
            before_pick: Tool::Pencil,
            zip_entry: path.as_deref().and_then(zip_entry),
            zip_save: JobBox::default(),
            zip_then: None,
            profile_refused: false,
            exif_unread: false,
            encoding: None,
            encoder: file::encode,
            effect_run: effects::run,
            fx: effects::Effects::default(),
            waker: None,
            path,
            stamp,
            quality: repriseapp::saveas::DEFAULT_QUALITY,
            zoom: view::ACTUAL,
            scale: 1,
            fraction: None,
            layer_at: None,
            touched: 0,
            fine: repriseapp::FinePoint::default(),
            magnify: 4,
            grid: true,
            status_bar: true,
            hscroll: PageScroll::across(),
            vscroll: PageScroll::default(),
            bar: Bar::new(menu::menus()),
            ribbon: reprisekit::controls::ribbon::Ribbon::new(
                String::new(),
                Vec::new(),
                Vec::new(),
            ),
            ribbon_icons: ribbon::Icons::default(),
            ribbon_seen: None,
            slot2: false,
            held: None,
            hover: None,
            sizing: None,
            clicks: DoubleClick::default(),
            well_clicks: DoubleClick::default(),
            drawer_clicks: DoubleClick::default(),
            wells: art::PALETTE.iter().map(|&(c, _)| c).collect(),
            custom: [reprisekit::theme::Color::rgb(0xFF, 0xFF, 0xFF);
                reprisekit::controls::colordlg::CUSTOM],
            config: repriseconf::config_path(),
            screen: None,
            main_size: view::INITIAL_SIZE,
            state_path: None,
            custom_late: Arc::default(),
            custom_set: false,
            home: None,
            home_wake: Arc::default(),
            closing: false,
            rescue_dir: None,
            recent: Recent::at(DESKTOP, None),
            menu_files: MenuFiles::new(menu::row::RECENT),
            unsaved: Arc::default(),
            rescued: None,
            claims: Vec::new(),
            edit_colors: None,
            alt_arm: AltArm::default(),
            shift: false,
            tool_hot: None,
            tool_pressed: None,
            keys_in: KeysIn::Tools,
            tool_focus: doc::TOOLS
                .iter()
                .position(|&t| t == Tool::Pencil)
                .unwrap_or(0),
            well_focus: 0,
            focus_cue: false,
            zoom_thumb: Interaction::Idle,
            text: textbox::TextBox::default(),
            fonts: None,
            fonts_closed: false,
            size_pressed: false,
            families: Vec::new(),
            dialog: None,
            prompt: Asks::new(PROMPT),
            printing: Printing::new(&tr!("name")),
            after_save: None,
            discarding: None,
            about: AboutBox::default(),
            open: None,
            paste_from: false,
            saveas: None,
            copy_to: None,
            host: Host::default(),
            dialog_text: repriseapp::start_text(),
            dialog_px: repriseapp::start_px(),
            forms: Theme::default(),
            app_icon: None,
            warn_icon: None,
            icons_scale: 0,
            glyphs: view::Glyphs::default(),
            decoders: Decoders::default_set(),
            scan: None,
            scan_backend: scan::Backend::SANE,
        };
        if let Some((p, e)) = failed {
            paint.error(tr!(
                "open-failed",
                path = p.display().to_string(),
                error = e
            ));
        }
        paint.sync_menus();
        paint
    }

    fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("untitled"));
        tr!("window-title", name = name)
    }

    fn follow(&mut self, ctx: &Ctx) {
        self.forms = ctx.forms();
        self.screen = ctx.output_size;
        self.dialog_px = ctx.base_px();
        self.forms.fonts.size_px = self.forms.text.px(self.dialog_px);
    }

    fn prime(&mut self, ctx: &mut Ctx) {
        self.follow(ctx);
        if ctx.icon_scale_moved(&mut self.icons_scale) {
            self.app_icon = ctx.icons.get("reprise-paint", 32);
            self.warn_icon = Some(ctx.box_icon(repriseapp::WARNING_ICON));
        }
        for (b, _) in self.prompt.iter_mut() {
            if b.fields.icon.is_none() {
                b.fields.icon = self.warn_icon.clone();
            }
        }
        self.host.icons.prime(&mut ctx.icons);
        if ribbon::shown(&ctx.theme) {
            self.ribbon_icons.load(&mut ctx.icons);
            self.sync_ribbon(ctx, None);
        }
    }

    fn file_dlg(&self, win: WinId) -> Option<&FileDlg> {
        match win {
            OPEN => self.open.as_ref(),
            SAVEAS => self.saveas.as_ref(),
            _ => None,
        }
    }

    fn form_look(&self) -> Look<'_> {
        Look {
            s: 1,
            ..self.forms.paint()
        }
    }
}

impl App for Paint {
    fn title(&self) -> String {
        Paint::title(self)
    }

    fn app_id(&self) -> String {
        "reprise.paint".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.forms.text.size(view::INITIAL_SIZE)
    }

    fn start(&mut self, waker: Waker) -> Start {
        let _ = self.home_wake.set(waker.clone());
        if self.home.is_some() {
            // For a read on home that landed before the loop ran.
            waker.wake();
        }
        self.recent.start(waker.clone());
        self.waker = Some(waker);
        Start::Continue
    }

    fn children(&self) -> Vec<Child> {
        let mut kids = Vec::new();
        if self.closing {
            return kids;
        }
        if self.fonts.is_some() {
            kids.push(Child {
                id: FONTS,
                title: tr!("title-fonts"),
                size: self.forms.text.size(dialogs::FONTS_CLIENT),
                fixed: true,
                modal: false,
            });
        }
        if let Some((kind, _)) = &self.dialog {
            kids.push(Child {
                id: DIALOG,
                title: kind.title(),
                size: self.forms.text.size(kind.client()),
                fixed: true,
                modal: true,
            });
        }
        if let Some((d, _)) = &self.edit_colors {
            kids.push(d.child(COLORS, self.forms.text));
        }
        kids.extend(self.about.child(&self.forms));
        for (id, dlg) in [(OPEN, &self.open), (SAVEAS, &self.saveas)] {
            if let Some(d) = dlg {
                kids.push(Child {
                    id,
                    title: d.title().to_string(),
                    size: d.client(),
                    fixed: false,
                    modal: true,
                });
            }
        }
        kids.extend(self.printing.children());
        kids.extend(self.zip_save.child(&self.forms));
        kids.extend(self.prompt.child(&self.dialog_text, &self.forms));
        kids
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if let Event::Handoff(h) = &ev {
            self.printing.handoff(h.clone());
        }
        let hover = matches!(ev, Event::Pointer(repriseapp::PointerInput::Motion { .. }))
            && (win, self.held, self.sizing.is_some()) == (MAIN, None, false);
        if !hover {
            self.touched += 1;
        }
        self.dialog_text = ctx.text.clone();
        if win == MAIN {
            self.main_size = ctx.size;
        }
        self.prime(ctx);
        if self.closing {
            return match (win, ev) {
                (MAIN, Event::Wake) => self.quit(),
                _ => Reply::none(),
            };
        }
        // A save into a zip or a JPEG XL save writes the picture as it was, and an effect being
        // kept changes it: no window edits or saves meanwhile.
        let busy = self.zip_save.running() || self.encoding.is_some() || self.fx.applying;
        if busy && !self.zip_save.owns(win) && repriseapp::jobbox::is_input(&ev) {
            if (win, &ev) == (MAIN, &Event::CloseRequest) {
                match &mut self.encoding {
                    Some(e) => e.close = true,
                    None => self.fx.close = self.fx.applying,
                }
            }
            return Reply::none();
        }
        if win != MAIN {
            self.alt_arm.interrupt();
        }
        if win == MAIN && matches!(ev, Event::Wake) {
            self.take_custom();
        }
        let printed = win == MAIN && matches!(ev, Event::Wake) && self.printing.wake();
        let listed = win == MAIN && matches!(ev, Event::Wake) && self.recent.wake();
        let saved = match (win, &ev) {
            (MAIN, Event::Wake) => self.zip_save.wake(),
            _ => Woke::Nothing,
        };
        let encoded = match (win, &ev) {
            (MAIN, Event::Wake) => self.encode_woke(),
            _ => None,
        };
        let effected = match (win, &ev) {
            (MAIN, Event::Wake) => self.effect_woke(),
            _ => None,
        };
        let scanned = match (win, &ev) {
            (MAIN, Event::Wake) => self.scan_woke(),
            _ => None,
        };
        let reply = match win {
            _ if self.zip_save.owns(win) => self.zip_save.event(&ev, ctx),
            _ if self.printing.owns(win) => self.print_event(win, ev, ctx),
            _ if self.prompt.owns(win) => self.prompt_event(win, ev),
            DIALOG => self.dialog_event(ev, ctx),
            FONTS => self.fonts_event(ev, ctx),
            w if self.about.owns(w) => self.about.event(&ev, &self.dialog_text, &self.forms),
            COLORS => self.colors_event(ev, ctx),
            OPEN => self.open_event(ev, ctx),
            SAVEAS => self.saveas_event(ev, ctx),
            _ => self.main_event(ev, ctx),
        };
        let reply = match saved {
            Woke::Nothing => reply,
            Woke::Shown => reply.and(Reply::redraw_all()),
            Woke::Ended(ended) => reply.and(self.zip_saved(ended)),
        };
        let reply = match encoded {
            Some(landed) => reply.and(landed),
            None => reply,
        };
        let reply = match effected {
            Some(landed) => reply.and(landed),
            None => reply,
        };
        let reply = match scanned {
            Some(landed) => reply.and(landed),
            None => reply,
        };
        self.sync_menus();
        if ribbon::shown(&ctx.theme) {
            self.sync_ribbon(ctx, None);
        }
        *reprisebus::mutex::lock(&self.unsaved) = self.holds_log_off();
        Reply {
            redraw_all: reply.redraw_all || printed || listed,
            ..reply
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = ctx.text.clone();
        self.follow(ctx);
        let cs = &ctx.theme.colors;
        let px = self.forms.fonts.size_px;
        match win {
            _ if self.zip_save.owns(win) => self.zip_save.draw(c, ctx),
            _ if self.printing.owns(win) => self.printing.draw(win, c, ctx),
            _ if self.prompt.owns(win) => self.prompt.draw(c, &self.forms, &self.dialog_text),
            DIALOG | FONTS => {
                c.fill_rect(c.bounds(), cs.button_face);
                let f = match win {
                    DIALOG => self.dialog.as_ref().map(|(_, f)| f),
                    _ => self.fonts.as_ref(),
                };
                if let Some(f) = f {
                    form::draw(c, &self.dialog_text, &self.form_look(), f, true, px);
                }
            }
            COLORS => {
                if let Some((d, _)) = &self.edit_colors {
                    d.draw(c, &self.dialog_text, &self.form_look(), px);
                }
            }
            w if self.about.owns(w) => self.about.draw(c, &self.forms, &self.dialog_text),
            OPEN | SAVEAS => {
                if let Some(d) = self.file_dlg(win) {
                    let r = Rect::new(0, 0, d.client().0, d.client().1);
                    d.draw(c, &self.dialog_text, &self.form_look(), r, px);
                }
            }
            _ => {
                if ribbon::shown(&ctx.theme) {
                    self.sync_ribbon(ctx, Some(c.scale()));
                }
                let preedit = c.preedit().filter(|_| self.doc.text_box.is_some());
                if self.text.compose(preedit) {
                    self.touched += 1;
                }
                self.layer_at = self.fraction.map(|_| self.lay(ctx).view);
                self.draw_main(c, ctx)
            }
        }
    }
}

impl Extended for Paint {
    fn fonts_landed(&mut self, _ctx: &mut Ctx) {
        self.text.reload_font();
    }

    fn hidden(&self) -> bool {
        self.closing
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, _ctx: &mut Ctx) {
        if win == MAIN {
            let before = self.d();
            self.scale = scale.max(1);
            self.rescaled(before);
        }
    }

    fn follow_fraction(&mut self, win: WinId, scale: Option<f64>) {
        if win == MAIN {
            let before = self.d();
            self.fraction = scale;
            self.rescaled(before);
        }
    }

    fn pointer_at(&mut self, win: WinId, at: (f64, f64)) {
        if win == MAIN {
            self.fine.set(at);
        }
    }

    fn layer(&self, win: WinId) -> Option<Rect> {
        (win == MAIN).then_some(self.layer_at).flatten()
    }

    fn draw_layer(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if win == MAIN {
            self.draw_layer_picture(c, ctx);
        }
    }

    fn layer_key(&self, win: WinId, ctx: &Ctx) -> Option<u64> {
        (win == MAIN).then(|| self.layer_picture_key(ctx))
    }

    fn tool_window(&self, win: WinId) -> bool {
        win == FONTS
    }

    fn emergency(&mut self) {
        self.rescue();
    }

    fn cancel_pointer(&mut self, win: WinId) {
        self.touched += 1;
        match win {
            MAIN => self.let_go(),
            _ => repriseapp::reader_cancel_pointer(self, win),
        }
    }

    fn draw_failed(&mut self, error: &str) -> Reply {
        self.error(tr!("draw-failed", error = error));
        Reply::redraw_all()
    }

    fn parent(&self, win: WinId) -> Option<WinId> {
        if self.printing.owns(win) {
            return self.printing.parent(win);
        }
        Some(MAIN)
    }

    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        if win == MAIN {
            return Some(view::MIN_SIZE);
        }
        self.file_dlg(win).map(FileDlg::min_client)
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win != MAIN {
            return repriseapp::reader_popup(self, win, ctx);
        }
        if self.bar.open.is_some() {
            return Some(Box::new(&mut self.bar));
        }
        if ribbon::shown(&ctx.theme) && !self.ribbon.spots().is_empty() {
            return Some(Box::new(&mut self.ribbon));
        }
        None
    }

    fn drop_form(&mut self, win: WinId) -> Option<DropForm<'_>> {
        let px = Some(self.forms.fonts.size_px);
        let form = match win {
            DIALOG => self.dialog.as_mut().map(|(_, f)| f)?,
            FONTS => self.fonts.as_mut()?,
            _ => return self.printing.drop_form(win),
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
        self.follow(ctx);
        let (dt, fpx) = (&self.dialog_text, self.forms.fonts.size_px);
        match win {
            _ if self.zip_save.owns(win) => self.zip_save.access(tree, ctx),
            _ if self.printing.owns(win) => self.printing.access(win, tree, ctx),
            _ if self.prompt.owns(win) => self.prompt.access(tree, dt, &self.forms),
            DIALOG => {
                if let Some((_, f)) = &self.dialog {
                    oneshot::access_form(f, tree, dt, fpx);
                }
            }
            FONTS => {
                if let Some(f) = &self.fonts {
                    oneshot::access_form(f, tree, dt, fpx);
                }
            }
            COLORS => {
                if let Some((d, _)) = &self.edit_colors {
                    d.access(tree, dt, fpx);
                }
            }
            w if self.about.owns(w) => self.about.access(tree, dt, &self.forms),
            OPEN | SAVEAS => {
                if let Some(d) = self.file_dlg(win) {
                    d.access(tree, Rect::new(0, 0, d.client().0, d.client().1), dt, fpx);
                }
            }
            _ => self.access_main(tree, ctx),
        }
    }
}

const DESKTOP: &str = "reprise-paint.desktop";

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let path = args.into_iter().next().map(PathBuf::from);
    let mut paint = Paint::new(path);
    paint.forms = repriseapp::start_forms();
    paint.load_custom(state::path());
    paint.rescue_dir = reprisefs::recovery::dir("paint");
    paint.recent = Recent::new(DESKTOP);
    if let Some(p) = paint.path.clone() {
        paint.recent.record(&p);
    }
    paint.offer_recovered();
    *reprisebus::mutex::lock(&paint.unsaved) = paint.holds_log_off();
    let unsaved = paint.unsaved.clone();
    reprisebus::inhibit::on_query_end(move || reprisebus::mutex::lock(&unsaved).clone());
    repriseapp::run(Box::new(paint)).unwrap_or_else(|e| e.exit());
}

/// The zip and path inside it a save of the archive copy `path` writes into
/// ([`reprisefs::archivecopy::updatable`]), not yet agreed to.
fn zip_entry(path: &std::path::Path) -> Option<(PathBuf, PathBuf, bool)> {
    reprisefs::archivecopy::updatable(path).map(|(zip, inner)| (zip, inner, false))
}

#[cfg(test)]
mod tests;
