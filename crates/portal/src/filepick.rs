//! The file chooser's dialog, run as our own child (`reprise-portal --file`, see `filechooser`): an
//! `Input` on stdin, the `Output` on stdout when it closes. Modal on the caller, with a message box
//! child for "not found" and "replace?".

use crate::choices;
use crate::dialog;
use crate::filechooser::{Input, Kind, Output, save_files_paths};
use repriseapp::filedlg::{Driven, Host, Resolved, Routed, save_file, taken};
use repriseapp::keys::{asks_again, chooser_armed, dialog_key};
use repriseapp::oneshot::{MsgBox, Outcome};
use repriseapp::{App, Ctx, Event, FileDrop, MAIN, PointerInput, Reply, WinId};
use reprisebus::asker::Asker;
use reprisefs::dialogops;
use reprisefs::listing::Item;
use reprisefs::mimetree::MimeTree;
use reprisefs::netshare::shown_path;
use reprisefs::ops::{check_write, is_read_only, save_why};
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::{self, CLIENT, DlgMode, Fields, FileDlg, FolderId};
use reprisekit::controls::form::{self, Arm};

use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::tr;
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MSGBOX: WinId = WinId::named("msgbox");
const EXTRA_PAD: i32 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Decision {
    Done(Vec<PathBuf>),
    Navigate(FolderId),
    /// Yes gives the paths, after this question.
    Confirm(Vec<PathBuf>, String),
    Error(String),
}

fn decide(
    kind: Kind,
    folder_mode: bool,
    host: &mut Host,
    dlg: &FileDlg,
    names: &[String],
    files: &[Vec<u8>],
) -> Decision {
    let mut paths = Vec::new();
    for n in names {
        match host.resolve_accepted(dlg, n) {
            Err(msg) => return Decision::Error(msg),
            Ok((Resolved::Folder(id, p), _)) => {
                if !folder_mode {
                    return Decision::Navigate(id);
                }
                paths.push(p);
            }
            Ok((Resolved::File(p), found)) => {
                if folder_mode {
                    let there = found == Some(true);
                    return Decision::Error(dialogops::not_a_folder_text(&p, there));
                }
                if kind == Kind::Open && found == Some(false) {
                    return Decision::Error(dialogops::not_found_text(&p));
                }
                paths.push(match kind {
                    Kind::Save => match save_file(dlg, p) {
                        Ok(p) => p,
                        Err(why) => return Decision::Error(why),
                    },
                    _ => p,
                });
            }
        }
    }
    match kind {
        Kind::SaveFiles => match paths.first().and_then(|d| save_files_paths(d, files)) {
            Some(paths) => save(paths),
            None => Decision::Error(tr!("chooser-cannot-save-here")),
        },
        Kind::Save if paths.len() > 1 => Decision::Error(tr!("chooser-one-name")),
        _ if paths.is_empty() => Decision::Error(tr!("chooser-type-name")),
        Kind::Save => save(paths),
        _ => Decision::Done(paths),
    }
}

/// Gives `paths`, which are in one folder, to be saved, after a question where a file has the first
/// name or only the permission is missing: a program can save as the administrator.
fn save(paths: Vec<PathBuf>) -> Decision {
    let Some(first) = paths.first() else {
        return Decision::Done(paths);
    };
    let (folder, there) = (first.parent().unwrap_or(first), taken(first));
    // A program can write into a file whose folder takes no new one.
    let refused = check_write(folder).err().filter(|_| !there || is_read_only(first));
    let denied = match refused {
        Some(e) if e.kind() != ErrorKind::PermissionDenied => {
            let name = first.file_name().unwrap_or_default().to_string_lossy();
            let why = save_why(first, &e);
            return Decision::Error(tr!("chooser-cannot-save", name = &*name, why = why));
        }
        no => no.map(|_| tr!("chooser-no-permission", folder = shown_path(folder))),
    };
    let asks = match (denied, there) {
        (None, false) => return Decision::Done(paths),
        (None, true) => dialogops::taken_text(first),
        (Some(no), true) => format!("{no}\n{}", dialogops::taken_text(first)),
        (Some(no), false) => format!("{no}\n{}", tr!("chooser-try-anyway")),
    };
    Decision::Confirm(paths, asks)
}

/// The files that the Files of type row picked in `dlg` shows.
fn keep(input: &Input, dlg: &FileDlg) -> impl Fn(&Item) -> bool + Clone + Send + 'static + use<> {
    let f = input.filters.get(dlg.filter()).cloned();
    let tree = MimeTree::shared();
    move |i| f.as_ref().is_none_or(|f| crate::filters::keeps(f, i, &tree))
}

struct Pick {
    input: Input,
    kind: Kind,
    dlg: FileDlg,
    host: Host,
    /// With what its Yes gives, for a question.
    msg: Option<(MsgBox, Option<Vec<PathBuf>>)>,
    out: Arc<Mutex<Output>>,
    /// The app opens the dialog when it likes, and it takes the keyboard: typing meant for
    /// another window must not pick or save a file ([`Pick::waits`]).
    arm: Arm,
}

impl Pick {
    /// Whether the dialog does not take `ev` yet. What writes in File name counts in the wait too:
    /// it picks nothing, and the Enter after text asks again.
    fn waits(&mut self, ev: &Event) -> bool {
        let writes = match ev {
            Event::Key(k) => dialog_key(k)
                .is_some_and(|k| matches!(k, form::Key::Edit(ek) if self.dlg.writes_name(&ek))),
            _ => false,
        };
        !chooser_armed(&mut self.arm, ev, Instant::now()) && !writes
    }

    fn finish(&mut self, paths: Vec<PathBuf>) -> Reply {
        let dir = match self.input.folder_mode {
            true => paths.first().map(PathBuf::as_path),
            false => paths.first().and_then(|p| p.parent()),
        };
        if let Some(dir) = dir {
            self.host.keep_folder(dir);
        }
        let choices = self
            .dlg
            .extra()
            .map(|f| choices::choice_answers(&self.input.choices, f))
            .unwrap_or_default();
        *self.out.lock().unwrap() = Output {
            paths: paths.iter().map(|p| p.as_os_str().as_bytes().to_vec()).collect(),
            filter: (!self.input.filters.is_empty()).then(|| self.dlg.filter()),
            choices,
        };
        Reply::quit()
    }

    fn message(
        &mut self,
        text: String,
        icon: &str,
        yes_no: bool,
        yes: Option<Vec<PathBuf>>,
    ) -> Reply {
        let (buttons, default) = if yes_no {
            (vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")], 1)
        } else {
            (vec![reprisekit::kit_tr!("ok")], 0)
        };
        let sound = repriseapp::sound::Event::of_box_icon(icon);
        let b = MsgBox::ask(self.input.title.clone(), text, Some(repriseapp::box_icon(&[icon])))
            .buttons(buttons, default)
            .sounding(sound)
            .armed();
        self.msg = Some((b, yes));
        Reply::redraw_all()
    }

    fn accept(&mut self, names: Vec<String>, ctx: &mut Ctx) -> Reply {
        let decision = decide(
            self.kind,
            self.input.folder_mode,
            &mut self.host,
            &self.dlg,
            &names,
            &self.input.files,
        );
        match decision {
            Decision::Done(p) => self.finish(p),
            Decision::Navigate(id) => {
                let keep = keep(&self.input, &self.dlg);
                self.host.list(&mut self.dlg, id, &mut ctx.icons, &keep);
                self.dlg.clear_file_name();
                Reply::redraw()
            }
            Decision::Confirm(paths, text) => {
                self.message(text, "dialog-warning", true, Some(paths))
            }
            Decision::Error(text) => self.message(text, "dialog-error", false, None),
        }
    }
}

/// The dialog toplevel's app id: the requesting app's, so the compositor keeps a parentless
/// dialog's geometry with that app's folder and view, else the portal's own.
fn window_app_id(requesting: &str) -> String {
    match requesting {
        "" => crate::APP_ID.into(),
        app => app.into(),
    }
}

impl App for Pick {
    fn title(&self) -> String {
        self.input.title.clone()
    }

    fn app_id(&self) -> String {
        window_app_id(&self.input.app_id)
    }

    fn initial_size(&self, _ctx: &Ctx) -> (i32, i32) {
        self.dlg.client()
    }

    fn children(&self, ctx: &Ctx) -> Vec<repriseapp::Child> {
        self.msg.iter().map(|(m, _)| m.child(MSGBOX, &ctx.text, &ctx.forms())).collect()
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if win == MSGBOX {
            let Some((m, yes)) = &mut self.msg else {
                return Reply::none();
            };
            return match m.event(&ev, &ctx.text, &ctx.forms()) {
                Outcome::None => Reply::none(),
                Outcome::Redraw => Reply::redraw(),
                Outcome::Closed(Some(0)) if yes.is_some() => {
                    let paths = yes.take().expect("checked");
                    self.msg = None;
                    self.finish(paths)
                }
                Outcome::Closed(_) => {
                    self.msg = None;
                    Reply::redraw_all()
                }
            };
        }
        if win != MAIN || self.waits(&ev) {
            return Reply::none();
        }
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        // A double click on a file names it itself.
        let on_list = match ev {
            Event::Pointer(PointerInput::Press { x, y, .. }) => {
                let (w, h) = self.dlg.client();
                let hit = self.dlg.hit(&text, forms.fonts.size_px, Rect::new(0, 0, w, h), x, y);
                matches!(hit, Some(filedlg::Hit::Shell(_)))
            }
            _ => false,
        };
        let input = &self.input;
        let keep = |dlg: &FileDlg| keep(input, dlg);
        match self.host.route(&mut self.dlg, &ev, &text, &forms, ctx, keep) {
            Routed::Names(names) => {
                self.dlg.again = !on_list && asks_again(&mut self.arm, &ev);
                if self.dlg.again { Reply::redraw() } else { self.accept(names, ctx) }
            }
            Routed::Done(Driven::Reply(r)) => *r,
            Routed::Done(_) => Reply::quit(),
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        if let Some((m, _)) = self.msg.as_ref().filter(|_| win == MSGBOX) {
            m.draw(c, &ctx.forms(), &ctx.text);
        }
    }
}

impl repriseapp::Extended for Pick {
    fn min_size(&self, win: WinId, _ctx: &Ctx) -> Option<(i32, i32)> {
        (win == MAIN).then(|| self.dlg.min_client())
    }

    fn foreign_parent(&self) -> Option<String> {
        self.input.parent.clone()
    }

    fn asked_by(&self, _win: WinId) -> Option<Asker> {
        dialog::asked_by()
    }

    fn modal(&self) -> bool {
        self.input.modal
    }

    fn holds_back(&mut self, win: WinId, ev: &Event) -> bool {
        win == MAIN && self.waits(ev)
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        (win == MAIN).then_some(FileDrop { dlg: &mut self.dlg, host: &mut self.host })
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if let Some((m, _)) = self.msg.as_ref().filter(|_| win == MSGBOX) {
            m.access(tree, &ctx.text, &ctx.forms());
        }
    }
}

/// The Files of type rows: the caller's filters, or one All Files row of the dialog's own (none in
/// folder mode). The own row is never reported back.
fn type_rows(input: &Input) -> Vec<String> {
    if input.filters.is_empty() && !input.folder_mode {
        return vec![tr!("chooser-all-files")];
    }
    input.filters.iter().map(|f| f.label.clone()).collect()
}

/// `f`'s globs as a Files of type row's pattern, `;`-separated.
fn globs(f: &crate::filters::Filter) -> String {
    let globs = f.patterns.iter().filter_map(|p| match p {
        crate::filters::Pattern::Glob(g) => Some(g.as_str()),
        _ => None,
    });
    globs.collect::<Vec<_>>().join(";")
}

fn add_choices(dlg: &mut FileDlg, cs: &[choices::Choice], text: &TextRenderer, px: u32) {
    if cs.is_empty() {
        return;
    }
    let labels = choices::Labels { x: filedlg::ROW_LABEL_X, taken: dlg.label_keys() };
    let (items, bottom) = choices::labelled_rows(
        cs,
        (filedlg::FIELD_X, filedlg::EXTRA_Y),
        (filedlg::field_w(CLIENT.0), filedlg::extra_w(CLIENT.0)),
        labels,
        text,
        px,
        reprisekit::theme::TextUnits::ONE,
    );
    dlg.set_extra(form::Form::new(items), bottom - filedlg::EXTRA_Y + EXTRA_PAD);
}

pub fn run_dialog() {
    let Some(input) = dialog::read_input::<Input>() else {
        return;
    };
    let out = Arc::new(Mutex::new(Output::default()));
    repriseapp::run(Box::new(pick(input, out.clone()))).unwrap_or_else(|e| e.exit());
    dialog::answer(&*out.lock().unwrap());
}

fn pick(input: Input, out: Arc<Mutex<Output>>) -> Pick {
    let kind = input.kind.unwrap_or(Kind::Open);
    repriseapp::filedlg::remember_as(&input.app_id);
    let mut host = Host::default();
    host.exec_icon = input.exec_icon;
    let mode = if input.folder_mode {
        DlgMode::Folder
    } else if kind == Kind::Open {
        DlgMode::Open
    } else {
        DlgMode::Save
    };
    let fields = Fields {
        title: input.title.clone(),
        accept_label: input.accept_label.clone(),
        filters: type_rows(&input),
        mode,
    };
    let forms = repriseapp::start_forms();
    host.set_forms(forms.clone());
    let mut dlg = match input.start.is_empty() {
        true => host.open_last(
            || reprisefs::places::dialog_start("DOCUMENTS", "Documents"),
            fields,
            forms.text,
        ),
        false => host.open(Path::new(OsStr::from_bytes(&input.start)), fields, forms.text),
    };
    if kind == Kind::SaveFiles {
        dlg.set_saves();
    }
    dlg.multiple = input.multiple;
    dlg.set_file_name(&input.name);
    if let Some(raw) = &input.name_raw {
        host.alias(input.name.clone(), OsStr::from_bytes(raw).to_os_string());
    }
    dlg.set_type_patterns(input.filters.iter().map(globs).collect());
    dlg.set_filter(input.filter);
    add_choices(&mut dlg, &input.choices, &repriseapp::start_text(), repriseapp::start_px());
    if !input.refused.is_empty() {
        host.tell(&input.title, input.refused.clone());
    }
    Pick { input, kind, dlg, host, msg: None, out, arm: Arm::prompt(Instant::now()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use repriseapp::{Extended, KeyInput, Mods, PointerInput};
    use reprisekit::controls::filedlg::Event as FileEvent;
    use reprisekit::theme::Theme;
    use std::os::unix::fs::PermissionsExt;

    fn tmp() -> tempfile::TempDir {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("sub")).unwrap();
        std::fs::write(t.path().join("a.txt"), "").unwrap();
        t
    }

    fn host(t: &Path) -> Host {
        let mut h = Host::default();
        h.folder = Some(h.folders.id(t));
        h
    }

    fn dlg() -> FileDlg {
        dlg_with(vec!["All Files".into()])
    }

    fn dlg_with(filters: Vec<String>) -> FileDlg {
        let fields = Fields {
            title: "Save As".into(),
            accept_label: "Save".into(),
            filters,
            mode: DlgMode::Save,
        };
        FileDlg::new(fields, Vec::new())
    }

    #[test]
    fn the_dialog_takes_the_requesting_app_s_id_when_known() {
        assert_eq!(window_app_id("org.gnome.Zenity"), "org.gnome.Zenity");
        assert_eq!(window_app_id(""), "reprise.portal");
    }

    /// What Enter in Save's File name decides in folder `t`.
    fn saves(t: &Path, dlg: &mut FileDlg) -> Decision {
        let r = Rect::new(0, 0, filedlg::CLIENT.0, filedlg::CLIENT.1);
        match dlg.key(r, form::Key::Enter, None, Default::default()) {
            FileEvent::Accept(names) => decide(Kind::Save, false, &mut host(t), dlg, &names, &[]),
            ev => panic!("expected Accept, got {ev:?}"),
        }
    }

    #[test]
    fn a_suggested_name_saves_as_one_file_in_the_folder_shown() {
        use zbus::Variant;
        let dir = tmp();
        let t = dir.path();
        for name in [r"\\nas\public\x.txt", r#""\\nas\public\x.txt""#, r#""a" "b""#, "*.txt", "~"] {
            let file =
                [t.join("sub").as_os_str().as_bytes(), b"/", name.as_bytes(), b"\0"].concat();
            for (key, value) in
                [("current_name", Variant::from(name)), ("current_file", Variant::new(file))]
            {
                let options = std::collections::HashMap::from([(key.to_string(), value)]);
                let mut d = dlg();
                d.set_file_name(&crate::filechooser::start_name(&options).0);
                let want = Decision::Done(vec![t.join(name)]);
                assert_eq!(saves(t, &mut d), want, "{key} {name}");
            }
        }
    }

    #[test]
    fn a_suggested_name_the_person_changed_is_read_as_typed_until_put_back() {
        use reprisekit::textedit::EditKey;
        let dir = tmp();
        let t = dir.path();
        let name = r#""\\nas\public\x.txt""#;
        let mut d = dlg();
        d.set_file_name(name);
        let r = Rect::new(0, 0, filedlg::CLIENT.0, filedlg::CLIENT.1);
        let key = |d: &mut FileDlg, k| d.key(r, form::Key::Edit(k), None, Default::default());
        key(&mut d, EditKey::End { select: false });
        key(&mut d, EditKey::Backspace { word: false });
        let text =
            r"smb://nas/public/x.txt is not connected. Open it in Explorer first, then try again.";
        assert_eq!(saves(t, &mut d), Decision::Error(text.into()));
        key(&mut d, EditKey::Undo);
        assert_eq!(d.file_name(), name);
        assert_eq!(saves(t, &mut d), Decision::Done(vec![t.join(name)]));
    }

    /// Saving under `name`, or opening without one, in `dir`.
    fn opened(mut host: Host, dir: &Path, name: Option<&str>) -> Pick {
        let forms = Theme::default();
        host.set_forms(forms.clone());
        let fields = Fields {
            title: "Pick".into(),
            accept_label: String::new(),
            filters: vec!["All Files".into()],
            mode: if name.is_some() { DlgMode::Save } else { DlgMode::Open },
        };
        let mut dlg = host.open(dir, fields, forms.text);
        dlg.set_file_name(name.unwrap_or_default());
        Pick {
            input: Input::default(),
            kind: if name.is_some() { Kind::Save } else { Kind::Open },
            dlg,
            host,
            msg: None,
            out: Arc::new(Mutex::new(Output::default())),
            arm: Arm::prompt(Instant::now()),
        }
    }

    fn pressed(c: char) -> KeyInput {
        let sym = match c {
            '\n' => 0xff0d,
            '\u{8}' => 0xff08,
            '↓' => 0xff54,
            '←' => 0xff51,
            '⌦' => 0xffff,
            '②' => 0xffbf,
            c => u32::from(c),
        };
        let text = (sym < 0xff00).then(|| c.to_string());
        KeyInput::pressed(sym, text.as_deref(), Mods::default())
    }

    /// Whether the dialog closed with an answer at one of `keys`, each let go at once.
    fn types(pick: &mut Pick, keys: &str, ctx: &mut Ctx) -> bool {
        keys.chars().any(|c| {
            let down = Event::Key(pressed(c));
            let quit = !pick.holds_back(MAIN, &down) && pick.event(MAIN, down, ctx).quit;
            pick.event(MAIN, Event::KeyUp(pressed(c)), ctx);
            quit
        })
    }

    fn wait_over(pick: &mut Pick) {
        pick.arm.focused(Instant::now() - form::CONSENT_ARM);
    }

    #[test]
    fn enter_saves_only_once_the_dialog_has_had_the_keyboard_for_its_wait() {
        let dir = tmp();
        let t = dir.path();
        let mut pick = opened(Host::default(), t, Some("new.txt"));
        let mut ctx = crate::dialog::test_ctx(100);
        pick.event(MAIN, Event::Focus(true), &mut ctx);
        assert!(!types(&mut pick, "\n", &mut ctx));
        wait_over(&mut pick);
        assert!(types(&mut pick, "\n", &mut ctx));
        assert_eq!(
            pick.out.lock().unwrap().paths,
            [t.join("new.txt").as_os_str().as_bytes().to_vec()]
        );

        std::fs::write(t.join("old.txt"), "").unwrap();
        pick.dlg.set_file_name("old.txt");
        assert!(!types(&mut pick, "\n", &mut ctx), "it asks before it replaces");
        pick.event(MSGBOX, Event::Focus(true), &mut ctx);
        assert!(!pick.event(MSGBOX, Event::Key(pressed('y')), &mut ctx).quit);
        pick.event(MSGBOX, Event::KeyUp(pressed('y')), &mut ctx);
        let (asked, _) = pick.msg.as_mut().expect("the question waits for its own answer");
        asked.consent_focused(Instant::now() - form::CONSENT_ARM);
        assert!(pick.event(MSGBOX, Event::Key(pressed('y')), &mut ctx).quit);
    }

    #[test]
    fn in_the_wait_text_counts_in_file_name_and_no_other_key_does() {
        let dir = tmp();
        let mut ctx = crate::dialog::test_ctx(100);
        for (keys, name, asked) in [
            ("ab c", "ab c", true),
            ("abx\u{8}c", "abc", true),
            ("a←b", "ab", true),
            ("a\nb", "ab", true),
            ("\u{8}", "new.txt", false),
            ("↓", "new.txt", false),
            ("⌦", "new.txt", false),
            ("②", "new.txt", false),
            ("\n", "new.txt", false),
        ] {
            let mut pick = opened(Host::default(), dir.path(), Some("new.txt"));
            pick.event(MAIN, Event::Focus(true), &mut ctx);
            assert!(!types(&mut pick, keys, &mut ctx), "{keys:?}");
            assert_eq!(pick.dlg.file_name(), name, "{keys:?}");
            wait_over(&mut pick);
            if asked {
                assert!(!types(&mut pick, "\n\n", &mut ctx), "{keys:?}: a second Enter waits");
                assert!(pick.dlg.again, "{keys:?}");
                wait_over(&mut pick);
            }
            assert!(types(&mut pick, "\n", &mut ctx), "{keys:?}");
        }
    }

    #[test]
    fn a_key_that_comes_early_to_the_file_list_moves_nothing_and_a_double_click_still_opens() {
        let dir = tmp();
        let mut pick = opened(Host::default(), dir.path(), None);
        let mut ctx = crate::dialog::test_ctx(100);
        let click = |pick: &mut Pick, row: usize, ctx: &mut Ctx| {
            let at = filedlg::Hit::Shell(reprisekit::controls::shellview::Hit::Entry(row));
            click_on(pick, at, ctx).into_iter().any(|ev| pick.event(MAIN, ev, ctx).quit)
        };
        pick.event(MAIN, Event::Focus(true), &mut ctx);
        wait_over(&mut pick);
        click(&mut pick, 0, &mut ctx);
        pick.event(MAIN, Event::Focus(true), &mut ctx);
        types(&mut pick, "a", &mut ctx);
        assert_eq!(pick.dlg.selected()[0].name, "sub");
        wait_over(&mut pick);
        types(&mut pick, "a", &mut ctx);
        assert_eq!(pick.dlg.selected()[0].name, "a.txt");
        assert!(!click(&mut pick, 1, &mut ctx));
        assert!(click(&mut pick, 1, &mut ctx), "it names the file itself");
    }

    fn click_on(pick: &Pick, hit: filedlg::Hit, ctx: &Ctx) -> [Event; 2] {
        let (w, h) = pick.dlg.client();
        let (r, px) = (Rect::new(0, 0, w, h), ctx.forms().fonts.size_px);
        let (x, y) = (r.y..r.y + r.height)
            .flat_map(|y| (r.x..r.x + r.width).map(move |x| (x, y)))
            .find(|&(x, y)| pick.dlg.hit(&ctx.text, px, r, x, y) == Some(hit))
            .expect("it is on the dialog");
        let (mods, button) = (Mods::default(), repriseapp::BTN_LEFT);
        [
            Event::Pointer(PointerInput::Press { x, y, button, time: 0, mods }),
            Event::Pointer(PointerInput::Release { x, y, button, mods }),
        ]
    }

    #[test]
    fn a_click_on_the_pin_of_a_share_that_is_not_connected_connects_it_and_answers_nothing() {
        repriseapp::filedlg::connect_shares_for_tests(|_, _| Err(String::new()));
        let dir = tmp();
        let file = dir.path().join("bookmarks");
        let share = reprisefs::pins::Target::Uri("smb://nas/public/Letters".into());
        reprisefs::pins::edit_at(&file, |b| b.pin(&share)).unwrap();
        let pins = reprisefs::pins::Pins::start_at(file, || {});
        pins.wait_first(reprisebus::testbus::CEILING);
        let mut host = Host::default();
        host.share_pins(pins);
        let mut pick = opened(host, dir.path(), None);
        pick.arm.focused(Instant::now() - form::CONSENT_ARM);
        let mut ctx = crate::dialog::test_ctx(100);
        let pin = pick.dlg.places().len() - 1;
        assert!(pick.dlg.places()[pin].pinned);
        for ev in click_on(&pick, filedlg::Hit::Places(pin), &ctx) {
            assert!(!pick.event(MAIN, ev, &mut ctx).quit);
        }
        assert!(pick.host.asking().is_some(), "a box says that it connects");
    }

    #[test]
    fn the_click_that_gives_the_dialog_the_keyboard_presses_cancel_once_it_has_been_up_for_its_wait()
     {
        let dir = tmp();
        let mut pick = opened(Host::default(), dir.path(), None);
        let mut ctx = crate::dialog::test_ctx(100);
        let click = click_on(&pick, filedlg::Hit::Cancel, &ctx);
        let mut deliver = |pick: &mut Pick, evs: &[Event]| {
            evs.iter()
                .any(|ev| !pick.holds_back(MAIN, ev) && pick.event(MAIN, ev.clone(), &mut ctx).quit)
        };
        let focus_click = [&[Event::Focus(true), Event::FocusClick][..], &click].concat();
        assert!(
            !deliver(&mut pick, &[&[Event::Focus(true)][..], &click].concat()),
            "a click right after the dialog took the keyboard on its own presses nothing"
        );
        pick.arm = Arm::prompt(Instant::now());
        assert!(
            !deliver(&mut pick, &focus_click),
            "a click landing on the dialog as it appears presses nothing"
        );
        pick.arm = Arm::prompt(Instant::now() - form::CONSENT_ARM);
        assert!(deliver(&mut pick, &focus_click));
    }

    #[test]
    fn the_hosts_paste_edit_menu_and_drops_wait_with_the_dialog() {
        let dir = tmp();
        let mut pick = opened(Host::default(), dir.path(), None);
        let paste = Event::Key(KeyInput {
            sym: 'v' as u32,
            utf8: None,
            mods: Mods::CTRL,
            edit: Some(reprisekit::textedit::EditKey::Paste),
        });
        let menu = Event::Pointer(PointerInput::Press {
            x: 10,
            y: 10,
            button: repriseapp::BTN_RIGHT,
            time: 0,
            mods: Mods::default(),
        });
        assert!(!pick.holds_back(MAIN, &Event::Focus(true)));
        assert!(pick.holds_back(MAIN, &paste), "Ctrl+V asks for no clipboard");
        assert!(pick.holds_back(MAIN, &menu), "a right press opens no edit menu");
        assert!(pick.holds_back(MAIN, &Event::Pasted("x".into())));
        pick.arm.focused(Instant::now() - form::CONSENT_ARM);
        assert!(!pick.holds_back(MAIN, &Event::Pasted("x".into())));
        assert!(!pick.holds_back(MAIN, &menu));
    }

    #[test]
    fn a_call_without_filters_shows_all_files() {
        assert_eq!(type_rows(&Input::default()), vec!["All Files"]);
        let folder = Input { folder_mode: true, ..Default::default() };
        assert!(type_rows(&folder).is_empty());
    }

    #[test]
    fn open_accepts_existing_files_and_refuses_missing_ones() {
        let dir = tmp();
        let t = dir.path();
        let mut h = host(t);
        assert_eq!(
            decide(Kind::Open, false, &mut h, &dlg(), &["a.txt".into()], &[]),
            Decision::Done(vec![t.join("a.txt")])
        );
        assert_eq!(
            decide(Kind::Open, false, &mut h, &dlg(), &["b.txt".into()], &[]),
            Decision::Error(format!(
                "{} was not found. Check the file name and try again.",
                t.join("b.txt").display()
            ))
        );
        assert!(matches!(
            decide(Kind::Open, false, &mut h, &dlg(), &["sub".into()], &[]),
            Decision::Navigate(_)
        ));
    }

    #[test]
    fn open_hands_a_file_it_may_not_look_at_to_the_program() {
        let dir = tmp();
        let t = dir.path();
        std::fs::create_dir_all(t.join("locked")).unwrap();
        std::fs::set_permissions(t.join("locked"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let mut h = host(t);
        assert_eq!(
            decide(Kind::Open, false, &mut h, &dlg(), &["locked/a.txt".into()], &[]),
            Decision::Done(vec![t.join("locked/a.txt")])
        );
    }

    #[test]
    fn save_asks_before_replacing() {
        let dir = tmp();
        let t = dir.path();
        let mut h = host(t);
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), &["new.txt".into()], &[]),
            Decision::Done(vec![t.join("new.txt")])
        );
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), &["a.txt".into()], &[]),
            Decision::Confirm(vec![t.join("a.txt")], dialogops::taken_text(&t.join("a.txt")))
        );
    }

    #[test]
    fn a_save_without_permission_asks_first_and_one_that_no_permission_helps_is_refused() {
        let chmod = |p: &Path, mode| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let dir = tmp();
        let t = dir.path();
        std::fs::write(t.join("fixed.txt"), "").unwrap();
        chmod(&t.join("fixed.txt"), 0o400);
        chmod(t, 0o500);
        let mut h = host(t);
        let mut decided = |kind, name: &str| {
            let files = [b"y.txt\0".to_vec(), b"z.txt\0".to_vec()];
            decide(kind, kind == Kind::SaveFiles, &mut h, &dlg(), &[name.into()], &files)
        };
        let asked = |names: &[&str], text: String| {
            Decision::Confirm(names.iter().map(|n| t.join(n)).collect(), text)
        };
        let no = format!("You do not have permission to save in {}.\n", t.display());
        let replace = |name: &str| dialogops::taken_text(&t.join(name));
        let anyway = format!("{no}Do you want to try anyway?");
        assert_eq!(decided(Kind::Save, "new.txt"), asked(&["new.txt"], anyway.clone()));
        assert_eq!(decided(Kind::SaveFiles, "."), asked(&["y.txt", "z.txt"], anyway));
        let both = no + &replace("fixed.txt");
        assert_eq!(decided(Kind::Save, "fixed.txt"), asked(&["fixed.txt"], both));
        assert_eq!(decided(Kind::Save, "a.txt"), asked(&["a.txt"], replace("a.txt")), "in place");
        chmod(t, 0o700);

        let gone = t.join("gone");
        let why = format!("Cannot save x.txt: {} no longer exists.", gone.display());
        assert_eq!(save(vec![gone.join("x.txt")]), Decision::Error(why));
    }

    #[test]
    fn save_adds_the_first_extension_of_a_filter_with_several_globs() {
        use crate::filters::{Filter, Pattern};
        let dir = tmp();
        let t = dir.path();
        let mut h = host(t);
        let page = Filter {
            label: "Web Page, complete".into(),
            patterns: vec![
                Pattern::Glob("*.[hH][tT][mM][lL]".into()),
                Pattern::Glob("*.[hH][tT][mM]".into()),
            ],
        };
        let mime =
            Filter { label: "Text".into(), patterns: vec![Pattern::Mime("text/plain".into())] };
        let mut d = dlg_with(vec![page.label.clone(), mime.label.clone()]);
        d.set_type_patterns([&page, &mime].map(globs).to_vec());
        assert_eq!(
            decide(Kind::Save, false, &mut h, &d, &["masodik".into()], &[]),
            Decision::Done(vec![t.join("masodik.html")])
        );
        d.set_filter(1);
        assert_eq!(
            decide(Kind::Save, false, &mut h, &d, &["masodik".into()], &[]),
            Decision::Done(vec![t.join("masodik")]),
            "a filter of MIME types adds none"
        );
    }

    #[test]
    fn save_refuses_a_name_longer_than_the_disk_takes_and_stays_up() {
        let dir = tmp();
        let t = dir.path();
        let mut h = host(t);
        let too_long = "é".repeat(128);
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), &[too_long], &[]),
            Decision::Error("The file name is too long. Type a shorter name.".into()),
            "128 characters are 256 bytes"
        );
        let fits = "c".repeat(255);
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), std::slice::from_ref(&fits), &[]),
            Decision::Done(vec![t.join(fits)])
        );
    }

    #[test]
    fn a_dialog_that_comes_back_says_why_over_the_name_it_kept() {
        let dir = tmp();
        let input = Input {
            kind: Some(Kind::Save),
            start: dir.path().as_os_str().as_bytes().to_vec(),
            name: "typed.pdf".into(),
            refused: "the drive is full.".into(),
            multiple: true,
            ..Default::default()
        };
        let p = pick(input, Default::default());
        assert_eq!(p.host.asking().map(|m| &*m.fields.text), Some("the drive is full."));
        assert_eq!(p.dlg.file_name(), "typed.pdf");
        assert!(p.dlg.multiple, "asked for several files");
    }

    #[test]
    fn save_takes_one_name() {
        let dir = tmp();
        let t = dir.path();
        let mut h = host(t);
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), &["new.txt".into(), "a.txt".into()], &[]),
            Decision::Error("Type one file name.".into())
        );
    }

    #[test]
    fn folder_mode_picks_the_open_or_named_folder() {
        let dir = tmp();
        let t = dir.path();
        let mut h = host(t);
        assert_eq!(
            decide(Kind::Open, true, &mut h, &dlg(), &[".".into()], &[]),
            Decision::Done(vec![t.to_path_buf()])
        );
        assert_eq!(
            decide(Kind::Open, true, &mut h, &dlg(), &["sub".into()], &[]),
            Decision::Done(vec![t.join("sub")])
        );
    }

    #[test]
    fn save_files_numbers_inside_the_picked_folder() {
        let dir = tmp();
        let t = dir.path();
        let mut h = host(t);
        let files = vec![b"a.txt\0".to_vec(), b"z.txt\0".to_vec()];
        assert_eq!(
            decide(Kind::SaveFiles, true, &mut h, &dlg(), &[".".into()], &files),
            Decision::Done(vec![t.join("a (2).txt"), t.join("z.txt")])
        );
    }

    #[test]
    fn a_save_dialog_with_long_choices_fits_its_text_under_every_interface() {
        use reprisekit::controls::filedlg::{Crumb, Folder};
        let combo = |id: &str, label: &str, options: &[&str]| choices::Choice {
            id: id.into(),
            label: label.into(),
            options: options
                .iter()
                .enumerate()
                .map(|(i, o)| (i.to_string(), o.to_string()))
                .collect(),
            initial: "0".into(),
        };
        let cs = [
            choices::Choice {
                id: "open".into(),
                label: "Open the exported picture in the image viewer when done".into(),
                options: Vec::new(),
                initial: "true".into(),
            },
            combo(
                "encoding",
                "Character encoding:",
                &[
                    "Unicode (UTF-8)",
                    "Western European (Windows-1252)",
                    "Central European (ISO-8859-2)",
                ],
            ),
            combo(
                "endings",
                "Line endings for the saved file:",
                &["Unix and macOS (LF)", "Windows (CR LF)"],
            ),
        ];
        let over = reprisekit::interfaces::overflows(|i, theme, text| {
            let base = reprisekit::interfaces::theme_for(i);
            let mut dlg = FileDlg::new(
                Fields {
                    title: "Export Image".into(),
                    accept_label: dialog::mnemonic("_Export Selected Layers"),
                    filters: vec![
                        "Images (*.png, *.jpg, *.jpeg, *.gif, *.bmp, *.webp, *.svg)".into(),
                        "All Files".into(),
                    ],
                    mode: DlgMode::Save,
                },
                repriseapp::filedlg::places(),
            );
            dlg.set_listing(Folder {
                id: 1,
                parent: Some(0),
                crumbs: vec![Crumb {
                    id: 1,
                    label: "Quarterly Reports for the Northern Region (final drafts, 2026)".into(),
                    depth: 0,
                    icon: None,
                }],
                entries: Vec::new(),
            });
            dlg.set_file_name("Quarterly report for the northern region, second draft.png");
            add_choices(&mut dlg, &cs, text, base.fonts.size_px);
            dlg.again = true;
            dlg.set_text(theme.text);
            dlg.drawn_with(&theme.paint());
            dlg.overflows(text, theme.fonts.size_px)
                .into_iter()
                .map(|(part, by)| ("Save".to_string(), part, by))
                .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }
}
