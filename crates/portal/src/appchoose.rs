//! The AppChooser's dialog (`reprise-portal --appchoose`): the Open With
//! chooser over the caller's programs, owned by and modal to the caller's
//! window. The first stdin document is the `Input`; each later one is an
//! `Update` that refills the list while it is up. The answer goes to
//! stdout as TOML.

use crate::appchooser::{Input, Output, Update};
use crate::dialog;
use repriseapp::keys::armed;
use repriseapp::openwith::ChooserInput;
use repriseapp::{App, Ctx, Event, Reply, Waker, WinId};
use reprisefs::apps::{AppEntry, DesktopId};
use reprisekit::access::Tree;
use reprisekit::controls::form::Arm;
use reprisekit::controls::grouplist;
use reprisekit::controls::openwith::{self, Check, OpenWith, Program};
use reprisekit::icontheme::IconCache;
use reprisekit::look::Paint;
use reprisekit::raster::Canvas;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The caller's ids as chooser rows: those whose desktop entry opens
/// `content_type` or is its `default` (a desktop-file id) are recommended,
/// the rest follow; each group by name. An id matches an entry with or
/// without its `.desktop`; one with no entry is listed by its id. A
/// `NoDisplay` entry with a shown twin among the choices gets no row
/// ([`reprisefs::apps::listed_as`]). Without a type every choice is recommended.
pub fn group(
    choices: &[String],
    apps: &[AppEntry],
    content_type: Option<&str>,
    default: Option<&DesktopId>,
) -> (Vec<Program>, Vec<Program>) {
    let opens: Vec<usize> = content_type
        .map(|m| reprisefs::apps::declares(apps, m))
        .unwrap_or_default();
    let default = listed_id(choices, apps, default);
    let picks = picks(choices, apps);
    let (mut rec, mut oth) = (Vec::new(), Vec::new());
    let ats: Vec<(&String, Option<DesktopId>, Option<usize>)> = (choices.iter())
        .map(|id| (id, DesktopId::named(id), entry_of(apps, id)))
        .filter(|&(_, _, at)| at.is_none_or(|i| listed_as(apps, &picks, i) == i))
        .collect();
    let listed: Vec<usize> = ats.iter().filter_map(|&(_, _, at)| at).collect();
    let mut names = reprisefs::apps::shown_names(apps, &listed).into_iter();
    for (id, full, at) in ats {
        let p = match at {
            Some(i) => Program {
                id: id.clone(),
                name: names.next().unwrap_or_default(),
                icon: apps[i].icon.clone(),
                tell: apps[i].id.stem().into(),
            },
            None => Program {
                id: id.clone(),
                name: id.clone(),
                icon: None,
                tell: id.clone(),
            },
        };
        let recommended = content_type.is_none()
            || at.is_some_and(|i| opens.contains(&i))
            || default.as_ref().is_some_and(|d| Some(d) == full.as_ref());
        if recommended {
            rec.push(p)
        } else {
            oth.push(p)
        }
    }
    rec.sort_by_key(|p| p.name.to_lowercase());
    oth.sort_by_key(|p| p.name.to_lowercase());
    (rec, oth)
}

/// The index in `apps` of choice `id`'s entry.
fn entry_of(apps: &[AppEntry], id: &str) -> Option<usize> {
    let full = DesktopId::named(id)?;
    apps.iter().position(|a| a.id == full)
}

/// [`reprisefs::apps::listed_as`] among the caller's choices: GIO's programs for the type, which
/// leave out those a mime-apps list removes.
fn listed_as(apps: &[AppEntry], picks: &[usize], i: usize) -> usize {
    reprisefs::apps::listed_as(apps, picks, i, &|_| false)
}

fn picks(choices: &[String], apps: &[AppEntry]) -> Vec<usize> {
    choices.iter().filter_map(|id| entry_of(apps, id)).collect()
}

/// The id the chooser lists `id` under: a `NoDisplay` entry's shown twin among `choices`
/// ([`reprisefs::apps::listed_as`]), else `id`.
fn listed_id(choices: &[String], apps: &[AppEntry], id: Option<&DesktopId>) -> Option<DesktopId> {
    let id = id?;
    let Some(at) = apps.iter().position(|a| a.id == *id) else {
        return Some(id.clone());
    };
    let twin = listed_as(apps, &picks(choices, apps), at);
    Some(apps[twin].id.clone())
}

/// The choice whose row stands for `id` ([`listed_id`]).
fn row_for<'a>(choices: &'a [String], apps: &[AppEntry], id: &DesktopId) -> Option<&'a String> {
    let listed = listed_id(choices, apps, Some(id))?;
    choices
        .iter()
        .find(|c| DesktopId::named(c).as_ref() == Some(&listed))
}

/// The control for `input`: Browse... greyed (the answer must be one of
/// the caller's ids), the box greyed without a type, `last_choice`
/// picked when it is offered, else the type's `default` when offered.
fn chooser(input: &Input, apps: &[AppEntry], default: Option<&DesktopId>) -> OpenWith {
    let (rec, oth) = group(&input.choices, apps, input.content_type.as_deref(), default);
    let mut ow = OpenWith::new(&input.file, rec, oth);
    if input.link {
        ow.target = openwith::Target::Link;
        ow.host = input.host.clone();
    }
    if let Some(id) = default.and_then(|d| row_for(&input.choices, apps, d)) {
        ow.select_id(id);
    }
    ow.browse_enabled = false;
    ow.always = Check {
        on: false,
        enabled: input.content_type.is_some(),
    };
    if let Some(last) = &input.last_choice {
        let row = DesktopId::named(last).and_then(|d| row_for(&input.choices, apps, &d));
        ow.select_id(row.unwrap_or(last));
    }
    ow
}

struct Choose {
    input: Input,
    apps: Vec<AppEntry>,
    ow: OpenWith,
    default: Option<DesktopId>,
    icon: Option<Canvas>,
    row_icons: Vec<Option<Canvas>>,
    /// The edge `row_icons` are loaded at, which grows with the text.
    row_px: i32,
    icons: IconCache,
    /// Updates from the parent: the reader thread's end until `start`,
    /// then drained into `pending` by a forwarding thread.
    updates: Option<Receiver<String>>,
    pending: Arc<Mutex<Vec<String>>>,
    input_state: ChooserInput,
    out: Arc<Mutex<Output>>,
    /// The app opens the chooser when it likes, and it takes the keyboard: typing meant for
    /// another window must not pick a program.
    arm: Arm,
    /// A program is picked and its activation token asked for: the chooser goes once that is in.
    picked: bool,
}

impl Choose {
    fn resolve_icons(&mut self, px: i32) {
        self.row_px = px;
        self.row_icons = (self.ow.list.rows.iter())
            .map(|r| {
                (openwith::icon_name(r).and_then(|n| self.icons.get(n, px)))
                    .or_else(|| self.icons.get(openwith::PROGRAM_ICON, px))
            })
            .collect();
    }

    fn apply_updates(&mut self) {
        let docs = std::mem::take(&mut *self.pending.lock().unwrap());
        for doc in docs {
            match toml::from_str::<Update>(&doc) {
                Ok(u) => {
                    let (rec, oth) = group(
                        &u.choices,
                        &self.apps,
                        self.input.content_type.as_deref(),
                        self.default.as_ref(),
                    );
                    self.input.choices = u.choices;
                    self.ow.set_programs(rec, oth);
                }
                Err(e) => log::warn!("appchoose update: {e}"),
            }
        }
        self.resolve_icons(self.row_px);
    }

    /// OK on `id`: with the box ticked it becomes the type's default program, then it is the
    /// answer, with a token of this pick for the program to open in front with.
    fn choose(&mut self, id: String, always: bool) -> Reply {
        if always
            && let Some(mime) = &self.input.content_type
            && let Some(full) = DesktopId::named(&id)
            && let Err(e) = reprisefs::props::set_default_app(mime, &full)
        {
            log::warn!("appchoose: cannot make {full} the default for {mime}: {e}");
        }
        self.out.lock().unwrap().choice = Some(id);
        self.picked = true;
        Reply {
            handoffs: 1,
            ..Default::default()
        }
    }

    /// The chooser laid out in the window's client, which the work area may hold shorter than
    /// the box.
    fn layout(&mut self, ctx: &Ctx) -> openwith::Layout {
        self.ow.room = Some(ctx.size.1);
        let forms = ctx.forms();
        self.ow
            .layout(&ctx.text, forms.fonts.size_px, (0, 0), &forms.controls())
    }

    fn quit() -> Reply {
        Reply {
            quit: true,
            ..Default::default()
        }
    }
}

impl App for Choose {
    fn title(&self) -> String {
        openwith::title()
    }

    fn app_id(&self) -> String {
        "reprise.portal".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        openwith::client(&crate::dialog::start_forms().controls())
    }

    fn start(&mut self, waker: Waker) -> repriseapp::Start {
        let Some(rx) = self.updates.take() else {
            return repriseapp::Start::Continue;
        };
        let pending = self.pending.clone();
        std::thread::spawn(move || {
            for doc in rx {
                pending.lock().unwrap().push(doc);
                waker.wake();
            }
        });
        repriseapp::Start::Continue
    }

    /// The parent's updates, then the input as every chooser host reads
    /// it (`repriseapp::openwith`).
    fn event(&mut self, _win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let out = match ev {
            Event::CloseRequest => return Self::quit(),
            Event::Handoff(handoff) => {
                self.out.lock().unwrap().token = handoff.token;
                return Self::quit();
            }
            _ if self.picked => return Reply::none(),
            Event::Wake => {
                self.apply_updates();
                return Reply::redraw();
            }
            Event::Resized => {
                return Reply {
                    size: Some(openwith::client(&ctx.forms().controls())),
                    redraw: true,
                    ..Default::default()
                };
            }
            ev if !armed(&mut self.arm, &ev, Instant::now()) => return Reply::none(),
            ev => {
                let lay = self.layout(ctx);
                self.input_state
                    .event(&mut self.ow, &lay, &ev, &ctx.theme.metrics)
            }
        };
        match out {
            openwith::Event::None | openwith::Event::Browse => Reply::none(),
            openwith::Event::Redraw => Reply::redraw(),
            openwith::Event::Cancel => Self::quit(),
            openwith::Event::Choose { id, always } => self.choose(id, always),
        }
    }

    fn draw(&mut self, _win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let px = ctx.forms().fonts.size_px;
        let row_px = grouplist::icon_px(ctx.forms().controls().text);
        if row_px != self.row_px {
            self.resolve_icons(row_px);
        }
        let lay = self.layout(ctx);
        let rows: Vec<Option<&Canvas>> = self.row_icons.iter().map(Option::as_ref).collect();
        self.ow.draw(
            c,
            &ctx.text,
            &Paint {
                s: 1,
                ..ctx.forms().paint()
            },
            &lay,
            self.icon.as_ref(),
            &rows,
            self.input_state.cues(),
            px,
        );
    }
}

impl repriseapp::Extended for Choose {
    fn fixed(&self) -> bool {
        true
    }

    fn foreign_parent(&self) -> Option<String> {
        self.input.parent.clone()
    }

    fn modal(&self) -> bool {
        self.input.modal
    }

    /// The chooser has the dialog caption with the ? box, and no taskbar
    /// button even with no window to belong to.
    fn caption(&self, _win: WinId) -> repriseapp::Caption {
        repriseapp::Caption::Help
    }

    fn access(&mut self, _win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let lay = self.layout(ctx);
        self.ow.access(tree, &lay);
    }
}

/// The child's side: the chooser from stdin's first document, updates
/// from the rest, the answer on stdout.
pub fn run_dialog() {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        for doc in dialog::docs(std::io::stdin().lock()) {
            if tx.send(doc).is_err() {
                break;
            }
        }
    });
    let Some(input) = rx.recv().ok().and_then(|d| {
        toml::from_str::<Input>(&d)
            .map_err(|e| log::warn!("appchoose input: {e}"))
            .ok()
    }) else {
        return;
    };
    let apps = reprisefs::apps::scan(&reprisefs::apps::default_dirs());
    let mut icons = dialog::icons();
    let icon = icons.get(openwith::ICON, dialog::ICON_PX);
    let default = input
        .content_type
        .as_deref()
        .and_then(|m| reprisefs::props::default_app(m, &apps))
        .map(|i| apps[i].id.clone());
    let ow = chooser(&input, &apps, default.as_ref());
    let out = Arc::new(Mutex::new(Output::default()));
    let mut app = Choose {
        input,
        apps,
        ow,
        default,
        icon,
        row_icons: Vec::new(),
        row_px: 0,
        icons,
        updates: Some(rx),
        pending: Arc::new(Mutex::new(Vec::new())),
        input_state: ChooserInput::default(),
        out: out.clone(),
        arm: Arm::prompt(Instant::now()),
        picked: false,
    };
    app.resolve_icons(grouplist::icon_px(dialog::start_forms().controls().text));
    repriseapp::run(Box::new(app)).unwrap_or_else(|e| e.exit());
    let out = out.lock().unwrap().clone();
    match toml::to_string(&out) {
        Ok(s) => print!("{s}"),
        Err(e) => log::warn!("appchoose answer: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisefs::apps::AppEntry;

    fn e(id: &str, name: &str, mimes: &[&str]) -> AppEntry {
        AppEntry {
            plain_name: None,
            name: name.into(),
            exec_line: String::new(),
            terminal: false,
            id: id.parse().unwrap(),
            icon: Some(format!("{name}-icon")),
            startup_wm_class: None,
            categories: Vec::new(),
            mime_types: mimes.iter().map(|m| m.to_string()).collect(),
            shown: true,
            path: None,
            actions: Vec::new(),
            dbus_activatable: false,
            origin: None,
            added_from: None,
        }
    }

    fn choose(input: Input, apps: Vec<AppEntry>) -> Choose {
        Choose {
            ow: chooser(&input, &apps, None),
            default: None,
            input,
            apps,
            icon: None,
            row_icons: Vec::new(),
            row_px: 0,
            icons: IconCache::new(reprisekit::icontheme::IconTheme::load("hicolor", &[])),
            updates: None,
            pending: Arc::new(Mutex::new(Vec::new())),
            input_state: ChooserInput::default(),
            out: Arc::new(Mutex::new(Output::default())),
            arm: Arm::prompt(Instant::now()),
            picked: false,
        }
    }

    #[test]
    fn choices_that_open_the_type_are_recommended_and_the_rest_follow_by_name() {
        let apps = vec![
            e("vim.desktop", "Vim", &["text/plain"]),
            e("zed.desktop", "Zed", &[]),
            e("ark.desktop", "Ark", &[]),
        ];
        let choices = vec!["zed".into(), "vim".into(), "ark.desktop".into()];
        let (rec, oth) = group(&choices, &apps, Some("text/plain"), None);
        assert_eq!(
            rec.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["vim"]
        );
        assert_eq!(
            oth.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["ark.desktop", "zed"]
        );
        assert_eq!(rec[0].name, "Vim");
        assert_eq!(rec[0].icon.as_deref(), Some("Vim-icon"));
    }

    #[test]
    fn without_a_type_every_choice_is_recommended() {
        let apps = vec![e("vim.desktop", "Vim", &["text/plain"])];
        let (rec, oth) = group(&["vim".into()], &apps, None, None);
        assert_eq!(rec.len(), 1);
        assert!(oth.is_empty());
    }

    #[test]
    fn unknown_ids_are_listed_by_id_and_last_choice_must_be_offered() {
        let (rec, _) = group(&["ghost".into()], &[], None, None);
        assert_eq!(rec[0].name, "ghost");
        let mut ow = chooser(
            &Input {
                choices: vec!["ghost".into(), "other".into()],
                last_choice: Some("nope".into()),
                ..Default::default()
            },
            &[],
            None,
        );
        assert_eq!(
            ow.chosen().map(|p| p.id.as_str()),
            Some("ghost"),
            "an unoffered last_choice leaves the first pick"
        );
        ow = chooser(
            &Input {
                choices: vec!["ghost".into(), "other".into()],
                last_choice: Some("other".into()),
                ..Default::default()
            },
            &[],
            None,
        );
        assert_eq!(ow.chosen().map(|p| p.id.as_str()), Some("other"));
    }

    #[test]
    fn a_link_keeps_its_link_heading_in_the_chooser() {
        let input = Input {
            choices: vec!["firefox".into()],
            link: true,
            ..Default::default()
        };
        assert_eq!(chooser(&input, &[], None).target, openwith::Target::Link);
        let file = Input {
            link: false,
            ..input
        };
        assert_eq!(chooser(&file, &[], None).target, openwith::Target::File);
    }

    #[test]
    fn the_type_s_default_is_recommended_and_picked_unless_last_choice_is_offered() {
        let apps = vec![
            e("vim.desktop", "Vim", &["text/plain"]),
            e("zed.desktop", "Zed", &[]),
        ];
        let input = Input {
            content_type: Some("text/plain".into()),
            choices: vec!["vim".into(), "zed".into()],
            ..Default::default()
        };
        let ow = chooser(&input, &apps, Some(&"zed.desktop".parse().unwrap()));
        let names: Vec<&str> = ow.list.rows.iter().map(|r| r.label()).collect();
        assert_eq!(names, [&openwith::recommended(), "Vim", "Zed"]);
        assert_eq!(ow.chosen().map(|p| p.id.as_str()), Some("zed"));
        let ow = chooser(
            &Input {
                last_choice: Some("vim".into()),
                ..input.clone()
            },
            &apps,
            Some(&"zed.desktop".parse().unwrap()),
        );
        assert_eq!(ow.chosen().map(|p| p.id.as_str()), Some("vim"));
        let ow = chooser(&input, &apps, Some(&"ark.desktop".parse().unwrap()));
        assert_eq!(
            ow.chosen().map(|p| p.id.as_str()),
            Some("vim"),
            "an unoffered default leaves the first pick"
        );
    }

    #[test]
    fn a_nodisplay_default_with_a_shown_twin_is_offered_as_the_twin() {
        let mail = "x-scheme-handler/mailto";
        let mut apps = vec![
            e("thunderbird.desktop", "Thunderbird Mail", &[mail]),
            e("thunderbird_thunderbird.desktop", "Thunderbird Mail", &[]),
            e("mutt.desktop", "Mutt", &[mail]),
        ];
        apps[0].shown = false;
        let input = Input {
            content_type: Some(mail.into()),
            choices: vec![
                "thunderbird".into(),
                "thunderbird_thunderbird".into(),
                "mutt".into(),
            ],
            ..Default::default()
        };
        let ow = chooser(&input, &apps, Some(&"thunderbird.desktop".parse().unwrap()));
        let names: Vec<&str> = ow.list.rows.iter().map(|r| r.label()).collect();
        assert_eq!(
            names,
            [&openwith::recommended(), "Mutt", "Thunderbird Mail"]
        );
        assert_eq!(
            ow.chosen().map(|p| p.id.as_str()),
            Some("thunderbird_thunderbird")
        );
        let last = Input {
            last_choice: Some("thunderbird".into()),
            ..input.clone()
        };
        let ow = chooser(&last, &apps, Some(&"mutt.desktop".parse().unwrap()));
        assert_eq!(
            ow.chosen().map(|p| p.id.as_str()),
            Some("thunderbird_thunderbird"),
            "a last choice of the hidden entry picks its twin"
        );
    }

    #[test]
    fn an_update_regroups_the_list_and_keeps_the_pick() {
        let apps = vec![
            e("vim.desktop", "Vim", &["text/plain"]),
            e("zed.desktop", "Zed", &[]),
        ];
        let input = Input {
            content_type: Some("text/plain".into()),
            choices: vec!["zed".into()],
            last_choice: Some("zed".into()),
            ..Default::default()
        };
        let mut app = choose(input, apps);
        let update = Update {
            choices: vec!["vim".into(), "zed".into(), "ark".into()],
        };
        app.pending
            .lock()
            .unwrap()
            .push(toml::to_string(&update).unwrap());
        app.apply_updates();
        let names: Vec<&str> = app.ow.list.rows.iter().map(|r| r.label()).collect();
        assert_eq!(
            names,
            [
                &openwith::recommended(),
                "Vim",
                &openwith::others(),
                "ark",
                "Zed"
            ]
        );
        assert_eq!(app.ow.chosen().map(|p| p.id.as_str()), Some("zed"));
        assert_eq!(app.input.choices, update.choices);
        assert_eq!(app.row_icons.len(), 5, "one icon slot per row");
        assert!(
            app.pending.lock().unwrap().is_empty(),
            "the update is used up"
        );
    }

    #[test]
    fn enter_chooses_only_once_the_chooser_has_had_the_keyboard_for_its_wait() {
        use repriseapp::{KeyInput, Mods};
        const RETURN: u32 = 0xff0d;
        let key = || KeyInput {
            sym: RETURN,
            utf8: None,
            mods: Mods::default(),
            edit: None,
        };
        let input = Input {
            choices: vec!["zed".into()],
            last_choice: Some("zed".into()),
            ..Default::default()
        };
        let apps = vec![e("zed.desktop", "Zed", &[])];
        let mut app = choose(input, apps);
        let mut ctx = crate::dialog::test_ctx(100);
        app.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
        let early = app.event(repriseapp::MAIN, Event::Key(key()), &mut ctx);
        assert!(
            !early.quit && early.handoffs == 0,
            "Enter right after the chooser maps picks nothing"
        );
        assert_eq!(app.out.lock().unwrap().choice, None);
        app.event(repriseapp::MAIN, Event::KeyUp(key()), &mut ctx);
        app.arm
            .focused(Instant::now() - reprisekit::controls::form::CONSENT_ARM);
        let armed = app.event(repriseapp::MAIN, Event::Key(key()), &mut ctx);
        assert_eq!(armed.handoffs, 1, "the pick asks for its own token");
        let again = app.event(repriseapp::MAIN, Event::Key(key()), &mut ctx);
        assert_eq!((again.handoffs, again.quit), (0, false), "picked once");
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        let handed = app.event(repriseapp::MAIN, Event::Handoff(handoff), &mut ctx);
        assert!(handed.quit);
        let out = app.out.lock().unwrap().clone();
        assert_eq!(out.choice.as_deref(), Some("zed"));
        assert_eq!(out.token.as_deref(), Some("t"));
    }

    #[test]
    fn a_text_size_change_resizes_the_chooser_to_its_grown_size() {
        let input = Input::default();
        let mut app = choose(input, Vec::new());
        let mut ctx = crate::dialog::test_ctx(200);
        let reply = app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
        let want = openwith::client(&ctx.forms().controls());
        assert_ne!(
            want,
            openwith::client(&crate::dialog::test_ctx(100).forms().controls())
        );
        assert_eq!(
            reply.size,
            Some(want),
            "the fixed chooser asks for its 200% size"
        );
    }

    #[test]
    fn the_rows_icons_grow_with_the_text() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("zed.png");
        let mut c = Canvas::new(64, 64);
        c.pixels.fill(0xff20_8040);
        std::fs::write(&png, reprisekit::raster::to_png(&c)).unwrap();
        let mut zed = e("zed.desktop", "Zed", &[]);
        zed.icon = Some(png.display().to_string());
        let input = Input {
            choices: vec!["zed".into()],
            ..Default::default()
        };
        let mut app = choose(input, vec![zed]);
        for text_size in [100, 200, 100] {
            let ctx = crate::dialog::test_ctx(text_size);
            let (w, h) = openwith::client(&ctx.forms().controls());
            app.draw(repriseapp::MAIN, &mut Canvas::new(w as u32, h as u32), &ctx);
            let want = grouplist::icon_px(ctx.forms().controls().text);
            let sizes: Vec<_> = (app.row_icons.iter().flatten())
                .map(|c| (c.width, c.height))
                .collect();
            assert_eq!(sizes, [(want as u32, want as u32)], "at {text_size}%");
        }
    }

    #[test]
    fn a_chooser_held_short_by_the_work_area_keeps_ok_and_cancel_inside() {
        let input = Input {
            choices: (0..20).map(|i| format!("app{i}")).collect(),
            ..Default::default()
        };
        let mut app = choose(input, Vec::new());
        let ctx = crate::dialog::test_ctx(125);
        let (w, h) = openwith::client(&ctx.forms().controls());
        let ctx = ctx.with_size((w, h - 41));
        let lay = app.layout(&ctx);
        for (r, what) in [
            (lay.ok, "OK"),
            (lay.cancel, "Cancel"),
            (lay.check, "the box"),
        ] {
            assert!(r.bottom() <= h - 41, "{what} ends inside the client: {r:?}");
        }
        let full = app.layout(&ctx.with_size((w, h)));
        assert_eq!(
            full.ok.bottom() - lay.ok.bottom(),
            41,
            "the list gives up the 41 px"
        );
    }

    #[test]
    fn the_box_greys_without_a_type_and_browse_is_always_greyed() {
        let ow = chooser(
            &Input {
                choices: vec!["a".into()],
                ..Default::default()
            },
            &[],
            None,
        );
        assert!(!ow.always.enabled);
        assert!(!ow.browse_enabled);
        let ow = chooser(
            &Input {
                choices: vec!["a".into()],
                content_type: Some("text/plain".into()),
                ..Default::default()
            },
            &[],
            None,
        );
        assert!(ow.always.enabled);
    }
}
