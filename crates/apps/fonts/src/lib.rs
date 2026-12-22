//! Font Viewer: the window round `reprisekit::controls::fontview` for one font file, opened from
//! Explorer or the desktop. Install and Remove run on a listing thread ([`install`]).

#[cfg(test)]
reprisebus::test_session!();

mod install;

use install::user_dir;
use repriseapp::asks::{Answer, Asks};
use repriseapp::listjob::Job;
use repriseapp::oneshot::MsgBox;
use repriseapp::{App, Child, Ctx, Event, Reply, WinId};
use reprisekit::access::Tree;
use reprisekit::controls::fontview::{self, Install};
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::msgbox::Fields;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use reprisekit::text::TextRenderer;
use reprisekit::text::fontfile::{self, FaceNames};
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::rc::Rc;

reprisekit::strings!("fonts");

/// How an Install, with the copy it made, or a Remove, with the installed files it took, ended.
enum Done {
    Installed(Result<PathBuf, String>),
    Removed(Result<Vec<PathBuf>, String>),
}

struct Viewer {
    path: PathBuf,
    faces: Vec<FaceNames>,
    picked: usize,
    install: Install,
    /// The picked face, which the sample is set in.
    sample: Option<TextRenderer>,
    /// Built for the state as it is; dropped when the face or Install changes.
    form: Option<Form>,
    /// The copy Install made in this window.
    added: Option<PathBuf>,
    /// The installed files Remove took in this window, which the fonts loaded at its start still
    /// list and a link's removal leaves on the disk.
    removed: Vec<PathBuf>,
    /// The box Remove asks in, with the files it names.
    asks: Asks<Vec<PathBuf>>,
    /// The box's text and theme, from the event before it.
    dialog_text: Rc<TextRenderer>,
    forms: Theme,
    job: Option<Job<Done>>,
    /// The client size last asked for, at the text size of the last event.
    asked: (i32, i32),
}

impl Viewer {
    fn new(path: PathBuf) -> Viewer {
        let faces = fontfile::faces(&path).unwrap_or_default();
        let mut v = Viewer {
            path,
            faces,
            picked: 0,
            install: Install::No,
            sample: None,
            form: None,
            added: None,
            removed: Vec::new(),
            asks: Asks::default(),
            dialog_text: repriseapp::start_text(),
            forms: Theme::default(),
            job: None,
            asked: fontview::CLIENT,
        };
        v.pick(0);
        v
    }

    fn pick(&mut self, i: usize) {
        self.picked = i;
        let Some(face) = self.faces.get(i) else {
            return;
        };
        self.sample = TextRenderer::from_file(&self.path, face.index);
        self.install = self.standing();
        self.form = None;
    }

    /// The files the picked face is installed as.
    fn files(&self) -> Vec<PathBuf> {
        let mut files = (self.faces.get(self.picked))
            .map_or_else(Vec::new, |f| install::files(f, self.added.as_ref()));
        files.retain(|f| !self.removed.contains(f));
        files
    }

    /// The person's own files the picked face is installed as, which Remove takes.
    fn own_files(&self) -> Vec<PathBuf> {
        install::mine(&self.files(), &install::user_folders())
    }

    /// Where the picked face stands, by the files on disk now.
    fn standing(&self) -> Install {
        match install::placed(&self.files(), &install::user_folders()) {
            Install::No if !self.removed.is_empty() && !self.path.exists() => Install::Removed,
            at => at,
        }
    }

    fn form(&mut self, ctx: &Ctx) -> &mut Form {
        let forms = ctx.forms();
        let paint = forms.paint();
        if self.form.as_ref().is_some_and(|f| f.units() != paint.text) {
            self.form = None;
        }
        self.form.get_or_insert_with(|| {
            let f = fontview::form(&self.faces, self.picked, &self.install);
            f.drawn_with(&paint);
            f
        })
    }

    /// Rebuild the form for a changed face or Install, keeping its focus and pointer but not its
    /// controls, which [`Form::carry`] would take back from the old form. A button turned into
    /// Remove loses the focus, so a second Enter on Install does not undo it.
    fn rebuild(&mut self) {
        let mut f = fontview::form(&self.faces, self.picked, &self.install);
        if let Some(old) = &self.form {
            let focused = old.focus().and_then(|i| old.items.get(i)).map(|i| i.id);
            if let Some(id) =
                focused.filter(|&id| id != fontview::INSTALL || !self.install.removes())
            {
                f.focus_id(id);
            }
            f.carry_pointer(old);
        }
        self.form = Some(f);
    }

    fn start_install(&mut self, ctx: &Ctx) -> Reply {
        if !self.install.installs() || self.faces.is_empty() || self.job.is_some() {
            return Reply::none();
        }
        let Some(dir) = user_dir() else {
            self.install = Install::Failed("no home folder".into());
            self.rebuild();
            return Reply::redraw();
        };
        let file = self.path.clone();
        self.job = Some(Job::spawn(Some(&ctx.wake), move || {
            Done::Installed(install::install(&file, &dir))
        }));
        self.install = Install::Running;
        self.rebuild();
        Reply::redraw()
    }

    /// Removes the person's own files of the face, asking first when that takes more than one file
    /// or other fonts with it.
    fn start_remove(&mut self, ctx: &mut Ctx) -> Reply {
        if !self.install.removes() || self.job.is_some() {
            return Reply::none();
        }
        let Some(face) = self.faces.get(self.picked) else {
            return Reply::none();
        };
        let files = self.own_files();
        let others = install::others(&files, face);
        if files.len() < 2 && others.is_empty() {
            return self.remove(files, ctx);
        }
        let fields = Fields {
            text: ask_text(&files, &others),
            icon: Some(ctx.box_icon(repriseapp::WARNING_ICON)),
            buttons: vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        let sound = repriseapp::sound::Event::Warning;
        (self.asks).ask(MsgBox::new(tr!("title"), fields).sounding(sound), files);
        Reply::redraw_all()
    }

    fn remove(&mut self, files: Vec<PathBuf>, ctx: &Ctx) -> Reply {
        let mut taken = self.files();
        let folders = install::user_folders();
        taken.retain(|f| !install::mine(std::slice::from_ref(f), &folders).is_empty());
        self.job = Some(Job::spawn(Some(&ctx.wake), move || {
            Done::Removed(install::remove(&files).map(|()| taken))
        }));
        self.install = Install::Removing;
        self.rebuild();
        Reply::redraw_all()
    }

    fn ask_event(&mut self, win: WinId, ev: &Event, ctx: &Ctx) -> Reply {
        match (self.asks).event(win, ev, &self.dialog_text, &self.forms) {
            Answer::None => Reply::none(),
            Answer::Redraw => Reply::redraw(),
            Answer::Closed(files, Some(0)) => self.remove(files, ctx),
            Answer::Closed(..) => Reply::redraw_all(),
        }
    }

    fn landed(&mut self) -> Reply {
        let Some(done) = self.job.as_ref().and_then(Job::take) else {
            return Reply::none();
        };
        self.job = None;
        self.install = match done {
            Done::Installed(Ok(at)) => {
                log::info!("installed {}", at.display());
                self.removed.retain(|f| *f != at);
                self.added = Some(at);
                Install::User
            }
            Done::Installed(Err(e)) => Install::Failed(e),
            Done::Removed(Ok(taken)) => {
                self.removed.extend(taken);
                self.standing()
            }
            Done::Removed(Err(e)) => Install::Kept(e),
        };
        self.rebuild();
        Reply::redraw()
    }

    fn answer(&mut self, ev: form::Event, ctx: &mut Ctx) -> Reply {
        match ev {
            form::Event::Cancel => Reply {
                quit: true,
                ..Default::default()
            },
            form::Event::Pressed(fontview::INSTALL) if self.install.removes() => {
                self.start_remove(ctx)
            }
            form::Event::Default | form::Event::Pressed(fontview::INSTALL) => {
                self.start_install(ctx)
            }
            form::Event::Changed(fontview::FACE) => {
                let i = self
                    .form
                    .as_ref()
                    .and_then(|f| f.combo_selected(fontview::FACE))
                    .unwrap_or(0);
                if i != self.picked && self.job.is_none() {
                    self.pick(i);
                    self.rebuild();
                }
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    fn dispatch(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        match ev {
            Event::CloseRequest => Reply {
                quit: true,
                ..Default::default()
            },
            Event::Wake => self.landed(),
            ev => {
                self.form(ctx);
                let form = self.form.as_mut().expect("built above");
                match repriseapp::keys::form_input(form, &ev, ctx) {
                    Some(out) => self.answer(out, ctx),
                    None => Reply::none(),
                }
            }
        }
    }

    fn title_of(&self) -> String {
        self.faces
            .get(self.picked)
            .map(FaceNames::title)
            .filter(|t| !t.is_empty())
            .or_else(|| {
                self.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| tr!("title"))
    }
}

/// The most files, and the most other fonts, the box Remove asks in names.
const MOST_NAMED: usize = 8;

/// What the box Remove asks in says: the files `files` go, and the fonts `others` in them.
fn ask_text(files: &[PathBuf], others: &[String]) -> String {
    let named = |all: &[String]| {
        let more = all.len().saturating_sub(MOST_NAMED);
        let mut lines: Vec<String> = all.iter().take(MOST_NAMED).cloned().collect();
        lines.extend((more > 0).then(|| tr!("remove-more", count = more)));
        lines.join("\n")
    };
    let paths: Vec<String> = files.iter().map(|f| shown_path(f)).collect();
    let mut text = tr!("remove-ask", count = files.len()) + "\n\n" + &named(&paths);
    if !others.is_empty() {
        let others = named(others);
        text += &format!(
            "\n\n{}\n{others}",
            tr!("remove-others", count = files.len())
        );
    }
    text
}

/// `path` with the home folder as `~`.
fn shown_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|h| path.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

impl App for Viewer {
    fn children(&self) -> Vec<Child> {
        let up = self.asks.child(&self.dialog_text, &self.forms);
        up.into_iter().collect()
    }

    fn title(&self) -> String {
        self.title_of()
    }

    fn app_id(&self) -> String {
        "reprise.fonts".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        self.asked
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.forms = ctx.forms();
        self.dialog_text = ctx.text.clone();
        if self.asks.owns(win) {
            return self.ask_event(win, &ev, ctx);
        }
        let mut reply = self.dispatch(ev, ctx);
        let size = ctx.forms().text.size(fontview::CLIENT);
        reply.ask_size(&mut self.asked, size);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.asks.owns(win) {
            return self.asks.draw(c, &forms, &ctx.text);
        }
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        let px = forms.fonts.size_px;
        self.form(ctx);
        let form = self.form.as_ref().expect("built above");
        fontview::draw(c, &p, &ctx.text, px, form, self.sample.as_ref());
    }
}

impl repriseapp::Extended for Viewer {
    fn fonts_landed(&mut self, _ctx: &mut Ctx) {
        if self.sample.is_none()
            && let Some(face) = self.faces.get(self.picked)
        {
            self.sample = TextRenderer::from_file(&self.path, face.index);
        }
    }

    fn fixed(&self) -> bool {
        true
    }

    fn caption(&self, win: WinId) -> repriseapp::Caption {
        match self.asks.owns(win) {
            true => repriseapp::Caption::Prompt,
            false => repriseapp::Caption::Fixed,
        }
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        if self.asks.owns(win) {
            return None;
        }
        let form = repriseapp::DropForm {
            form: self.form.as_mut()?,
            px: None,
        };
        Some(repriseapp::ReaderForm::Form(form))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if self.asks.owns(win) {
            return self.asks.access(tree, &ctx.text, &ctx.forms());
        }
        let px = ctx.forms().fonts.size_px;
        let title = self.title_of();
        let form = self.form(ctx).clone();
        if let Some(f) = fontview::access(
            tree,
            reprisekit::access::ROOT,
            &form,
            ctx.size,
            &ctx.text,
            px,
            &title,
        ) {
            tree.set_focus(f);
        }
    }
}

/// Runs the program; `args` are the command line after the program's name: the font file.
pub fn main(args: Vec<std::ffi::OsString>) {
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    let Some(path) = args.into_iter().next().map(PathBuf::from) else {
        eprintln!("usage: reprise-fonts FILE");
        std::process::exit(2);
    };
    repriseapp::run(Box::new(Viewer::new(path))).unwrap_or_else(|e| e.exit());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_no_font_shows_no_face_and_no_install() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("broken.ttf");
        std::fs::write(&path, b"not a font").unwrap();
        let v = Viewer::new(path);
        assert!(v.faces.is_empty());
        assert!(v.sample.is_none());
        assert_eq!(v.title_of(), "broken.ttf");
    }

    #[test]
    fn a_landed_install_turns_the_button_into_remove() {
        let mut v = Viewer::new(reprisekit::pins::fonts().join("tahoma.ttf"));
        v.install = Install::No;
        v.rebuild();
        v.form.as_mut().unwrap().focus_id(fontview::INSTALL);
        let button = |v: &Viewer| match &v
            .form
            .as_ref()
            .unwrap()
            .item(fontview::INSTALL)
            .unwrap()
            .control
        {
            form::Control::Button { label, enabled, .. } => (label.clone(), *enabled),
            _ => unreachable!(),
        };
        assert_eq!(button(&v), ("&Install".into(), true));
        v.install = Install::Running;
        v.rebuild();
        assert_eq!(button(&v), ("Installing...".into(), false));
        v.install = Install::User;
        v.rebuild();
        assert_eq!(button(&v), ("&Remove".into(), true));
        assert_eq!(
            v.form.as_ref().unwrap().focus(),
            None,
            "a second Enter does not remove it"
        );
    }

    fn test_ctx() -> Ctx {
        Ctx::new(
            Theme::default(),
            repriseapp::start_text(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::Waker::noop(),
        )
    }

    fn land(v: &mut Viewer) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while v.job.is_some() {
            assert!(std::time::Instant::now() < until, "the job never ended");
            std::thread::sleep(std::time::Duration::from_millis(5));
            v.landed();
        }
    }

    /// `fonts` as one collection file.
    fn collection(fonts: &[&str]) -> Vec<u8> {
        let mut out = b"ttcf\0\x01\0\0".to_vec();
        out.extend((fonts.len() as u32).to_be_bytes());
        out.resize(12 + 4 * fonts.len(), 0);
        for (i, name) in fonts.iter().enumerate() {
            let mut font = std::fs::read(reprisekit::pins::fonts().join(name)).unwrap();
            let at = out.len() as u32;
            for t in 0..usize::from(u16::from_be_bytes([font[4], font[5]])) {
                let offset = &mut font[12 + 16 * t + 8..][..4];
                let moved = u32::from_be_bytes((&*offset).try_into().unwrap()) + at;
                offset.copy_from_slice(&moved.to_be_bytes());
            }
            out[12 + 4 * i..][..4].copy_from_slice(&at.to_be_bytes());
            out.extend(font);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        out
    }

    #[test]
    fn remove_takes_the_users_copy_to_the_recycle_bin_and_leaves_every_other() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = reprisefs::trash::TempBin::at(tmp.path());
        let mut ctx = test_ctx();
        let mut v = Viewer::new(reprisekit::pins::fonts().join("tahoma.ttf"));
        assert_eq!(
            v.install,
            Install::System,
            "the test fonts are no one's own"
        );
        assert!(v.own_files().is_empty());
        let copy = install::copy_in(&v.path, &user_dir().unwrap()).unwrap();
        v.added = Some(copy.clone());
        v.install = v.standing();
        assert_eq!(v.install, Install::User);
        v.start_remove(&mut ctx);
        assert!(v.asks.is_empty(), "one file of one font goes unasked");
        land(&mut v);
        assert!(!copy.exists());
        assert!(tmp.path().join("Trash/files/tahoma.ttf").exists());
        assert!(v.path.exists(), "the system's file stays");
        assert_eq!(v.install, Install::System);
    }

    #[test]
    fn remove_names_the_files_and_the_other_fonts_and_asks_first() {
        let tmp = tempfile::tempdir().unwrap();
        let _bin = reprisefs::trash::TempBin::at(tmp.path());
        let mut ctx = test_ctx();
        let own = user_dir().unwrap().join("both");
        std::fs::create_dir_all(&own).unwrap();
        let both = own.join("both.ttc");
        std::fs::write(&both, collection(&["tahoma.ttf", "tahomabd.ttf"])).unwrap();
        let mut v = Viewer::new(both.clone());
        assert_eq!(v.faces.len(), 2);
        v.added = Some(both.clone());
        v.install = v.standing();
        v.start_remove(&mut ctx);
        let (asked, files) = v.asks.up().expect("asks");
        assert_eq!(files, std::slice::from_ref(&both));
        assert!(
            asked.fields.text.contains("both.ttc"),
            "{}",
            asked.fields.text
        );
        assert!(
            asked.fields.text.ends_with("\nTahoma Bold"),
            "{}",
            asked.fields.text
        );
        assert!(v.job.is_none() && both.exists());
        let win = v.asks.win().unwrap();
        v.event(win, Event::CloseRequest, &mut ctx);
        assert!(v.asks.is_empty() && v.job.is_none() && both.exists());

        v.start_remove(&mut ctx);
        let win = v.asks.win().unwrap();
        let enter = repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: Default::default(),
            edit: None,
        };
        v.event(win, Event::Key(enter), &mut ctx);
        land(&mut v);
        assert!(!both.exists());
        assert_eq!(v.install, Install::System);
    }

    #[test]
    fn a_long_list_of_files_ends_in_how_many_more() {
        let files: Vec<PathBuf> = (0..10).map(|i| format!("/f/{i}.ttf").into()).collect();
        let text = ask_text(&files, &[]);
        assert!(text.starts_with("Do you want to move these 10 font files"));
        assert!(text.ends_with("/f/7.ttf\nand 2 more"), "{text}");
    }

    #[test]
    fn only_a_remove_says_the_font_is_in_the_recycle_bin() {
        let tmp = tempfile::tempdir().unwrap();
        let shown = tmp.path().join("shown.ttf");
        std::fs::copy(reprisekit::pins::fonts().join("tahoma.ttf"), &shown).unwrap();
        let mut v = Viewer::new(shown.clone());
        v.faces[0].postscript = "NoSuchFaceInstalled".into();
        std::fs::remove_file(&shown).unwrap();
        assert_eq!(v.standing(), Install::No, "deleted elsewhere");
        v.removed.push(shown);
        assert_eq!(v.standing(), Install::Removed);
    }

    #[test]
    fn a_link_removed_is_no_install_any_more_though_its_font_stays() {
        let mut v = Viewer::new(reprisekit::pins::fonts().join("tahoma.ttf"));
        let files = v.files();
        assert!(!files.is_empty());
        v.removed = files;
        assert_eq!(v.standing(), Install::No);
    }
}
