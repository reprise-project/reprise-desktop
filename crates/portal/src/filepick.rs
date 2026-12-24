//! The file chooser's dialog, run as our own child (`reprise-portal --file`, see `filechooser`): an
//! `Input` on stdin, the `Output` on stdout when it closes. Modal on the caller, with a message box
//! child for "not found" and "replace?".

use crate::choices;
use crate::dialog;
use crate::filechooser::{Input, Kind, Output, save_files_paths};
use repriseapp::filedlg::{Host, Resolved, Step, save_file, taken};
use repriseapp::keys::armed;
use repriseapp::oneshot::{MsgBox, Outcome};
use repriseapp::{App, Ctx, Event, FileDrop, MAIN, Reply, WinId};
use reprisefs::mimetree::MimeTree;
use reprisekit::access::Tree;
use reprisekit::controls::filedlg::{
    self, CLIENT, DlgMode, Event as FileEvent, Fields, FileDlg, FolderId,
};
use reprisekit::controls::form::{self, Arm};
use reprisekit::controls::msgbox;
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MSGBOX: WinId = WinId::named("msgbox");
const EXTRA_PAD: i32 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Decision {
    Done(Vec<PathBuf>),
    Navigate(FolderId),
    Confirm(PathBuf),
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
                if folder_mode || (kind == Kind::Open && found == Some(false)) {
                    return Decision::Error(reprisefs::dialogops::not_found_text(&p));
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
            Some(p) => Decision::Done(p),
            None => Decision::Error(tr!("chooser-cannot-save-here")),
        },
        Kind::Save if paths.len() > 1 => Decision::Error(tr!("chooser-one-name")),
        Kind::Save if paths.len() == 1 && taken(&paths[0]) => Decision::Confirm(paths[0].clone()),
        _ if paths.is_empty() => Decision::Error(tr!("chooser-type-name")),
        _ => Decision::Done(paths),
    }
}

struct Pick {
    input: Input,
    kind: Kind,
    dlg: FileDlg,
    host: Host,
    /// The renderer and the theme the message box is laid out and drawn with.
    text: Rc<TextRenderer>,
    forms: Theme,
    msg: Option<(MsgBox, Option<PathBuf>)>,
    out: Arc<Mutex<Output>>,
    /// The app opens the dialog when it likes, and it takes the keyboard: typing meant for
    /// another window must not name or save a file.
    arm: Arm,
}

impl Pick {
    fn keep_owned(&self) -> impl Fn(&reprisefs::listing::Item) -> bool + Clone + Send + 'static {
        let f = self.input.filters.get(self.dlg.filter()).cloned();
        let tree = MimeTree::shared();
        move |i: &reprisefs::listing::Item| {
            f.as_ref()
                .is_none_or(|f| crate::filters::keeps(f, i, &tree))
        }
    }

    fn list(&mut self, id: FolderId, ctx: &mut Ctx) {
        let keep = self.keep_owned();
        self.host.list(&mut self.dlg, id, &mut ctx.icons, &keep);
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
            paths: paths
                .iter()
                .map(|p| p.as_os_str().as_bytes().to_vec())
                .collect(),
            filter: (!self.input.filters.is_empty()).then(|| self.dlg.filter()),
            choices,
        };
        Reply {
            quit: true,
            ..Default::default()
        }
    }

    fn dress_box(&mut self, ctx: &Ctx) {
        self.text = ctx.text.clone();
        self.forms = ctx.forms();
    }

    fn message(
        &mut self,
        text: String,
        icon: &str,
        yes_no: bool,
        replace: Option<PathBuf>,
        ctx: &mut Ctx,
    ) -> Reply {
        let (buttons, default) = if yes_no {
            (
                vec![reprisekit::kit_tr!("yes"), reprisekit::kit_tr!("no")],
                1,
            )
        } else {
            (vec![reprisekit::kit_tr!("ok")], 0)
        };
        let fields = msgbox::Fields {
            text,
            icon: Some(ctx.box_icon(&[icon])),
            buttons,
            default,
            max_w: repriseapp::dialog_max_w(),
            ..Default::default()
        };
        self.dress_box(ctx);
        let sound = repriseapp::sound::Event::of_box_icon(icon);
        self.msg = Some((
            MsgBox::new(self.input.title.clone(), fields)
                .sounding(sound)
                .armed(),
            replace,
        ));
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
                self.list(id, ctx);
                self.dlg.clear_file_name();
                Reply::redraw()
            }
            Decision::Confirm(p) => {
                let text = tr!("chooser-replace", path = p.display().to_string());
                self.message(text, "dialog-warning", true, Some(p), ctx)
            }
            Decision::Error(text) => self.message(text, "dialog-error", false, None, ctx),
        }
    }

    fn client(&self) -> Rect {
        let (w, h) = self.dlg.client();
        Rect::new(0, 0, w, h)
    }
}

/// The dialog toplevel's app id: the requesting app's, so the compositor keeps a parentless
/// dialog's geometry with that app's folder and view, else the portal's own.
fn window_app_id(requesting: &str) -> String {
    match requesting {
        "" => "reprise.portal".into(),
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

    fn initial_size(&self) -> (i32, i32) {
        self.dlg.client()
    }

    fn children(&self) -> Vec<repriseapp::Child> {
        self.msg
            .iter()
            .map(|(m, _)| m.child(MSGBOX, &self.text, &self.forms))
            .collect()
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dress_box(ctx);
        if win == MSGBOX {
            let Some((m, replace)) = &mut self.msg else {
                return Reply::none();
            };
            return match m.event(&ev, &self.text, &self.forms) {
                Outcome::None => Reply::none(),
                Outcome::Redraw => Reply::redraw(),
                Outcome::Closed(Some(0)) if replace.is_some() => {
                    let p = replace.clone().expect("checked");
                    self.msg = None;
                    self.finish(vec![p])
                }
                Outcome::Closed(_) => {
                    self.msg = None;
                    Reply::redraw_all()
                }
            };
        }
        if win != MAIN || !armed(&mut self.arm, &ev, Instant::now()) {
            return Reply::none();
        }
        let keep = self.keep_owned();
        self.host
            .ensure_listed(&mut self.dlg, &mut ctx.icons, &keep);
        let step = self.host.event(
            &mut self.dlg,
            &ev,
            &ctx.text,
            &ctx.forms(),
            ctx.size,
            &ctx.theme.metrics,
        );
        self.host.follow_view(&mut self.dlg, &mut ctx.icons);
        let reply = match step {
            Step::Closed | Step::Out(FileEvent::Cancel) => Reply {
                quit: true,
                ..Default::default()
            },
            Step::Redraw => Reply::redraw(),
            Step::Resize => Reply::resize(),
            Step::Refit => Reply::refit(),
            Step::None => Reply::none(),
            Step::Out(FileEvent::NeedListing(id)) => {
                self.list(id, ctx);
                Reply::redraw()
            }
            Step::Out(FileEvent::FilterChanged(_)) => {
                if let Some(id) = self.host.folder {
                    self.list(id, ctx);
                }
                Reply::redraw()
            }
            Step::Out(FileEvent::Accept(names)) => self.accept(names, ctx),
            Step::Out(FileEvent::Search { serial, text }) => {
                let keep = self.keep_owned();
                let scale = ctx.icons.scale();
                self.host.search(&mut self.dlg, serial, &text, scale, keep);
                Reply::redraw()
            }
            Step::Out(_) => Reply::redraw(),
        };
        // A completion that landed during the event moved Files of type.
        if !reply.quit
            && self.host.type_moved(&self.dlg)
            && let Some(id) = self.host.folder
        {
            self.list(id, ctx);
        }
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dress_box(ctx);
        if win == MSGBOX {
            if let Some((m, _)) = &self.msg {
                m.draw(c, &self.forms, &self.text);
            }
            return;
        }
        let r = self.client();
        let forms = ctx.forms();
        self.dlg.draw(
            c,
            &ctx.text,
            &Paint {
                s: 1,
                ..forms.paint()
            },
            r,
            forms.fonts.size_px,
        );
    }
}

impl repriseapp::Extended for Pick {
    fn min_size(&self, win: WinId) -> Option<(i32, i32)> {
        (win == MAIN).then(|| self.dlg.min_client())
    }

    fn foreign_parent(&self) -> Option<String> {
        self.input.parent.clone()
    }

    fn modal(&self) -> bool {
        self.input.modal
    }

    fn holds_back(&mut self, win: WinId, ev: &Event) -> bool {
        win == MAIN && !armed(&mut self.arm, ev, Instant::now())
    }

    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        (win == MAIN).then_some(FileDrop {
            dlg: &mut self.dlg,
            host: &mut self.host,
        })
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        if win == MSGBOX {
            if let Some((m, _)) = &self.msg {
                m.access(tree, &self.text, &ctx.forms());
            }
            return;
        }
        let r = self.client();
        self.dlg
            .access(tree, r, &ctx.text, ctx.forms().fonts.size_px);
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

/// The caller's `choices` as rows under Files of type, laid out for text at `px`, 100%.
fn add_choices(dlg: &mut FileDlg, cs: &[choices::Choice], text: &TextRenderer, px: u32) {
    if cs.is_empty() {
        return;
    }
    let labels = choices::Labels::Column {
        x: filedlg::ROW_LABEL_X,
        taken: dlg.label_keys(),
    };
    let (items, bottom) = choices::labelled_rows(
        cs,
        (filedlg::FIELD_X, filedlg::EXTRA_Y),
        (filedlg::field_w(CLIENT.0), filedlg::extra_w(CLIENT.0)),
        labels,
        text,
        px,
        reprisekit::theme::TextUnits::ONE,
    );
    dlg.set_extra(
        form::Form::new(items),
        bottom - filedlg::EXTRA_Y + EXTRA_PAD,
    );
}

pub fn run_dialog() {
    let Some(input) = dialog::read_input::<Input>() else {
        return;
    };
    let kind = input.kind.unwrap_or(Kind::Open);
    let text = repriseapp::start_text();
    repriseapp::filedlg::remember_as(&input.app_id);
    let mut host = Host::default();
    host.exec_icon = input.exec_icon;
    host.icons.prime(&mut dialog::icons());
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
        multiple: input.multiple,
    };
    let forms = dialog::start_forms();
    host.set_forms(forms.clone());
    let mut dlg = match input.start.is_empty() {
        true => host.open_last(
            || reprisefs::places::dialog_start("DOCUMENTS", "Documents"),
            fields,
            forms.text,
        ),
        false => host.open(
            Path::new(OsStr::from_bytes(&input.start)),
            fields,
            forms.text,
        ),
    };
    if kind == Kind::SaveFiles {
        dlg.set_saves();
    }
    dlg.set_file_name(&input.name);
    if let Some(raw) = &input.name_raw {
        host.alias(input.name.clone(), OsStr::from_bytes(raw).to_os_string());
    }
    dlg.set_type_patterns(input.filters.iter().map(globs).collect());
    dlg.set_filter(input.filter);
    add_choices(&mut dlg, &input.choices, &text, repriseapp::start_px());
    let out = Arc::new(Mutex::new(Output::default()));
    repriseapp::run(Box::new(Pick {
        input,
        kind,
        dlg,
        host,
        text,
        forms: dialog::start_forms(),
        msg: None,
        out: out.clone(),
        arm: Arm::prompt(Instant::now()),
    }))
    .unwrap_or_else(|e| e.exit());
    let out = out.lock().unwrap().clone();
    match toml::to_string(&out) {
        Ok(s) => print!("{s}"),
        Err(e) => log::warn!("file answer: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn tmp(tag: &str) -> PathBuf {
        let t = std::env::temp_dir().join(format!("reprise-filepick-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(t.join("sub")).unwrap();
        std::fs::write(t.join("a.txt"), "").unwrap();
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
            multiple: false,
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
        let t = tmp("one-name");
        for name in [
            r"\\nas\public\x.txt",
            r#""\\nas\public\x.txt""#,
            r#""a" "b""#,
            "*.txt",
            "~",
        ] {
            let file = [
                t.join("sub").as_os_str().as_bytes(),
                b"/",
                name.as_bytes(),
                b"\0",
            ]
            .concat();
            for (key, value) in [
                ("current_name", Variant::from(name)),
                ("current_file", Variant::new(file)),
            ] {
                let options = std::collections::HashMap::from([(key.to_string(), value)]);
                let mut d = dlg();
                d.set_file_name(&crate::filechooser::start_name(&options).0);
                let want = Decision::Done(vec![t.join(name)]);
                assert_eq!(saves(&t, &mut d), want, "{key} {name}");
            }
        }
    }

    #[test]
    fn a_suggested_name_the_person_changed_is_read_as_typed_until_put_back() {
        use reprisekit::textedit::EditKey;
        let t = tmp("edited-name");
        let name = r#""\\nas\public\x.txt""#;
        let mut d = dlg();
        d.set_file_name(name);
        let r = Rect::new(0, 0, filedlg::CLIENT.0, filedlg::CLIENT.1);
        let key = |d: &mut FileDlg, k| d.key(r, form::Key::Edit(k), None, Default::default());
        key(&mut d, EditKey::End { select: false });
        key(&mut d, EditKey::Backspace { word: false });
        let text =
            r"smb://nas/public/x.txt is not connected. Open it in Explorer first, then try again.";
        assert_eq!(saves(&t, &mut d), Decision::Error(text.into()));
        key(&mut d, EditKey::Undo);
        assert_eq!(d.file_name(), name);
        assert_eq!(saves(&t, &mut d), Decision::Done(vec![t.join(name)]));
    }

    #[test]
    fn enter_saves_only_once_the_dialog_has_had_the_keyboard_for_its_wait() {
        use repriseapp::{KeyInput, Mods};
        const RETURN: u32 = 0xff0d;
        let key = || KeyInput {
            sym: RETURN,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        };
        let t = tmp("armed");
        let forms = Theme::default();
        let mut host = Host::default();
        host.set_forms(forms.clone());
        let fields = Fields {
            title: "Save".into(),
            accept_label: String::new(),
            filters: vec!["All Files".into()],
            mode: DlgMode::Save,
            multiple: false,
        };
        let mut dlg = host.open(&t, fields, forms.text);
        dlg.set_file_name("new.txt");
        let input = Input {
            kind: Some(Kind::Save),
            ..Default::default()
        };
        let mut pick = Pick {
            input,
            kind: Kind::Save,
            dlg,
            host,
            text: TextRenderer::load(&forms.fonts).into(),
            forms,
            msg: None,
            out: Arc::new(Mutex::new(Output::default())),
            arm: Arm::prompt(Instant::now()),
        };
        let mut ctx = crate::dialog::test_ctx(100);
        pick.event(MAIN, Event::Focus(true), &mut ctx);
        let early = pick.event(MAIN, Event::Key(key()), &mut ctx);
        assert!(
            !early.quit,
            "Enter right after the dialog maps saves nothing"
        );
        assert!(pick.out.lock().unwrap().paths.is_empty());
        pick.event(MAIN, Event::KeyUp(key()), &mut ctx);
        pick.arm.focused(Instant::now() - form::CONSENT_ARM);
        let armed = pick.event(MAIN, Event::Key(key()), &mut ctx);
        assert!(armed.quit);
        assert_eq!(
            pick.out.lock().unwrap().paths,
            [t.join("new.txt").as_os_str().as_bytes().to_vec()]
        );
    }

    #[test]
    fn the_replace_box_takes_the_running_interfaces_font_and_follows_a_change_of_it() {
        use reprisekit::icontheme::{IconCache, IconTheme};
        let t = tmp("replace-font");
        let glass = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
        let mut ctx = repriseapp::Ctx::new(
            glass.clone(),
            TextRenderer::load(&glass.fonts).into(),
            IconCache::new(IconTheme::load("hicolor", &[])),
            repriseapp::Waker::noop(),
        );
        let forms = Theme::default();
        let mut pick = Pick {
            input: Input::default(),
            kind: Kind::Save,
            dlg: dlg(),
            host: host(&t),
            text: TextRenderer::load(&forms.fonts).into(),
            forms,
            msg: None,
            out: Arc::new(Mutex::new(Output::default())),
            arm: Arm::prompt(Instant::now()),
        };
        pick.accept(vec!["a.txt".into()], &mut ctx);
        assert!(matches!(&pick.msg, Some((_, Some(p))) if *p == t.join("a.txt")));
        assert!(Rc::ptr_eq(&pick.text, &ctx.text));
        assert_eq!(pick.forms.fonts, ctx.forms().fonts);
        ctx.theme = Theme::default();
        ctx.text = TextRenderer::load(&ctx.theme.fonts).into();
        let (w, h) = pick.children()[0].size;
        pick.draw(MSGBOX, &mut Canvas::new(w as u32, h as u32), &ctx);
        assert!(Rc::ptr_eq(&pick.text, &ctx.text));
        assert_eq!(pick.forms.fonts, ctx.forms().fonts);
        ctx.theme = glass.clone();
        ctx.text = TextRenderer::load(&glass.fonts).into();
        pick.event(MSGBOX, Event::Tick, &mut ctx);
        assert!(Rc::ptr_eq(&pick.text, &ctx.text));
        assert_eq!(pick.forms.fonts, ctx.forms().fonts);
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn the_click_that_gives_the_dialog_the_keyboard_presses_cancel_once_it_has_been_up_for_its_wait()
     {
        use repriseapp::{Extended, Mods, PointerInput};
        let forms = Theme::default();
        let mut host = Host::default();
        host.set_forms(forms.clone());
        let fields = Fields {
            title: "Open".into(),
            accept_label: String::new(),
            filters: vec!["All Files".into()],
            mode: DlgMode::Open,
            multiple: false,
        };
        let dlg = host.open(&tmp("click"), fields, forms.text);
        let mut pick = Pick {
            input: Input::default(),
            kind: Kind::Open,
            dlg,
            host,
            text: TextRenderer::load(&forms.fonts).into(),
            forms,
            msg: None,
            out: Arc::new(Mutex::new(Output::default())),
            arm: Arm::prompt(Instant::now()),
        };
        let mut ctx = crate::dialog::test_ctx(100);
        let (r, px) = (pick.client(), ctx.forms().fonts.size_px);
        let (x, y) = (r.y..r.y + r.height)
            .flat_map(|y| (r.x..r.x + r.width).map(move |x| (x, y)))
            .find(|&(x, y)| pick.dlg.hit(&ctx.text, px, r, x, y) == Some(filedlg::Hit::Cancel))
            .expect("Cancel is on the dialog");
        let mods = Mods::default();
        let left = repriseapp::BTN_LEFT;
        let click = [
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: left,
                time: 0,
                mods,
            }),
            Event::Pointer(PointerInput::Release {
                x,
                y,
                button: left,
                mods,
            }),
        ];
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
        use repriseapp::{Extended, KeyInput, Mods, PointerInput};
        let forms = Theme::default();
        let mut host = Host::default();
        host.set_forms(forms.clone());
        let fields = Fields {
            title: "Open".into(),
            accept_label: String::new(),
            filters: vec!["All Files".into()],
            mode: DlgMode::Open,
            multiple: false,
        };
        let dlg = host.open(&tmp("held"), fields, forms.text);
        let mut pick = Pick {
            input: Input::default(),
            kind: Kind::Open,
            dlg,
            host,
            text: TextRenderer::load(&forms.fonts).into(),
            forms,
            msg: None,
            out: Arc::new(Mutex::new(Output::default())),
            arm: Arm::prompt(Instant::now()),
        };
        let paste = Event::Key(KeyInput {
            sym: 'v' as u32,
            utf8: None,
            mods: Mods {
                ctrl: true,
                ..Default::default()
            },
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
        assert!(
            pick.holds_back(MAIN, &paste),
            "Ctrl+V asks for no clipboard"
        );
        assert!(
            pick.holds_back(MAIN, &menu),
            "a right press opens no edit menu"
        );
        assert!(pick.holds_back(MAIN, &Event::Pasted("x".into())));
        pick.arm.focused(Instant::now() - form::CONSENT_ARM);
        assert!(!pick.holds_back(MAIN, &Event::Pasted("x".into())));
        assert!(!pick.holds_back(MAIN, &menu));
    }

    #[test]
    fn a_call_without_filters_shows_all_files() {
        assert_eq!(type_rows(&Input::default()), vec!["All Files"]);
        let folder = Input {
            folder_mode: true,
            ..Default::default()
        };
        assert!(type_rows(&folder).is_empty());
    }

    #[test]
    fn open_accepts_existing_files_and_refuses_missing_ones() {
        let t = tmp("open");
        let mut h = host(&t);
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
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn open_hands_a_file_it_may_not_look_at_to_the_program() {
        use std::os::unix::fs::PermissionsExt;
        /// Opens the folder up again and removes the tree, also when an assert fails.
        struct Unlock(std::path::PathBuf);
        impl Drop for Unlock {
            fn drop(&mut self) {
                let open = std::fs::Permissions::from_mode(0o700);
                std::fs::set_permissions(self.0.join("locked"), open).ok();
                std::fs::remove_dir_all(&self.0).ok();
            }
        }
        let t = tmp("open-locked");
        let _unlock = Unlock(t.clone());
        std::fs::create_dir_all(t.join("locked")).unwrap();
        std::fs::set_permissions(t.join("locked"), std::fs::Permissions::from_mode(0o600)).unwrap();
        // Root looks into any folder, so there is nothing to check.
        if t.join("locked/a.txt").try_exists().is_ok() {
            return;
        }
        let mut h = host(&t);
        assert_eq!(
            decide(
                Kind::Open,
                false,
                &mut h,
                &dlg(),
                &["locked/a.txt".into()],
                &[]
            ),
            Decision::Done(vec![t.join("locked/a.txt")])
        );
    }

    #[test]
    fn save_asks_before_replacing() {
        let t = tmp("save");
        let mut h = host(&t);
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), &["new.txt".into()], &[]),
            Decision::Done(vec![t.join("new.txt")])
        );
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), &["a.txt".into()], &[]),
            Decision::Confirm(t.join("a.txt"))
        );
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn save_adds_the_first_extension_of_a_filter_with_several_globs() {
        use crate::filters::{Filter, Pattern};
        let t = tmp("save-ext");
        let mut h = host(&t);
        let page = Filter {
            label: "Web Page, complete".into(),
            patterns: vec![
                Pattern::Glob("*.[hH][tT][mM][lL]".into()),
                Pattern::Glob("*.[hH][tT][mM]".into()),
            ],
        };
        let mime = Filter {
            label: "Text".into(),
            patterns: vec![Pattern::Mime("text/plain".into())],
        };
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
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn save_refuses_a_name_longer_than_the_disk_takes_and_stays_up() {
        let t = tmp("save-long");
        let mut h = host(&t);
        let too_long = "é".repeat(128);
        assert_eq!(
            decide(Kind::Save, false, &mut h, &dlg(), &[too_long], &[]),
            Decision::Error("The file name is too long. Type a shorter name.".into()),
            "128 characters are 256 bytes"
        );
        let fits = "c".repeat(255);
        assert_eq!(
            decide(
                Kind::Save,
                false,
                &mut h,
                &dlg(),
                std::slice::from_ref(&fits),
                &[]
            ),
            Decision::Done(vec![t.join(fits)])
        );
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn save_takes_one_name() {
        let t = tmp("save-one");
        let mut h = host(&t);
        assert_eq!(
            decide(
                Kind::Save,
                false,
                &mut h,
                &dlg(),
                &["new.txt".into(), "a.txt".into()],
                &[]
            ),
            Decision::Error("Type one file name.".into())
        );
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn folder_mode_picks_the_open_or_named_folder() {
        let t = tmp("folder");
        let mut h = host(&t);
        assert_eq!(
            decide(Kind::Open, true, &mut h, &dlg(), &[".".into()], &[]),
            Decision::Done(vec![t.clone()])
        );
        assert_eq!(
            decide(Kind::Open, true, &mut h, &dlg(), &["sub".into()], &[]),
            Decision::Done(vec![t.join("sub")])
        );
        std::fs::remove_dir_all(&t).ok();
    }

    #[test]
    fn save_files_numbers_inside_the_picked_folder() {
        let t = tmp("files");
        let mut h = host(&t);
        let files = vec![b"a.txt\0".to_vec(), b"z.txt\0".to_vec()];
        assert_eq!(
            decide(Kind::SaveFiles, true, &mut h, &dlg(), &[".".into()], &files),
            Decision::Done(vec![t.join("a (2).txt"), t.join("z.txt")])
        );
        std::fs::remove_dir_all(&t).ok();
    }

    /// A Save dialog with a long folder name, filter labels, accept label and default name, and
    /// choices with long labels and options.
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
                    multiple: false,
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
