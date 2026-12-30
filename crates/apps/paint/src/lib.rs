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
mod saving;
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
use repriseapp::decode::{Decoders, HELPER_TIME_LIMIT, HelperDecoder};
use repriseapp::filedlg::Host;
use repriseapp::jobbox::{JobBox, Woke};
use repriseapp::keys::AltArm;
use repriseapp::oneshot::MsgBox;
use repriseapp::print::Printing;
use repriseapp::recent::{MenuFiles, Recent};
use repriseapp::stamp::{Seen, Stamp, Wrote};
use repriseapp::{
    App, Caption, Child, Ctx, DropForm, Event, Extended, FileDrop, MAIN, ReaderForm, Reply, Start,
    Waker, WinId,
};
use reprisefs::archivecopy::{Sum, ZipEntry};
use reprisefs::recovery::Claim;
use reprisekit::access::Tree;
use reprisekit::controls::colordlg;
use reprisekit::controls::filedlg::FileDlg;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menubar::Bar;
use reprisekit::controls::scrollview::ScrollView;
use reprisekit::controls::sizehandles;
use reprisekit::look::Paint as Look;
use reprisekit::pointer::{DoubleClick, Interaction, RowCarry};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::tr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const PROMPT: WinId = WinId::named("prompt");
const DIALOG: WinId = WinId::named("dialog");
const FONTS: WinId = WinId::named("fonts");
const OPEN: WinId = WinId::named("open");
const SAVEAS: WinId = WinId::named("saveas");
const COLORS: WinId = WinId::named("colors");

const NEW_SIZE: (i32, i32) = (480, 320);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Prompt {
    Error,
    /// Why a save wrote nothing: a quit and a log off wait until it is read.
    NotSaved,
    /// A save or an open is out; Cancel lets go of it.
    Working,
    /// Yes saves first, No goes ahead, Cancel stays.
    SaveChanges(Then),
    Overwrite(PathBuf, reprisefs::stillfile::Still),
    /// The save over the picture's own file loses something it says; Yes saves.
    Loses(reprisefs::stillfile::Still, files::Dest),
    /// Another program wrote the picture's own file, now as seen here; Yes saves over it.
    Changed(reprisefs::stillfile::Still, files::Dest, Seen),
    /// The zip holds this in place of the file the picture came out of, None for no file there;
    /// Yes saves over it.
    EntryChanged(Option<Sum>, Option<Then>),
    /// The file takes no writes; OK opens Save As on its name.
    ReadOnly(Option<Then>),
    /// The file came out of a zip; Yes writes the picture into it, No opens Save As on its name.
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
    Pick(PathBuf),
    Quit,
    Background,
    Scan,
}

/// The box the keyboard is in where the tool box and colour box show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeysIn {
    Tools,
    /// The current tool's, below the tools.
    Options,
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
    wrote: Wrote,
    /// Where the recovery file of the picture goes ([`reprisefs::recovery::beside`]).
    beside: Option<PathBuf>,
    /// The file of a zip that the picture was copied out of, and whether a Yes to updating the zip
    /// was given, after which saves update it without asking.
    zip_entry: Option<(ZipEntry, bool)>,
    /// The password-protected zip it was copied out of instead, which no save can update.
    locked_zip: Option<PathBuf>,
    /// The save into `zip_entry`'s zip, with its progress box and what runs once it lands.
    zip_save: JobBox,
    zip_then: Option<Then>,
    /// What `zip_save` writes: `zip_entry` as seen once it landed.
    zip_writes: Option<Sum>,
    /// The encoder refused the picture's color profile ([`Paint::saved`]).
    profile_refused: bool,
    /// What the save left out and did not ask about first ([`Paint::saved`]): the `$why` of the
    /// Exif ([`reprisefs::exif::Fate::missing_in`]) and the text.
    left_out: (Option<&'static str>, reprisefs::phototext::Loss),
    saving: Option<saving::Saving>,
    late: Vec<saving::Late>,
    loading: Option<files::Loading>,
    /// How long a save or an open holds the window before its box comes up. Zero looks for its end
    /// on a wake only.
    wait: std::time::Duration,
    /// Tests put their own in.
    encoder: files::Encoder,
    /// What an effect, a resize and a grown picture may take ([`effects::memory_cap`]).
    memory_cap: u64,
    /// Tests put their own in.
    effect_run: effects::Run,
    fx: effects::Effects,
    /// JPEG quality, from Save As.
    quality: u8,
    zoom: mapping::Zoom,
    /// The picture came since the last draw, which alone knows the view: it shows at Fit to Window.
    fit: bool,
    /// Ctrl+wheel rows not yet a whole notch.
    zoom_rows: RowCarry,
    /// Device px per logical px of the main window's canvas.
    scale: i32,
    /// The output's fractional scale the picture lays out at and shows in the window's layer.
    fraction: Option<f64>,
    /// The picture view shown in the layer, logical px, as the last draw left it clear.
    layer_at: Option<Rect>,
    /// Counts what may have changed the layer's picture: each event but a hover over the main
    /// window, and each change to the text being composed.
    touched: u64,
    /// Finer than the pointer events' position.
    fine: repriseapp::FinePoint,
    magnify: i32,
    kept: state::Kept,
    scroll: ScrollView,
    bar: Bar,
    /// The button held down on the picture and the picture pixel it last reached. With the text box
    /// open the drag picks its text.
    held: Option<(u32, (i32, i32))>,
    /// In picture px.
    hover: Option<(i32, i32)>,
    sizing: Option<sizehandles::Drag>,
    clicks: DoubleClick<()>,
    /// By well and button.
    well_clicks: DoubleClick<(usize, u32)>,
    /// By button. A press pairing with the last one inside an open drawer is swallowed: that drawer
    /// has closed.
    drawer_clicks: DoubleClick<u32>,
    /// The colour box's wells, which Edit Colors can change.
    wells: Vec<reprisekit::theme::Color>,
    /// The config file that takes the desktop background.
    config: PathBuf,
    /// The largest screen's logical size, once known.
    screen: Option<(i32, i32)>,
    /// The main window's client size: `Ctx` holds the Fonts bar's for a key it passes on.
    main_size: (i32, i32),
    /// The Color dialog's custom colours, as this window last read or wrote them.
    custom: state::Custom,
    /// None keeps the custom colours and `kept` for this run only.
    state_path: Option<PathBuf>,
    /// Reads and writes the files Paint keeps under home, in order, off the loop.
    home: Option<reprisexdg::worker::Worker>,
    /// Quit waits, with the windows hidden, for `home`'s writes.
    closing: bool,
    /// Where `emergency` leaves an unsaved picture; None keeps none.
    rescue_dir: Option<PathBuf>,
    /// The recovery file with the picture or an older state of it, deleted once it is saved or let
    /// go.
    rescued: Option<PathBuf>,
    /// The [`Doc::edits`] of the last picture written there, and whether that went well.
    rescued_at: Option<(u64, bool)>,
    /// The claims on the recovery files offered and on `rescued`, so no other Paint offers them.
    claims: Vec<Claim>,
    recent: Recent,
    menu_files: MenuFiles,
    /// [`Paint::holds_log_off`] after the last event, read on the bus's thread.
    unsaved: Arc<Mutex<Option<String>>>,
    /// The bus's thread read `unsaved` for a session end, which may close Paint next.
    ending: Arc<AtomicBool>,
    edit_colors: Option<(ColorDialog, colors::Target)>,
    alt_arm: AltArm,
    /// As the press of the drag on the picture or a key event since had it.
    shift: bool,
    tool_hot: Option<usize>,
    tool_pressed: Option<usize>,
    keys_in: KeysIn,
    /// The keyboard's place in the tool box.
    tool_focus: usize,
    well_focus: usize,
    /// The focus marks show: the window opened from the keyboard, or a key came since.
    focus_cue: bool,
    /// Of the status bar's zoom slider.
    zoom_thumb: Interaction,
    text: textbox::TextBox,
    fonts: Option<Form>,
    /// The user closed the Fonts toolbar: picking the Text tool leaves it closed.
    fonts_closed: bool,
    /// The press that picked the Fonts bar's Size field is down: its release selects the number
    /// unless a drag has selected some of it.
    size_pressed: bool,
    families: Vec<String>,
    dialog: Option<(dialogs::Kind, Form)>,
    prompt: Asks<Prompt>,
    printing: Printing,
    /// What runs after the Save As that a Yes on the save prompt raised.
    after_save: Option<Then>,
    /// No on the Save changes that Open asked, with `Doc::edits` then: the picture goes once a
    /// pick loads, unless it changed since.
    discarding: Option<u64>,
    about: AboutBox,
    /// Whether it is Paste From's.
    open: Option<(FileDlg, bool)>,
    /// With the selection that Edit > Copy To writes.
    saveas: Option<(FileDlg, Option<Bitmap>)>,
    host: Host,
    glyphs: view::Glyphs,
    /// Shown in place of the menu bar, tool box and colour box under a look with ribbon art.
    ribbon: reprisekit::controls::ribbon::Ribbon,
    ribbon_icons: ribbon::Icons,
    ribbon_seen: Option<ribbon::RibbonInputs>,
    /// The ribbon's Color 2 is picked: a swatch and Edit colors set the second colour.
    slot2: bool,
    /// For a pasted picture.
    decoders: Decoders,
    /// For a picture dragged out of a web page.
    confined: Arc<Decoders>,
    scan: Option<scan::Scan>,
    /// Tests put their own in.
    scan_backend: scan::Backend,
}

impl Paint {
    fn new(path: Option<PathBuf>) -> Paint {
        let mut paint = Paint {
            doc: Doc::new(Bitmap::new(NEW_SIZE.0, NEW_SIZE.1, WHITE)),
            tool: Tool::Pencil,
            before_pick: Tool::Pencil,
            zip_entry: None,
            locked_zip: None,
            zip_save: JobBox::default(),
            zip_then: None,
            zip_writes: None,
            profile_refused: false,
            left_out: Default::default(),
            saving: None,
            late: Vec::new(),
            loading: None,
            wait: saving::WAIT,
            encoder: file::encode,
            memory_cap: effects::memory_cap(),
            effect_run: effects::run,
            fx: effects::Effects::default(),
            path: None,
            stamp: None,
            wrote: Wrote::default(),
            beside: None,
            quality: repriseapp::saveas::DEFAULT_QUALITY,
            zoom: view::ACTUAL,
            fit: false,
            zoom_rows: RowCarry::default(),
            scale: 1,
            fraction: None,
            layer_at: None,
            touched: 0,
            fine: repriseapp::FinePoint::default(),
            magnify: 4,
            kept: state::Kept::default(),
            scroll: ScrollView::default(),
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
            custom: [colordlg::EMPTY; colordlg::CUSTOM],
            config: repriseconf::config_path(),
            screen: None,
            main_size: view::INITIAL_SIZE,
            state_path: None,
            home: None,
            closing: false,
            rescue_dir: None,
            recent: Recent::at(DESKTOP, None),
            menu_files: MenuFiles::new(menu::row::RECENT),
            unsaved: Arc::default(),
            ending: Arc::default(),
            rescued: None,
            rescued_at: None,
            claims: Vec::new(),
            edit_colors: None,
            alt_arm: AltArm::default(),
            shift: false,
            tool_hot: None,
            tool_pressed: None,
            keys_in: KeysIn::Tools,
            tool_focus: Tool::Pencil as usize,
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
            saveas: None,
            host: Host::default(),
            glyphs: view::Glyphs::default(),
            decoders: Decoders::default_set(),
            confined: Arc::new(Decoders::confined(|f| {
                HelperDecoder::installed(f, HELPER_TIME_LIMIT)
            })),
            scan: None,
            scan_backend: scan::Backend::SANE,
        };
        if let Some(path) = path {
            paint.open_picked(path);
        }
        paint.sync_menus();
        paint
    }

    fn prime(&mut self, ctx: &mut Ctx) {
        self.screen = ctx.output_size;
        if ribbon::shown(&ctx.theme) {
            self.ribbon_icons.load(&mut ctx.icons);
            self.sync_ribbon(ctx, None);
        }
    }

    fn file_dlg(&self, win: WinId) -> Option<&FileDlg> {
        match win {
            OPEN => self.open.as_ref().map(|(d, _)| d),
            SAVEAS => self.saveas.as_ref().map(|(d, _)| d),
            _ => None,
        }
    }

    /// Takes what the threads finished.
    fn woke(&mut self, ctx: &Ctx) -> Reply {
        let redraw_all = self.printing.wake() | self.recent.wake();
        let zipped = match self.zip_save.wake() {
            Woke::Nothing => None,
            Woke::Shown => Some(Reply::redraw_all()),
            Woke::Ended(ended) => Some(self.zip_saved(ended)),
        };
        let landed =
            [zipped, self.save_woke(), self.load_woke(ctx), self.effect_woke(), self.scan_woke()];
        landed.into_iter().flatten().fold(Reply { redraw_all, ..Reply::none() }, Reply::and)
    }
}

impl App for Paint {
    fn title(&self) -> String {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| tr!("untitled"));
        let name = match self.unsaved_now() {
            true => reprisekit::kit_tr!("unsaved-name", name = name),
            false => name,
        };
        tr!("window-title", name = name)
    }

    fn app_id(&self) -> String {
        "reprise.paint".into()
    }

    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        ctx.form_units().size(view::INITIAL_SIZE)
    }

    fn start(&mut self, _waker: Waker) -> Start {
        self.recent.start();
        Start::Continue
    }

    fn children(&self, ctx: &Ctx) -> Vec<Child> {
        let mut kids = Vec::new();
        if self.closing {
            return kids;
        }
        if self.fonts.is_some() {
            kids.push(Child::sheet(
                FONTS,
                tr!("title-fonts"),
                ctx.form_units().size(dialogs::FONTS_CLIENT),
            ));
        }
        if let Some((kind, _)) = &self.dialog {
            kids.push(Child::modal(DIALOG, kind.title(), ctx.form_units().size(kind.client())));
        }
        if let Some((d, _)) = &self.edit_colors {
            kids.push(d.child(COLORS, ctx.form_units()));
        }
        kids.extend(self.about.child(ctx));
        for id in [OPEN, SAVEAS] {
            if let Some(d) = self.file_dlg(id) {
                kids.push(Child {
                    id,
                    title: d.title().to_string(),
                    size: d.client(),
                    fixed: false,
                    // As the box of the job over it.
                    modal: id != OPEN || self.loading.is_none(),
                });
            }
        }
        kids.extend(self.printing.children(ctx));
        kids.extend(self.zip_save.child(ctx));
        let asked = self.prompt.child(ctx);
        // A modal box would keep the close box from Paint, which refuses the other input itself.
        kids.extend(asked.map(|c| Child { modal: !self.is_working(c.id), ..c }));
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
        if self.loading.is_some() && (win, &ev) == (MAIN, &Event::CloseRequest) {
            self.stop_working();
        }
        // A save writes the picture as it was, an open replaces it and a kept effect changes it: no
        // input meanwhile but to the box of the job, which is ahead of any other.
        let working = self.saving.is_some() || self.loading.is_some();
        let busy = working || self.zip_save.running() || self.fx.applying;
        let of_box = self.zip_save.owns(win) || working && self.prompt.owns(win);
        if busy && !of_box && repriseapp::jobbox::is_input(&ev) {
            if (win, &ev) == (MAIN, &Event::CloseRequest) {
                match &mut self.saving {
                    Some(save) => save.close = true,
                    None => self.fx.close = self.fx.applying,
                }
            }
            return Reply::none();
        }
        let cued = self.focus_cue;
        let mut reply = match win {
            _ if self.zip_save.owns(win) => self.zip_save.event(&ev, ctx),
            _ if self.printing.owns(win) => self.print_event(win, ev, ctx),
            _ if self.prompt.owns(win) => self.prompt_event(win, ev, ctx),
            DIALOG => self.dialog_event(ev, ctx),
            FONTS => self.fonts_event(ev, ctx),
            w if self.about.owns(w) => self.about.event(&ev, &ctx.text, &ctx.forms()),
            COLORS => self.colors_event(ev, ctx),
            OPEN => self.open_event(ev, ctx),
            SAVEAS => self.saveas_event(ev, ctx),
            MAIN if matches!(ev, Event::Wake) => self.woke(ctx),
            _ => self.main_event(ev, ctx),
        };
        self.sync_menus();
        if ribbon::shown(&ctx.theme) {
            reply.redraw |= self.sync_ribbon(ctx, None);
        }
        // The first key marks the tool and the colour that the keys are on.
        reply.redraw |= cued != self.focus_cue;
        if self.ending.swap(false, Ordering::Relaxed) {
            self.keep_for_end();
        }
        if !self.unsaved_now() {
            self.forget_rescued();
        }
        *reprisebus::mutex::lock(&self.unsaved) = self.holds_log_off();
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        match win {
            _ if self.zip_save.owns(win) => self.zip_save.draw(c, ctx),
            _ if self.printing.owns(win) => self.printing.draw(win, c, ctx),
            _ if self.prompt.owns(win) => self.prompt.draw(c, &ctx.forms(), &ctx.text),
            DIALOG | FONTS => repriseapp::draw_form_of(self, win, c, ctx),
            COLORS => {
                if let Some((d, _)) = &self.edit_colors {
                    let forms = ctx.forms();
                    d.draw(c, &ctx.text, &forms.paint(), forms.fonts.size_px);
                }
            }
            w if self.about.owns(w) => self.about.draw(c, &ctx.forms(), &ctx.text),
            _ => {
                if ribbon::shown(&ctx.theme) {
                    self.sync_ribbon(ctx, Some(c.scale()));
                }
                let preedit = c.preedit().filter(|_| self.doc.text_box.is_some());
                if self.text.compose(preedit) {
                    self.touched += 1;
                }
                if std::mem::take(&mut self.fit) {
                    self.zoom_to_fit(ctx);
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

    /// A prompt's gives the job's box input beside a file dialog that stays up under it.
    fn caption(&self, win: WinId) -> Caption {
        match win {
            FONTS => Caption::RibbonTool,
            w if self.is_working(w) => Caption::Prompt,
            _ => Caption::Window,
        }
    }

    fn follow_scale(&mut self, win: WinId, scale: i32, _ctx: &mut Ctx) {
        if win == MAIN {
            let before = self.d();
            self.scale = scale;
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

    fn min_size(&self, win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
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
        let form = match win {
            DIALOG => self.dialog.as_mut().map(|(_, f)| f)?,
            FONTS => self.fonts.as_mut()?,
            _ => return self.printing.drop_form(win),
        };
        Some(DropForm { form, px: None })
    }

    fn reader_form(&mut self, win: WinId) -> Option<ReaderForm<'_>> {
        if win == COLORS {
            let form = &mut self.edit_colors.as_mut()?.0.form;
            return Some(ReaderForm::Form(DropForm { form, px: None }));
        }
        self.drop_form(win).map(ReaderForm::Form)
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let dlg = match win {
            OPEN => &mut self.open.as_mut()?.0,
            SAVEAS => &mut self.saveas.as_mut()?.0,
            _ => return None,
        };
        Some(FileDrop { dlg, host: &mut self.host })
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        match win {
            _ if self.zip_save.owns(win) => self.zip_save.access(tree, ctx),
            _ if self.printing.owns(win) => self.printing.access(win, tree, ctx),
            _ if self.prompt.owns(win) => self.prompt.access(tree, &ctx.text, &ctx.forms()),
            DIALOG | FONTS => repriseapp::access_form_of(self, win, tree, ctx),
            COLORS => {
                if let Some((d, _)) = &self.edit_colors {
                    d.access(tree, &ctx.text, ctx.form_units().px(ctx.base_px()));
                }
            }
            w if self.about.owns(w) => self.about.access(tree, &ctx.text, &ctx.forms()),
            _ => self.access_main(tree, ctx),
        }
    }
}

const DESKTOP: &str = "reprise-paint.desktop";

pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let path = args.into_iter().next().map(PathBuf::from);
    let mut paint = Paint::new(path);
    paint.state_path = Some(state::path());
    paint.restore();
    paint.rescue_dir = reprisefs::recovery::dir("paint");
    paint.recent = Recent::new(DESKTOP);
    if let Some(p) = paint.path.clone() {
        paint.recent.record(&p);
    }
    paint.offer_recovered();
    *reprisebus::mutex::lock(&paint.unsaved) = paint.holds_log_off();
    let (unsaved, ending) = (paint.unsaved.clone(), paint.ending.clone());
    let wake = repriseapp::waker().waking();
    reprisebus::inhibit::on_query_end(move || {
        ending.store(true, Ordering::Relaxed);
        wake();
        reprisebus::mutex::lock(&unsaved).clone()
    });
    repriseapp::run(Box::new(paint)).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests;
