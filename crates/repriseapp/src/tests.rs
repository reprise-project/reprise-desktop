use super::*;
use crate::clipboard::{TEXT_MIME, pasted_text, read_capped, text_mime};
use crate::deliver::{
    blink_target, input_blocked, modal_over, newly_covered, orphaned, redraws, root_of,
    stands_beside, takes_blinks, top_modal,
};
use crate::draw::{
    buffer_damage, changed_rects, copy_pixels, copy_rects, differs_in, frame_damage, last_frame,
    next_buffer, ring, stale_copy, surface_damage,
};
use crate::reply::{TEST_BY_REPRISE, spawn_reported, spawn_then, start_through};
use crate::runloop::{tool_frame, turn};
use crate::sizing::{
    Fit, MAX_SIDE, configured_size, draw_scale, held_size, opening_size, rebounded, regrown,
    sane_side,
};
use crate::windows::{
    Placement, asks_token, decoration_mode, decorations, failure_window, flyout_cues,
    flyout_wanted, main_wanted, modality, placement, reconcile, reparent_to,
};
use reprisefs::pipe::PasteBuf;
use reprisekit::icontheme::{IconCache, IconTheme};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use smithay_client_toolkit::data_device_manager::ReadPipe;
use smithay_client_toolkit::reexports::calloop::EventLoop;
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::shell::xdg::window::{DecorationMode, WindowDecorations};
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use wayland_client::Connection;

fn types(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_selection_offering_any_text_type_reads_its_best_one() {
    let browser = types(&["text/html", "text/plain", TEXT_MIME]);
    assert_eq!(text_mime(&browser), Some(TEXT_MIME));
    let x11 = types(&["TARGETS", "STRING", "UTF8_STRING"]);
    assert_eq!(text_mime(&x11), Some("UTF8_STRING"));
    assert_eq!(text_mime(&types(&["TEXT"])), Some("TEXT"));
    assert_eq!(text_mime(&types(&["STRING"])), Some("STRING"));
}

#[test]
fn a_string_paste_reads_as_latin1_and_the_others_as_utf8() {
    let buf = |b: &[u8]| {
        let mut buf = PasteBuf::default();
        assert!(buf.push(b));
        buf
    };
    assert_eq!(pasted_text("STRING", buf(b"caf\xe9")), "caf\u{e9}");
    assert_eq!(
        pasted_text("UTF8_STRING", buf("caf\u{e9}".as_bytes())),
        "caf\u{e9}"
    );
    assert_eq!(
        pasted_text("TEXT", buf("caf\u{e9}".as_bytes())),
        "caf\u{e9}"
    );
}

#[test]
fn an_image_or_files_on_the_clipboard_is_no_text() {
    assert_eq!(text_mime(&types(&["image/png", "image/bmp"])), None);
    assert_eq!(
        text_mime(&types(&["text/uri-list", "x-special/gnome-copied-files"])),
        None
    );
    assert_eq!(text_mime(&types(&["text/html"])), None);
    assert_eq!(text_mime(&[]), None);
}

#[test]
fn reply_merge_keeps_primary() {
    let first = Reply {
        copy_primary: Some("old".into()),
        paste_primary: false,
        ..Default::default()
    };
    let then = Reply {
        copy_primary: Some("new".into()),
        paste_primary: true,
        ..Default::default()
    };
    let merged = first.clone().and(then);
    assert_eq!(merged.copy_primary.as_deref(), Some("old"));
    assert!(merged.paste_primary);
    let filled = Reply::default().and(Reply {
        copy_primary: Some("new".into()),
        ..Default::default()
    });
    assert_eq!(filled.copy_primary.as_deref(), Some("new"));
}

#[test]
fn a_size_is_asked_once_until_it_changes() {
    let mut asked = (300, 200);
    let mut same = Reply::none();
    assert!(!same.ask_size(&mut asked, (300, 200)));
    assert_eq!((same.size, same.redraw), (None, false));

    let mut grown = Reply::none();
    assert!(grown.ask_size(&mut asked, (450, 300)));
    assert_eq!((grown.size, grown.redraw), (Some((450, 300)), true));
    assert_eq!(asked, (450, 300));

    let mut again = Reply::none();
    assert!(!again.ask_size(&mut asked, (450, 300)));
    assert_eq!(again.size, None);
}

#[test]
fn damage_rects_scale_to_buffer() {
    let rects = [Rect::new(1, 2, 3, 4), Rect::new(0, 0, 10, 5)];
    assert_eq!(buffer_damage(&rects, 2), vec![(2, 4, 6, 8), (0, 0, 20, 10)]);
}

#[test]
fn a_reply_names_what_changed_beside_the_answers_joined_to_it() {
    let (a, b) = (Rect::new(0, 0, 9, 9), Rect::new(20, 0, 9, 9));
    let both = Reply::changed(vec![a]).and(Reply::changed(vec![b]));
    assert_eq!((both.redraw, &both.changed), (false, &vec![a, b]));
    assert!(both.draws() && Reply::redraw().draws() && !Reply::none().draws());
    assert!(
        crate::deliver::redraws(&both, MAIN, MAIN),
        "a reader reads it again"
    );
    assert!(both.and(Reply::redraw()).redraw);

    let same = || Reply {
        unchanged: true,
        ..Reply::none()
    };
    assert!(same().names() && same().and(same()).names() && !same().draws());
    assert!(!same().and(Reply::none()).names(), "the other said nothing");
    assert!(!same().and(Reply::redraw()).names());
}

/// A kept canvas damages what it reported and where moving parts moved; one reporting nothing
/// changed whole.
#[test]
fn a_kept_canvas_damages_its_report_and_the_moved_parts() {
    let (line, meter) = (Rect::new(1, 2, 80, 13), Rect::new(10, 20, 75, 23));
    let both = Some(vec![line, meter]);
    assert_eq!(frame_damage(Some(vec![line]), Some(vec![meter])), both);
    assert_eq!(frame_damage(None, Some(vec![meter])), None);
    assert_eq!(frame_damage(Some(vec![line]), None), Some(vec![line]));
}

#[test]
fn only_a_kept_canvas_damages_what_it_reported() {
    let rects = Some(vec![Rect::new(1, 2, 3, 4)]);
    let changed = Some(vec![(5, 5, 1, 1)]);
    let damage = |rects, kept| surface_damage(rects, kept, 2, || changed.clone());
    assert_eq!(damage(rects.clone(), true), Some(vec![(2, 4, 6, 8)]));
    assert_eq!(damage(rects, false), changed, "a canvas cleared or new");
    assert_eq!(damage(None, true), changed);
}

/// A 40x60 frame, and the same after a letter at 8,4, a caret at 12,4 and a digit at 30,50.
#[test]
fn a_redrawn_frame_damages_the_bands_that_changed() {
    let last = vec![0xffff_ffffu32; 40 * 60];
    let shown: Vec<u8> = last.iter().flat_map(|p| p.to_le_bytes()).collect();
    let mut now = last.clone();
    for (x, y) in [(8, 4), (9, 12), (12, 4), (12, 13), (30, 50), (33, 55)] {
        now[y * 40 + x] = 0xff00_0000;
    }
    let bands = [(8, 4, 5, 10), (30, 50, 4, 6)];
    assert_eq!(changed_rects(&shown, &now, 40).as_deref(), Some(&bands[..]));
    let mut target = shown.clone();
    copy_rects(&mut target, &now, 40, Some(&bands));
    let whole: Vec<u8> = now.iter().flat_map(|p| p.to_le_bytes()).collect();
    assert!(target == whole, "the bands bring the last frame up to date");

    assert_eq!(
        changed_rects(&shown, &last, 40),
        Some(vec![(0, 0, 1, 1)]),
        "the same pixels"
    );
    assert_eq!(changed_rects(&shown[4..], &now, 40), None, "another size");

    let mut scrolled = last.clone();
    scrolled[..40 * 29].fill(0);
    assert_eq!(
        changed_rects(&shown, &scrolled, 40),
        Some(vec![(0, 0, 40, 29)])
    );
    scrolled[40 * 29] = 0;
    assert_eq!(changed_rects(&shown, &scrolled, 40), None, "half the rows");
}

#[test]
fn a_frame_is_compared_with_the_attached_buffer_while_that_holds_the_last_one() {
    assert_eq!(last_frame(1, (0, false), true, false), Some(1));
    assert_eq!(
        last_frame(1, (0, true), true, false),
        Some(1),
        "a new other"
    );
    assert_eq!(last_frame(1, (1, false), true, false), Some(1), "released");
    assert_eq!(last_frame(1, (1, true), true, false), None, "made anew");
    assert_eq!(last_frame(1, (0, false), false, false), None, "not mapped");
    assert_eq!(
        last_frame(1, (0, false), true, true),
        None,
        "the glass moved"
    );
}

#[test]
fn a_spawned_program_is_handed_over_unreaped_as_this_process_s_child() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_then(
        &["true".into()],
        None,
        None,
        &Default::default(),
        move |pid| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let ppid = stat
                .rsplit(") ")
                .next()
                .and_then(|rest| rest.split(' ').nth(1));
            tx.send(ppid.map(str::to_owned)).unwrap();
        },
    )
    .unwrap();
    let ppid = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(ppid, Some(std::process::id().to_string()));
}

#[test]
fn a_spawn_runs_in_its_folder_and_one_whose_folder_is_gone_fails() {
    let t = tempfile::tempdir().unwrap();
    let game = t.path().join("game");
    std::fs::create_dir(&game).unwrap();
    let out = t.path().join("a");
    let pwd = format!("pwd -P > '{}'", out.display());
    let argv = ["sh".into(), "-c".into(), pwd.into()];
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_then(&argv, Some(&game), None, &Default::default(), move |_| {
        tx.send(()).unwrap()
    })
    .unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !std::fs::read_to_string(&out).is_ok_and(|s| s.ends_with('\n')) {
        assert!(std::time::Instant::now() < end, "the program ran");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let real = format!("{}\n", game.canonicalize().unwrap().display());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), real);

    let gone = spawn_then(
        &argv,
        Some(&t.path().join("gone")),
        None,
        &Default::default(),
        |_| {},
    );
    assert_eq!(
        gone.map_err(|e| e.kind()),
        Err(std::io::ErrorKind::NotFound),
        "no fallback folder"
    );
}

#[test]
fn a_start_in_a_gone_folder_reports_the_folder_and_one_that_cannot_run_why() {
    let t = tempfile::tempdir().unwrap();
    let gone = t.path().join("gone");
    let report = |argv: &str, dir: &std::path::Path| {
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_reported(
            vec![argv.into()],
            Some(dir.to_path_buf()),
            [None, None],
            reprisebus::instance::Handoff::default(),
            move |title, text| tx.send((title, text)).unwrap(),
        );
        rx.recv_timeout(Duration::from_secs(10)).expect("a report")
    };
    let (title, text) = report("true", &gone);
    assert_eq!(title, "true");
    assert!(
        text.contains(&format!("{}, isn't", gone.display())),
        "{text}"
    );
    let (_, text) = report("/nonexistent/reprise-program", t.path());
    assert!(text.starts_with("Cannot run reprise-program"), "{text}");
}

#[test]
fn a_start_with_no_folder_that_cannot_run_reports_why() {
    let (tx, rx) = std::sync::mpsc::channel();
    spawn_reported(
        vec!["/nonexistent/reprise-program".into()],
        None,
        [None, None],
        reprisebus::instance::Handoff::default(),
        move |title, text| tx.send((title, text)).unwrap(),
    );
    let (_, text) = rx.recv_timeout(Duration::from_secs(10)).expect("a report");
    assert!(text.starts_with("Cannot run reprise-program"), "{text}");
}

#[test]
fn a_start_through_reprise_still_asks_for_a_token() {
    TEST_BY_REPRISE.set(Some(true));
    assert!(asks_token(true, true, false), "a token to fall back on");
    assert!(!asks_token(false, true, false), "no xdg-activation");
    assert!(!asks_token(true, true, true), "quitting");
}

#[test]
fn a_start_reprise_does_not_take_carries_the_programs_own_token() {
    let handoff = reprisebus::instance::Handoff {
        token: Some("own-token".into()),
        by_key: true,
    };
    let mut handed = None;
    let started = start_through(
        &["true".into()],
        None,
        None,
        &handoff,
        |_| None,
        |_, _, _, h| {
            handed = Some(h.clone());
            Ok(())
        },
    );
    assert!(started.is_ok());
    assert_eq!(handed, Some(handoff));
}

#[test]
fn a_start_reprise_takes_carries_no_token() {
    let handoff = reprisebus::instance::Handoff {
        token: Some("own-token".into()),
        by_key: true,
    };
    let mut asked = None;
    let started = start_through(
        &["true".into()],
        None,
        None,
        &handoff,
        |start| {
            asked = Some(start.clone());
            Some(Ok(()))
        },
        |_, _, _, _| panic!("Reprise made the start"),
    );
    assert!(started.is_ok());
    let asked = asked.expect("asked Reprise");
    assert_eq!(
        asked,
        reprisebus::tray::Start {
            argv: vec!["true".into()],
            by_key: true,
            ..Default::default()
        },
        "the command line and the key, no token"
    );
}

#[test]
fn reply_merge_starts_each_spawn_in_the_folder_it_asked_for() {
    let spawn = |argv: &str, dir: &str| Reply {
        spawn: vec![vec![argv.into()]],
        spawn_dir: Some(dir.into()),
        ..Default::default()
    };
    let same = spawn("a", "/a").and(spawn("b", "/a"));
    assert_eq!(
        same.spawn,
        [vec![OsString::from("a")], vec![OsString::from("b")]]
    );
    assert_eq!(same.spawn_dir, Some("/a".into()));
    assert_eq!(
        spawn("a", "/a").and(Reply::default()).spawn_dir,
        Some("/a".into())
    );
    let at = |argv: &str, dir: &str| {
        let argv = vec![OsString::from(argv)];
        (argv, Some(PathBuf::from(dir)), None)
    };
    let apart = spawn("a", "/a").and(spawn("b", "/b"));
    assert!(apart.spawn.is_empty());
    assert_eq!(apart.spawn_each, [at("a", "/a"), at("b", "/b")]);
    let more = apart.and(spawn("c", "/c"));
    assert_eq!(more.spawn_each, [at("a", "/a"), at("b", "/b")]);
    assert_eq!(
        (more.spawn, more.spawn_dir),
        (vec![at("c", "/c").0], at("c", "/c").1)
    );
}

#[test]
fn reply_merge_keeps_the_app_of_each_spawn_a_failure_box_names() {
    let spawn = |app: &str| Reply {
        spawn: vec![vec![app.into()]],
        spawn_app: reprisefs::apps::AppId::new(app),
        spawn_dir: Some("/a".into()),
        ..Default::default()
    };
    let both = spawn("one").and(spawn("two"));
    assert!(both.spawn.is_empty());
    let apps: Vec<_> = both.spawn_each.into_iter().map(|(.., app)| app).collect();
    assert_eq!(
        apps,
        [
            reprisefs::apps::AppId::new("one"),
            reprisefs::apps::AppId::new("two")
        ]
    );
}

#[test]
fn a_start_that_does_not_answer_reports_at_its_deadline_and_drops_its_late_failure() {
    let (tx, rx) = std::sync::mpsc::channel();
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let work = move || {
        gate.recv().ok();
        Some("late")
    };
    crate::reply::report_within(Duration::from_millis(20), work, "hung", move |r| {
        tx.send(r).unwrap()
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok("hung"));
    go.send(()).unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(200)).is_err());
}

#[test]
fn a_scoped_start_is_named_after_its_program() {
    let argv: Vec<OsString> = ["systemd-run", "--user", "--scope", "--", "/usr/bin/notepad"]
        .map(OsString::from)
        .into();
    assert_eq!(crate::reply::program_name(&argv), "notepad");
}

#[test]
fn a_failure_whose_window_closed_shows_over_the_last_focused_window() {
    let (w2, w3, ask) = (
        WinId::named("two"),
        WinId::named("three"),
        WinId::named("box"),
    );
    let live = [(w2, None), (w3, None), (ask, Some(w3))];
    assert_eq!(
        failure_window(w2, Some(ask), &live),
        Some(w2),
        "its own while it lives"
    );
    assert_eq!(
        failure_window(MAIN, Some(ask), &live),
        Some(w3),
        "the box's toplevel"
    );
    assert_eq!(
        failure_window(MAIN, None, &live),
        Some(w2),
        "the first toplevel"
    );
    assert_eq!(failure_window(MAIN, Some(MAIN), &[]), None);
}

#[test]
fn reply_merge_keeps_every_token_asked_for() {
    let asks = |handoffs| Reply {
        handoffs,
        ..Default::default()
    };
    assert_eq!(asks(1).and(asks(2)).handoffs, 3);
    assert_eq!(asks(1).and(Reply::redraw()).handoffs, 1);
}

#[test]
fn reply_merge_keeps_the_first_shape_asked_for() {
    use reprisekit::pointer::Shape;
    let asks = |pointer| Reply {
        pointer,
        ..Default::default()
    };
    assert_eq!(
        asks(Shape::Text).and(asks(Shape::Hand)).pointer,
        Shape::Text
    );
    assert_eq!(Reply::redraw().and(asks(Shape::Hand)).pointer, Shape::Hand);
}

struct Picker {
    dlg: reprisekit::controls::filedlg::FileDlg,
    host: filedlg::Host,
}

impl App for Picker {
    fn title(&self) -> String {
        String::new()
    }
    fn app_id(&self) -> String {
        String::new()
    }
    fn initial_size(&self) -> (i32, i32) {
        (600, 400)
    }
    fn event(&mut self, _: WinId, _: Event, _: &mut Ctx) -> Reply {
        Reply::default()
    }
    fn draw(&mut self, _: WinId, _: &mut Canvas, _: &Ctx) {}
}

impl crate::Extended for Picker {
    fn drop_file_dialog(&mut self, _: WinId) -> Option<FileDrop<'_>> {
        Some(FileDrop {
            dlg: &mut self.dlg,
            host: &mut self.host,
        })
    }
}

#[test]
fn a_file_dialogs_views_menu_is_the_windows_popup_while_open() {
    use reprisekit::controls::filedlg::{DlgMode, Fields, FileDlg, Hit};
    let ctx = Ctx::new(
        Theme::default(),
        Rc::new(TextRenderer::load(&reprisekit::theme::FontConfig::default())),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        Waker::noop(),
    )
    .with_size((600, 400));
    let fields = Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["All Files (*.*)".into()],
        mode: DlgMode::Open,
        multiple: false,
    };
    let mut app = Picker {
        dlg: FileDlg::new(fields, vec![]),
        host: filedlg::Host::default(),
    };
    let spots = |app: &mut Picker| app.popup(MAIN, &ctx).map(|h| h.spots().len());
    assert_eq!(spots(&mut app), Some(0), "nothing to show while closed");
    let (w, h) = app.dlg.client();
    app.dlg.click(
        Rect::new(0, 0, w, h),
        Some(Hit::ToolBar(3)),
        reprisekit::selection::Mods::default(),
    );
    assert_eq!(spots(&mut app), Some(1));
}

#[test]
fn a_covered_file_dialog_lets_go_of_its_marquee() {
    use reprisekit::controls::filedlg::{DlgMode, Event as E, Fields, FileDlg, Hit};
    use reprisekit::controls::shellview;
    let fields = Fields {
        title: "Open".into(),
        accept_label: "Open".into(),
        filters: vec!["All Files (*.*)".into()],
        mode: DlgMode::Open,
        multiple: true,
    };
    let mut app = Picker {
        dlg: FileDlg::new(fields, vec![]),
        host: filedlg::Host::default(),
    };
    let (w, h) = app.dlg.client();
    let r = Rect::new(0, 0, w, h);
    let background = Some(Hit::Shell(shellview::Hit::Background));
    let press = |d: &mut FileDlg| d.click_at(r, background, Default::default(), (w / 2, h / 2));
    press(&mut app.dlg);
    assert!(matches!(app.dlg.release(), E::Redraw), "the band was held");
    press(&mut app.dlg);
    crate::Extended::cancel_pointer(&mut app, MAIN);
    assert!(matches!(app.dlg.release(), E::None), "nothing is held");
}

struct Kept {
    kept: (i32, i32),
    min: Option<(i32, i32)>,
    fixed: bool,
}

impl App for Kept {
    fn title(&self) -> String {
        String::new()
    }
    fn app_id(&self) -> String {
        String::new()
    }
    fn initial_size(&self) -> (i32, i32) {
        self.kept
    }
    fn event(&mut self, _: WinId, _: Event, _: &mut Ctx) -> Reply {
        Reply::default()
    }
    fn draw(&mut self, _: WinId, _: &mut Canvas, _: &Ctx) {}
}

impl crate::Extended for Kept {
    fn fixed(&self) -> bool {
        self.fixed
    }
    fn min_size(&self, _: WinId) -> Option<(i32, i32)> {
        self.min
    }
}

/// Kept's window, laid out at 100% and grown by its forms' own units.
struct AtHundred(Kept);

impl App for AtHundred {
    fn title(&self) -> String {
        String::new()
    }
    fn app_id(&self) -> String {
        String::new()
    }
    fn initial_size(&self) -> (i32, i32) {
        self.0.kept
    }
    fn event(&mut self, _: WinId, _: Event, _: &mut Ctx) -> Reply {
        Reply::default()
    }
    fn draw(&mut self, _: WinId, _: &mut Canvas, _: &Ctx) {}
}

impl crate::Extended for AtHundred {
    fn text_sized(&self) -> bool {
        false
    }
}

#[test]
fn a_program_gets_its_theme_at_the_text_size_unless_it_opts_out() {
    let kept = || Kept {
        kept: (100, 100),
        min: None,
        fixed: false,
    };
    let theme = Theme::default();
    let sized = crate::look::sized(theme.clone(), &kept(), 150);
    assert_eq!(sized, theme.with_text_size(150));
    let at_100 = crate::look::sized(theme.clone(), &AtHundred(kept()), 150);
    assert_eq!(at_100, theme);
}

#[test]
fn a_kept_size_under_the_minimum_opens_at_the_minimum() {
    let app = |kept, min, fixed| Kept { kept, min, fixed };
    let min = Some((544, 528));
    assert_eq!(
        opening_size(&app((760, 500), min, false)),
        ((760, 528), (544, 528))
    );
    assert_eq!(
        opening_size(&app((900, 700), min, false)),
        ((900, 700), (544, 528))
    );
    assert_eq!(
        opening_size(&app((50, 20), None, false)),
        (MIN_SIZE, MIN_SIZE)
    );
    assert_eq!(
        opening_size(&app((300, 200), min, true)),
        ((300, 200), (300, 200)),
        "a fixed window is pinned to its own size"
    );
}

#[test]
fn the_draw_scale_rounds_the_fraction_up_and_fits_max_side() {
    assert_eq!(draw_scale(Some(180), 1, (640, 480)), 2);
    assert_eq!(draw_scale(Some(150), 1, (640, 480)), 2);
    assert_eq!(draw_scale(Some(240), 1, (640, 480)), 2);
    assert_eq!(draw_scale(Some(120), 2, (640, 480)), 1, "the fraction wins");
    assert_eq!(draw_scale(None, 3, (640, 480)), 3);
    assert_eq!(draw_scale(None, 0, (640, 480)), 1);
    assert_eq!(
        draw_scale(None, 4, (MAX_SIDE / 2, 10)),
        2,
        "a side past MAX_SIDE"
    );
    assert_eq!(draw_scale(None, 4, (MAX_SIDE, 10)), 1);
}

/// A program at the text size has its forms theme as its own theme, the text grown once;
/// any other program grows its 100% theme for its forms.
#[test]
fn forms_grow_the_text_once() {
    let theme = Theme::default();
    let mut ctx = Ctx::new(
        theme.clone(),
        Rc::new(TextRenderer::load(&theme.fonts)),
        IconCache::new(IconTheme::load("test", &[])),
        Waker::noop(),
    )
    .with_size((40, 30))
    .with_text_size(150);
    let grown = reprisekit::theme::TextUnits::new(17, 11);
    assert_eq!(ctx.forms().fonts.size_px, 17);
    assert_eq!(ctx.forms().text, grown);
    ctx.theme = theme.with_text_size(150);
    assert_eq!(ctx.forms().fonts.size_px, 17);
    assert_eq!(ctx.forms().text, grown);
}

#[test]
fn a_flyout_draws_over_glass_only_where_offered_in_a_look_that_frames_flyouts() {
    use reprisekit::flyout::Backdrop;
    use reprisekit::interface::Interface;
    let ctx = |look, offered| {
        let theme = reprisekit::interfaces::theme_for(look);
        let mut ctx = Ctx::new(
            theme.clone(),
            Rc::new(TextRenderer::load(&theme.fonts)),
            IconCache::new(IconTheme::load("test", &[])),
            Waker::noop(),
        );
        ctx.blur_offered = offered;
        ctx.flyout_backdrop()
    };
    assert_eq!(ctx(Interface::Glass, true), Backdrop::Blurred);
    assert_eq!(ctx(Interface::Glass, false), Backdrop::None);
    assert_eq!(ctx(Interface::Classic, true), Backdrop::None);
}

#[test]
fn a_flyouts_blur_region_is_its_panels_border_in_rects_that_do_not_overlap() {
    let panel = Rect::new(10, 20, 100, 80);
    let rects = ring(panel, 8);
    let area: i32 = rects.iter().map(|r| r.width * r.height).sum();
    assert_eq!(area, 100 * 80 - 84 * 64);
    for (i, a) in rects.iter().enumerate() {
        assert!(
            !a.intersects(panel.inset(8)),
            "{a:?} keeps out of the inside"
        );
        assert!(
            rects[i + 1..].iter().all(|b| !a.intersects(*b)),
            "{a:?} overlaps"
        );
    }
    assert_eq!(ring(Rect::new(0, 0, 10, 10), 8), [Rect::new(0, 0, 10, 10)]);
}

#[test]
fn a_tool_window_frame_counts_as_moved_only_when_it_changes() {
    let theme = Theme::default();
    let mut ctx = Ctx::new(
        theme.clone(),
        Rc::new(TextRenderer::load(&theme.fonts)),
        IconCache::new(IconTheme::load("test", &[])),
        Waker::noop(),
    );
    let (fonts, colors) = (WinId::named("fonts"), WinId::named("colors"));
    let at = |x| Rect::new(x, 10, 200, 30);
    assert!(ctx.tool_frame_moved(fonts, at(0)), "the first frame");
    assert!(!ctx.tool_frame_moved(fonts, at(0)), "the same frame again");
    assert!(
        ctx.tool_frame_moved(colors, at(0)),
        "another window's frame"
    );
    assert!(ctx.tool_frame_moved(fonts, at(5)), "a moved frame");
    assert_eq!(
        ctx.child_over(fonts),
        Some(at(5)),
        "the moved frame replaces the first"
    );
    assert_eq!(ctx.tool_frames.len(), 2);
}

#[test]
fn a_moved_tool_window_frame_redraws_every_window() {
    let theme = Theme::default();
    let mut ctx = Ctx::new(
        theme.clone(),
        Rc::new(TextRenderer::load(&theme.fonts)),
        IconCache::new(IconTheme::load("test", &[])),
        Waker::noop(),
    );
    let fonts = WinId::named("fonts");
    let at = |x| Rect::new(x, 10, 200, 30);
    let mut dirty = [false; 3];
    tool_frame(&mut ctx, fonts, at(0), dirty.iter_mut());
    assert_eq!(dirty, [true; 3], "the first frame");
    dirty = [false; 3];
    tool_frame(&mut ctx, fonts, at(0), dirty.iter_mut());
    assert_eq!(dirty, [false; 3], "the same frame again");
    tool_frame(&mut ctx, fonts, at(5), dirty.iter_mut());
    assert_eq!(dirty, [true; 3], "a moved frame");
}

/// A fixed window held smaller than it asked draws its forms at the largest text that fits,
/// never above the text size nor below 100%.
#[test]
fn forms_within_take_the_largest_text_that_fits() {
    let theme = Theme::default();
    let ctx = Ctx::new(
        theme.with_text_size(200),
        Rc::new(TextRenderer::load(&theme.fonts)),
        IconCache::new(IconTheme::load("test", &[])),
        Waker::noop(),
    )
    .with_size((40, 30))
    .with_text_size(200);
    let size = (100, 50);
    assert_eq!(ctx.forms_within(size, (400, 400)).fonts.size_px, 22);
    let t = ctx.forms_within(size, (160, 400));
    assert_eq!(t.fonts.size_px, 17);
    assert_eq!(t.text.size(size), (155, 77));
    assert_eq!(reprisekit::theme::TextUnits::new(18, 11).size(size).0, 164);
    assert_eq!(ctx.forms_within(size, (50, 50)).fonts.size_px, 11);
}

/// A text-sized program's theme is already at 150%: its form units, and the px a form drawn
/// at them hit-tests with, grow the 100% font once.
#[test]
fn a_text_sized_theme_grows_form_units_once() {
    let theme = Theme::default();
    let ctx = Ctx::new(
        theme.with_text_size(150),
        Rc::new(TextRenderer::load(&theme.fonts)),
        IconCache::new(IconTheme::load("test", &[])),
        Waker::noop(),
    )
    .with_size((40, 30))
    .with_text_size(150);
    assert_eq!(ctx.base_px(), 11);
    assert_eq!(ctx.form_units(), reprisekit::theme::TextUnits::new(17, 11));
    assert_eq!(ctx.form_units().px(ctx.base_px()), 17);
}

#[test]
fn a_window_at_scale_2_paints_glass_parts_at_2() {
    use reprisekit::interface::Interface;
    use reprisekit::look::widgets::draw_close_box;
    use reprisekit::raster::{Canvas, Rect};
    let theme = reprisekit::interfaces::theme_for(Interface::Glass);
    let mut ctx = Ctx::new(
        theme.clone(),
        Rc::new(TextRenderer::load(&theme.fonts)),
        IconCache::new(IconTheme::load("test", &[])),
        Waker::noop(),
    )
    .with_size((40, 30));
    let r = Rect::new(5, 4, 30, 20);
    let mut program = Canvas::with_scale(40, 30, 2);
    ctx.at_scale(2, |ctx| draw_close_box(&mut program, &ctx.theme.paint(), r));
    let two = theme.scaled(2);
    let mut compositor = Canvas::new(80, 60);
    draw_close_box(&mut compositor, &two.paint(), r.scaled(2));
    assert!(
        program.pixels == compositor.pixels,
        "the program's device pixels are the compositor's"
    );
    let mut blocks = Canvas::with_scale(40, 30, 2);
    draw_close_box(&mut blocks, &theme.paint(), r);
    assert!(
        program.pixels != blocks.pixels,
        "not the scale-1 part in 2x2 blocks"
    );
    let split = (0..30_usize).any(|y| {
        (0..40).any(|x| {
            let at = |dx: usize, dy: usize| program.pixels[(2 * y + dy) * 80 + 2 * x + dx];
            [at(1, 0), at(0, 1), at(1, 1)]
                .iter()
                .any(|&p| p != at(0, 0))
        })
    });
    assert!(split, "some 2x2 block of device px is not one colour");
    assert!(ctx.theme.look == theme.look, "the scale-1 look is back");
}

#[test]
fn a_window_at_scale_2_paints_the_blue_status_bar_at_2() {
    use reprisekit::interface::Interface;
    use reprisekit::look::widgets::statusbar::draw_bar;
    use reprisekit::raster::{Canvas, Rect};
    let theme = reprisekit::interfaces::theme_for(Interface::Blue);
    let mut ctx = Ctx::new(
        theme.clone(),
        Rc::new(TextRenderer::load(&theme.fonts)),
        IconCache::new(IconTheme::load("test", &[])),
        Waker::noop(),
    )
    .with_size((120, 30));
    let r = Rect::new(0, 8, 120, 22);
    let mut program = Canvas::with_scale(120, 30, 2);
    ctx.at_scale(2, |ctx| draw_bar(&mut program, &ctx.theme.paint(), r));
    let mut compositor = Canvas::new(240, 60);
    draw_bar(&mut compositor, &theme.scaled(2).paint(), r.scaled(2));
    assert!(
        program.pixels == compositor.pixels,
        "the program's device pixels are the compositor's"
    );
    let mut blocks = Canvas::with_scale(120, 30, 2);
    draw_bar(&mut blocks, &theme.paint(), r);
    assert!(
        program.pixels != blocks.pixels,
        "not the scale-1 bar in 2x2 blocks"
    );
}

#[test]
fn a_modal_child_gates_input_but_not_the_flyout() {
    let key = Event::Pointer(PointerInput::Leave);
    assert!(input_blocked(
        &key,
        Some(WinId::named("error")),
        MAIN,
        false
    ));
    assert!(!input_blocked(
        &key,
        Some(WinId::named("error")),
        WinId::named("error"),
        false
    ));
    assert!(
        !input_blocked(
            &key,
            Some(WinId::named("error")),
            WinId::named("flyout"),
            true
        ),
        "a flyout covers the modal child, so it must still take input"
    );
    assert!(!input_blocked(
        &Event::Resized,
        Some(WinId::named("error")),
        MAIN,
        false
    ));
    assert!(!input_blocked(&key, None, MAIN, false));
}

#[test]
fn a_close_request_under_a_modal_child_is_dropped_and_one_on_the_child_arrives() {
    const SHEET: WinId = WinId::named("sheet");
    const ADVANCED: WinId = WinId::named("advanced");
    let parent = |w: WinId| match w {
        ADVANCED => Some(SHEET),
        _ => Some(MAIN),
    };
    let slots = [(MAIN, false), (SHEET, false), (ADVANCED, true)];
    let close = Event::CloseRequest;
    for win in [MAIN, SHEET] {
        let modal = modal_over(win, false, slots.into_iter(), parent);
        assert_eq!(modal, Some(ADVANCED), "the box gates {win:?}");
        assert!(input_blocked(&close, modal, win, false));
    }
    let modal = modal_over(ADVANCED, false, slots.into_iter(), parent);
    assert!(!input_blocked(&close, modal, ADVANCED, false));
    assert!(
        !input_blocked(&close, Some(ADVANCED), WinId::named("flyout"), true),
        "the compositor takes a flyout away under the box too"
    );
    let free = [(MAIN, false), (SHEET, false)];
    let modal = modal_over(SHEET, false, free.into_iter(), parent);
    assert!(!input_blocked(&close, modal, SHEET, false));
}

#[test]
fn a_progress_box_takes_input_beside_a_box_over_its_parent_and_not_under_its_own() {
    const PROGRESS: WinId = WinId::named("progress");
    const SHEET: WinId = WinId::named("sheet");
    const FAILED: WinId = WinId::named("failed");
    const OWN: WinId = WinId::named("own");
    let parent = |w: WinId| match w {
        OWN => Some(PROGRESS),
        _ => Some(MAIN),
    };
    assert!(stands_beside(Caption::Prompt, false));
    assert!(!stands_beside(Caption::Prompt, true), "a modal box blocks");
    assert!(!stands_beside(Caption::Help, false), "a sheet is gated");
    assert!(!stands_beside(Caption::Window, false));

    let slots = [
        (MAIN, false),
        (PROGRESS, false),
        (SHEET, false),
        (FAILED, true),
    ];
    let modal = modal_over(PROGRESS, true, slots.into_iter(), parent);
    assert_eq!(modal, None, "the box over the main window leaves it free");
    for ev in [Event::Pointer(PointerInput::Leave), Event::CloseRequest] {
        assert!(
            !input_blocked(&ev, modal, PROGRESS, false),
            "{ev:?} arrives"
        );
    }
    for win in [MAIN, SHEET] {
        assert_eq!(
            modal_over(win, false, slots.into_iter(), parent),
            Some(FAILED),
            "the box still gates {win:?}"
        );
    }

    let own = [
        (MAIN, false),
        (PROGRESS, false),
        (FAILED, true),
        (OWN, true),
    ];
    assert_eq!(
        modal_over(PROGRESS, true, own.into_iter(), parent),
        Some(OWN),
        "a box over the progress box gates it"
    );
}

#[test]
fn a_modal_child_asks_the_compositor_for_modality_and_a_plain_one_does_not() {
    assert_eq!(modality(false, true), Some(true), "a new modal child");
    assert_eq!(modality(false, false), None, "a new plain child");
    assert_eq!(modality(true, true), None, "a kept modal child asks once");
    assert_eq!(modality(true, false), Some(false), "a box turned plain");
}

#[test]
fn a_child_whose_parent_window_leaves_is_asked_to_close_once() {
    const SHEET: WinId = WinId::named("sheet");
    const ADVANCED: WinId = WinId::named("advanced");
    const FIND: WinId = WinId::named("find");
    let parent = |w: WinId| match w {
        ADVANCED => Some(SHEET),
        _ => Some(MAIN),
    };
    let open = [MAIN, FIND, SHEET, ADVANCED];
    let left = [MAIN, FIND, ADVANCED];
    assert_eq!(orphaned(&open, &left, parent), vec![ADVANCED]);
    assert!(
        orphaned(&left, &left, parent).is_empty(),
        "asked once, while its parent stays gone"
    );
    assert!(
        orphaned(&open, &[MAIN, FIND], parent).is_empty(),
        "the box left with its sheet"
    );
    let moved = |w: WinId| (w != MAIN).then_some(MAIN);
    assert!(
        orphaned(&open, &left, moved).is_empty(),
        "the box moved over the main window as the sheet left"
    );
}

#[test]
fn a_hidden_main_window_orphans_none_of_its_children() {
    const PROGRESS: WinId = WinId::named("progress");
    const FAILED: WinId = WinId::named("failed");
    let parent = |w: WinId| (w != MAIN).then_some(MAIN);
    assert!(orphaned(&[MAIN, PROGRESS, FAILED], &[PROGRESS, FAILED], parent).is_empty());
}

#[test]
fn only_the_windows_a_reply_draws_again_are_read_again() {
    let none = Reply::none();
    assert!(!redraws(&none, MAIN, MAIN), "a reply that draws nothing");
    let own = Reply::redraw();
    assert!(redraws(&own, WinId::named("dlg"), WinId::named("dlg")));
    assert!(!redraws(&own, WinId::named("dlg"), MAIN), "another window");
    let named = Reply {
        redraw_wins: vec![MAIN],
        ..Reply::none()
    };
    assert!(redraws(&named, WinId::named("dlg"), MAIN));
    assert!(!redraws(&named, WinId::named("dlg"), WinId::named("dlg")));
    let all = Reply {
        redraw_all: true,
        ..Reply::none()
    };
    assert!(redraws(&all, WinId::named("dlg"), MAIN));
}

#[test]
fn a_file_uri_names_a_local_absolute_path_only() {
    let list = b"file:///tmp/a%20b\r\nfile://localhost/etc/x\r\nfile://LOCALHOST/y\r\n\
        file://other/etc/passwd\r\nfile://host\r\nfile:relative\r\n";
    assert_eq!(
        reprisefs::fileclip::decode(URI_LIST, list).paths,
        vec![
            PathBuf::from("/tmp/a b"),
            PathBuf::from("/etc/x"),
            PathBuf::from("/y")
        ]
    );
}

#[test]
fn a_modal_child_refuses_drags_over_the_windows_behind_it() {
    let enter = Event::DragEnter {
        x: 0,
        y: 0,
        offered: Offered::default(),
        source: Actions::ALL,
        action: None,
        own: false,
    };
    let motion = Event::DragMotion {
        x: 0,
        y: 0,
        action: None,
    };
    assert!(input_blocked(
        &enter,
        Some(WinId::named("error")),
        MAIN,
        false
    ));
    assert!(input_blocked(
        &motion,
        Some(WinId::named("error")),
        MAIN,
        false
    ));
    let drop = Event::DragDrop {
        x: 0,
        y: 0,
        data: Dropped::Text(String::new()),
        action: DragAction::Copy,
        source: Actions::ALL,
        drop: crate::DropId(0),
    };
    assert!(input_blocked(
        &drop,
        Some(WinId::named("error")),
        MAIN,
        false
    ));
    assert!(!input_blocked(
        &enter,
        Some(WinId::named("error")),
        WinId::named("error"),
        false
    ));
    assert!(!input_blocked(
        &Event::DragLeave { landed: None },
        Some(WinId::named("error")),
        MAIN,
        false
    ));
}

#[test]
fn the_newest_modal_child_is_the_one_that_gates() {
    let slots = [
        (MAIN, false),
        (WinId::named("open"), true),
        (WinId::named("find"), false),
        (WinId::named("error"), true),
    ];
    assert_eq!(top_modal(slots.into_iter()), Some(WinId::named("error")));
    assert_eq!(
        top_modal(slots[..3].iter().copied()),
        Some(WinId::named("open"))
    );
    assert_eq!(top_modal([(MAIN, false)].into_iter()), None);
}

#[test]
fn a_modal_child_gates_only_the_windows_it_sits_over() {
    const CONFIRM: WinId = WinId::named("confirm");
    const SECOND: WinId = WinId::named("second");
    let parent = |w: WinId| match w {
        CONFIRM => Some(SECOND),
        SECOND => None,
        _ => Some(MAIN),
    };
    assert_eq!(
        root_of(WinId::named("confirm"), parent),
        WinId::named("second")
    );
    assert_eq!(root_of(WinId::named("find"), parent), MAIN);
    assert_eq!(root_of(MAIN, parent), MAIN);
    let slots = [
        (MAIN, false),
        (WinId::named("second"), false),
        (WinId::named("confirm"), true),
    ];
    assert_eq!(modal_over(MAIN, false, slots.into_iter(), parent), None);
    assert_eq!(
        modal_over(WinId::named("second"), false, slots.into_iter(), parent),
        Some(WinId::named("confirm"))
    );
    assert_eq!(
        modal_over(WinId::named("confirm"), false, slots.into_iter(), parent),
        Some(WinId::named("confirm"))
    );
}

#[test]
fn a_modal_child_covers_the_windows_it_newly_gates() {
    const LAYOUT: WinId = WinId::named("layout");
    const ERROR: WinId = WinId::named("error");
    let free = [(MAIN, None), (LAYOUT, None)];
    let boxed = [(MAIN, Some(ERROR)), (LAYOUT, Some(ERROR)), (ERROR, None)];
    assert_eq!(newly_covered(&free, &boxed), vec![MAIN, LAYOUT]);
    let dialog = [(MAIN, Some(LAYOUT)), (LAYOUT, None)];
    assert_eq!(
        newly_covered(&dialog, &boxed),
        vec![LAYOUT],
        "the main window was gated already"
    );
    assert!(newly_covered(&boxed, &dialog).is_empty(), "the box closed");
    assert!(newly_covered(&boxed, &boxed).is_empty());
}

#[test]
fn a_child_waits_for_its_parents_first_frame() {
    assert_eq!(placement(Some(MAIN), Some(false)), Placement::Wait);
    assert_eq!(placement(Some(MAIN), Some(true)), Placement::Under(MAIN));
    assert_eq!(
        placement(Some(MAIN), None),
        Placement::Alone,
        "a hidden main window parents nothing"
    );
    assert_eq!(placement(None, Some(false)), Placement::Alone);
}

#[test]
fn a_child_opened_while_the_main_window_is_hidden_goes_under_it_once_it_maps() {
    let set = None;
    assert_eq!(
        reparent_to(set, Some(MAIN), None),
        None,
        "hidden: it stays unparented, with no request"
    );
    assert_eq!(
        reparent_to(set, Some(MAIN), Some(false)),
        None,
        "shown, not mapped yet"
    );
    let set = reparent_to(set, Some(MAIN), Some(true)).expect("mapped: it moves");
    assert_eq!(set, Some(MAIN));
    assert_eq!(
        reparent_to(set, Some(MAIN), Some(true)),
        None,
        "under it already"
    );
    assert_eq!(
        reparent_to(set, None, None),
        Some(None),
        "no parent wanted: unparented"
    );
}

#[test]
fn numbered_window_ids_never_meet_named_ones() {
    assert_eq!(window_id(3), window_id(3));
    assert_ne!(window_id(3), window_id(4));
    assert_ne!(window_id(0), MAIN);
}

#[test]
fn reply_merge_joins_the_windows_to_redraw_and_tick_and_keeps_the_first_raise() {
    let first = Reply {
        redraw_wins: vec![WinId::named("a")],
        tick_wins: vec![WinId::named("a")],
        raise: Some(WinId::named("a")),
        ..Default::default()
    };
    let then = Reply {
        redraw_wins: vec![WinId::named("b")],
        tick_wins: vec![WinId::named("b")],
        raise: Some(WinId::named("b")),
        ..Default::default()
    };
    let merged = first.and(then);
    assert_eq!(merged.redraw_wins, [WinId::named("a"), WinId::named("b")]);
    assert_eq!(merged.tick_wins, [WinId::named("a"), WinId::named("b")]);
    assert_eq!(merged.raise, Some(WinId::named("a")));
}

#[test]
fn a_flyout_is_made_dropped_or_left() {
    let f = Flyout {
        id: WinId::named("flyout"),
        at: (10, 20),
        title: "Volume".into(),
        panel: None,
        by_key: false,
    };
    assert_eq!(
        flyout_wanted(Some(f.clone()), None),
        (None, Some(f.clone()))
    );
    assert_eq!(
        flyout_wanted(None, Some(WinId::named("flyout"))),
        (Some(WinId::named("flyout")), None)
    );
    assert_eq!(
        flyout_wanted(Some(f.clone()), Some(WinId::named("flyout"))),
        (None, None)
    );
    let g = Flyout {
        id: WinId::named("other"),
        at: (0, 0),
        title: "Other".into(),
        panel: None,
        by_key: false,
    };
    assert_eq!(
        flyout_wanted(Some(g.clone()), Some(WinId::named("flyout"))),
        (Some(WinId::named("flyout")), Some(g))
    );
}

#[test]
fn a_flyout_shows_its_keyboard_cues_after_a_key_or_a_tray_click_by_key() {
    use reprisekit::cues::Cues;
    assert_eq!(
        flyout_cues(false, false),
        Cues::NONE,
        "opened by the pointer"
    );
    assert_eq!(
        flyout_cues(true, false),
        Cues::ALL,
        "the last input here a key"
    );
    assert_eq!(
        flyout_cues(false, true),
        Cues::ALL,
        "the tray click came by key"
    );
}

#[test]
fn the_flyout_goes_on_the_output_under_its_point() {
    let outputs = [(0, 0, 1920, 1080), (1920, 0, 1280, 1024)];
    let (i, p) = FlyoutPoint::place(&outputs, (2000, 1000));
    assert_eq!((i, p.anchor((1280, 1024))), (Some(1), (80, 1000)));
    let (i, p) = FlyoutPoint::place(&outputs, (5, 1079));
    assert_eq!((i, p.anchor((1920, 1080))), (Some(0), (5, 1079)));
    let below = [(0, 0, 1920, 1080), (0, 1080, 1920, 1080)];
    let (i, p) = FlyoutPoint::place(&below, (100, 1110));
    assert_eq!((i, p.anchor((1920, 1080))), (Some(1), (100, 30)));
    let left = [(-1920, -1080, 1920, 1080)];
    assert_eq!(FlyoutPoint::place(&left, Flyout::UNDER_POINTER).0, None);
}

#[test]
fn a_flyout_point_on_no_known_output_moves_into_the_output_it_enters() {
    let (i, mut p) = FlyoutPoint::place(&[], (2000, 1050));
    assert_eq!((i, p.anchor((1280, 1024))), (None, (2000, 1050)));
    assert!(
        p.entered((1920, 0), (1280, 1080)),
        "the first output entered places it"
    );
    assert_eq!(p.anchor((1280, 1080)), (80, 1050));
    assert!(!p.entered((0, 0), (1920, 1080)), "a later enter leaves it");
    assert_eq!(p.anchor((1280, 1080)), (80, 1050));
}

#[test]
fn a_flyouts_point_keeps_its_place_on_the_taskbar_when_the_output_changes_size() {
    let tray = FlyoutPoint::on_output((1727, 1057), (1920, 1080));
    assert_eq!(
        tray.anchor((960, 540)),
        (767, 517),
        "as far from the bottom right corner at scale 2"
    );
    assert_eq!(
        tray.anchor((1920, 1080)),
        (1727, 1057),
        "and back at scale 1"
    );
    let top = FlyoutPoint::on_output((40, 25), (1920, 1080));
    assert_eq!(
        top.anchor((960, 540)),
        (40, 25),
        "a top bar's start keeps the top left corner"
    );
    let near = FlyoutPoint::on_output((900, 25), (1920, 1080));
    assert_eq!(
        near.anchor((768, 432)),
        (767, 25),
        "a shrink keeps it inside the canvas"
    );
    assert_eq!(near.anchor((960, 540)), (900, 25));
    assert_eq!(
        near.anchor((1920, 1080)),
        (900, 25),
        "a round trip lands where it opened"
    );
}

#[test]
fn a_configure_at_a_new_size_moves_the_flyouts_anchor_for_the_program() {
    let mut ctx = Ctx::new(
        Theme::default(),
        TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
        IconCache::new(IconTheme::load("test", &[])),
        crate::Waker::noop(),
    );
    assert_eq!(ctx.anchor(), (0, 0), "no flyout");
    ctx.flyout = Some(FlyoutPoint::on_output((1727, 1057), (1920, 1080)));
    ctx.size = (1920, 1080);
    assert_eq!(ctx.anchor(), (1727, 1057));
    ctx.size = (960, 540);
    assert_eq!(
        ctx.anchor(),
        (767, 517),
        "the size the program is handed moves it"
    );
}

#[test]
fn a_size_the_program_picked_outlasts_a_repeated_configure() {
    let remembered = (Some(400), Some(300));
    assert_eq!(
        configured_size((200, 300), remembered, (None, None), false, false),
        ((400, 300), false)
    );
    assert_eq!(
        configured_size((296, 300), remembered, remembered, true, false),
        ((296, 300), true)
    );
    assert_eq!(
        configured_size((296, 300), remembered, remembered, true, true),
        ((400, 300), false)
    );
    assert_eq!(
        configured_size((296, 300), (Some(500), Some(300)), remembered, true, false),
        ((500, 300), false)
    );
    assert_eq!(
        configured_size((296, 300), (None, None), (None, None), true, false),
        ((296, 300), true)
    );
}

/// A text size change refits an open window: a fixed one to the size its program asks
/// for; a resizable one at its program's pick to the size the program picks now, larger
/// or smaller; one the user sized keeps its size, held to at least its new minimum.
#[test]
fn an_open_window_takes_what_its_program_asks() {
    assert_eq!(
        regrown((398, 424), None, (398, 424), Some((597, 636)), None),
        ((597, 636), None)
    );
    assert_eq!(
        regrown((900, 700), None, (816, 792), None, None),
        ((900, 792), Some((900, 700)))
    );
    assert_eq!(
        regrown((900, 900), None, (816, 792), None, None),
        ((900, 900), None)
    );
    assert_eq!(
        regrown((1088, 1000), None, (544, 528), None, Some((760, 680))),
        ((760, 680), None),
        "a picked size shrinks back"
    );
    assert_eq!(
        regrown((760, 680), None, (1088, 1056), None, Some((1088, 1056))),
        ((1088, 1056), None),
        "and grows"
    );
}

/// Settings on a 1920x1080 screen, sized by hand to 996x576. It picks 948x532 at 100% and
/// 1088x1056 at 200%, where the taller taskbar lowers its bounds to 976.
#[test]
fn a_size_the_user_gave_comes_back_when_the_text_size_does() {
    let (min100, min150, min200) = ((544, 528), (816, 764), (1088, 1002));
    let ask = |w, h| (Some(w), Some(h));
    let at100 = Fit {
        size: (996, 576),
        picked: (948, 532),
        bounds: Some((1904, 1002)),
        asked: ask(996, 576),
        own: false,
        left: None,
        given: None,
        held: (false, false),
        stated: false,
        text: 100,
    };
    let at200 = at100.refitted(min200, None, Some((1088, 1056)), 200);
    assert_eq!(at200.size, (1088, 1002));
    let at200 = at200.configured(ask(996, 576), Some((1904, 976)), false, false);
    assert_eq!(
        at200.size,
        (1088, 976),
        "the taller taskbar's bounds hold it"
    );
    let at200 = at200.configured(ask(1088, 976), None, false, false);
    assert_eq!(at200.size, (1088, 976));

    let back = at200.refitted(min100, None, Some((948, 532)), 100);
    assert_eq!(
        back.size,
        (996, 576),
        "100% gives back the size the user gave"
    );
    let back = back.configured(ask(1088, 976), Some((1904, 1002)), false, false);
    assert_eq!(back.size, (996, 576));
    assert_eq!(back.given, None);

    let at150 = at100.refitted(min150, None, Some((948, 532)), 150);
    assert_eq!(at150.size, (996, 764));
    let at200 = at150.refitted(min200, None, None, 200);
    assert_eq!(at200.refitted(min150, None, None, 150).size, (996, 764));
    assert_eq!(at200.refitted(min100, None, None, 100).size, (996, 576));

    let dragged = at200.configured(ask(1200, 990), None, true, false);
    assert_eq!(
        dragged.given, None,
        "a resize drag gives the window a new size"
    );
    assert_eq!(dragged.refitted(min100, None, None, 100).size, (1200, 990));
}

/// Network Connections opens at 784x458, the frame the compositor kept, where it picks 792x470
/// at 100% and 1584x940 at 200%.
#[test]
fn a_size_the_compositor_gave_scales_with_the_text_size_and_comes_back() {
    let opened = Fit {
        size: (792, 470),
        picked: (792, 470),
        bounds: None,
        asked: (None, None),
        own: false,
        left: None,
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    };
    let kept = opened.configured((Some(784), Some(458)), Some((1904, 1002)), false, false);
    assert!(!kept.at_pick());
    let min = (313, 1);
    let at200 = kept.refitted(min, None, Some((1584, 940)), 200);
    assert_eq!(
        at200.size,
        (1568, 916),
        "twice the kept size, short of the pick"
    );
    let at150 = kept.refitted(min, None, Some((1188, 705)), 150);
    assert_eq!(at150.size, (1176, 687));
    let back = at200.refitted(min, None, Some((792, 470)), 100);
    assert_eq!(back.size, (784, 458), "the kept size again");
    assert_eq!(back.given, None);
    let past = kept.refitted(min, None, Some((1000, 600)), 200);
    assert_eq!(
        past.size,
        (1000, 600),
        "the pick, under twice the kept size"
    );
}

/// Notepad, sized by hand to 953x639, picks 568x328 at 100% and 852x492 at 150%: larger than both
/// picks, it keeps its size at 150%.
#[test]
fn a_size_another_text_size_left_alone_is_still_the_one_given_at_the_first() {
    let given = Fit {
        size: (953, 639),
        picked: (568, 328),
        bounds: Some((1520, 780)),
        asked: (Some(953), Some(639)),
        own: false,
        left: None,
        given: None,
        held: (false, false),
        stated: false,
        text: 100,
    };
    let at150 = given.refitted((1, 1), None, Some((852, 492)), 150);
    assert_eq!(at150.size, (953, 639));
    let back = at150.refitted((1, 1), None, Some((568, 328)), 100);
    assert_eq!((back.size, back.given), ((953, 639), None));
    let at200 = at150.refitted((1, 1), None, Some((1136, 656)), 200);
    assert_eq!(at200.size, (1136, 656), "scaled from 100%, not from 150%");
}

/// Settings opened at the 834x765 it kept and sized by hand to 559x562. At 150% it comes to
/// 834x765 again, held inside the bounds.
#[test]
fn a_given_size_that_scales_onto_the_pick_still_comes_back() {
    let given = Fit {
        size: (559, 562),
        picked: (834, 765),
        bounds: Some((1520, 786)),
        asked: (Some(559), Some(562)),
        own: false,
        left: None,
        given: None,
        held: (false, false),
        stated: false,
        text: 100,
    };
    let bounds = Some((1520, 765));
    let at150 = given.refitted((834, 786), None, Some((834, 786)), 150);
    let at150 = at150.configured(given.asked, bounds, false, false);
    assert_eq!(at150.size, (834, 765));
    assert!(!at150.at_pick());
    let back = at150.refitted((556, 562), None, Some((834, 765)), 100);
    assert_eq!(back.size, (559, 562));
}

/// Notepad, made taller by hand, at its 568 pick across. At 150% the taller taskbar changes the
/// bounds.
#[test]
fn a_side_left_at_its_pick_keeps_its_scaled_length_under_new_bounds() {
    let given = Fit {
        size: (568, 639),
        picked: (568, 328),
        bounds: Some((1520, 786)),
        asked: (Some(568), Some(639)),
        own: false,
        left: None,
        given: None,
        held: (true, false),
        stated: false,
        text: 100,
    };
    let at150 = given.refitted((1, 1), None, Some((852, 492)), 150);
    assert_eq!(at150.size, (852, 639));
    let at150 = at150.configured(given.asked, Some((1520, 765)), false, false);
    assert_eq!(at150.size, (852, 639));
    let back = at150.refitted((1, 1), None, Some((568, 328)), 100);
    assert_eq!((back.size, back.held), ((568, 639), (true, false)));
}

/// A window is at its program's pick until the user or the compositor gives a side another
/// length.
#[test]
fn a_window_is_at_its_pick_until_sized_otherwise() {
    let opened = explorer_opened();
    assert!(opened.at_pick());
    let held = opened.configured((None, None), SCALE1, false, false);
    assert_eq!(held.size, (1904, 1002));
    assert!(held.at_pick());
    let sized = held.configured((Some(1200), Some(1000)), None, false, false);
    assert!(!sized.at_pick());
}

// Explorer's Glass bounds on a 1920x1080 screen at output scale 1 and 2.
const SCALE1: Option<(i32, i32)> = Some((1904, 1002));
const SCALE2: Option<(i32, i32)> = Some((944, 462));

/// An Explorer window that picks 1912x1016 and has heard no configure yet.
fn explorer_opened() -> Fit {
    Fit {
        size: (1912, 1016),
        picked: (1912, 1016),
        bounds: None,
        asked: (None, None),
        own: false,
        left: None,
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    }
}

/// Explorer opens at the 944x462 the compositor remembers. At output scale 2 its bounds are
/// 944x462 too, which it fits exactly; back at scale 1 it stays 944x462.
#[test]
fn a_size_the_bounds_only_came_to_meet_stays_when_they_grow_back() {
    let ask = (Some(944), Some(462));
    let opened = explorer_opened().configured(ask, SCALE1, false, false);
    assert_eq!(opened.size, (944, 462));
    let at2 = opened.configured(ask, SCALE2, false, false);
    assert_eq!(at2.size, (944, 462));
    assert!(!at2.at_pick(), "944x462 is the compositor's, not the pick");
    let back = at2.configured(ask, SCALE1, false, false);
    assert_eq!(back.size, (944, 462));
}

/// The user sized Explorer to 1000x600. At output scale 2 the compositor asks the 944x462 its
/// bounds hold, which a text size change there leaves; back at scale 1 it asks 1000x600 again.
#[test]
fn a_size_the_bounds_cut_stays_the_users() {
    let ask = |w, h| (Some(w), Some(h));
    let sized = explorer_opened().configured(ask(1000, 600), SCALE1, false, false);
    let cut = sized.configured(ask(944, 462), SCALE2, false, false);
    assert_eq!(cut.size, (944, 462));
    assert!(!cut.at_pick(), "944x462 is the bounds', not the pick");
    let refit = cut.refitted((544, 300), None, Some((1088, 1056)), 100);
    assert_eq!(refit.size, (944, 462));
    assert_eq!(refit.picked, (1912, 1016));
    let back = refit.configured(ask(1000, 600), SCALE1, false, false);
    assert_eq!(back.size, (1000, 600));

    let repeated = sized.configured(ask(1000, 600), SCALE2, false, false);
    assert_eq!(repeated.size, (944, 462));
    let back = repeated.configured(ask(1000, 600), SCALE1, false, false);
    assert_eq!(
        back.size,
        (944, 462),
        "944x462 under a repeated ask, not 1904x1002"
    );
}

/// Explorer opened at output scale 2 is cut to the 944x462 bounds at its pick, and grows to the
/// 1904x1002 the scale 1 bounds hold once they come.
#[test]
fn a_window_cut_at_its_pick_follows_the_bounds_back() {
    let ask = (Some(944), Some(462));
    let at2 = explorer_opened().configured(ask, SCALE2, false, false);
    assert!(at2.at_pick());
    let back = at2.configured(ask, SCALE1, false, false);
    assert_eq!(back.size, (1904, 1002));
    let again = back.configured((Some(1904), Some(1002)), SCALE2, false, false);
    assert_eq!(again.size, (944, 462));
}

/// `fit` follows its pick: Classic's larger bounds grow it to the whole 1912x1016 pick, and a
/// text size change gives it the program's new pick held inside the bounds.
fn assert_follows_its_pick(fit: Fit) {
    assert!(fit.at_pick());
    let grown = fit.configured(fit.asked, Some((1912, 1016)), false, false);
    assert_eq!(grown.size, (1912, 1016));
    let refit = fit.refitted((544, 528), None, Some((1088, 1056)), 100);
    assert_eq!(refit.size, (1088, 1002));
}

/// Explorer held at its pick by the 1904x1002 bounds is maximized, then restored to the size
/// it had, or by a 0x0 ask; a window the user sized stays theirs.
#[test]
fn maximize_and_restore_leave_a_window_at_its_pick() {
    let ask = |w, h| (Some(w), Some(h));
    let held = explorer_opened().configured((None, None), SCALE1, false, false);
    assert_follows_its_pick(held);
    let maxed = held.configured(ask(1920, 1010), SCALE1, false, true);
    assert!(maxed.at_pick());
    let restored = maxed.configured(ask(1904, 1002), SCALE1, false, false);
    assert_eq!(restored.size, (1904, 1002));
    assert_follows_its_pick(restored);
    let unasked = maxed.configured((None, None), SCALE1, false, false);
    assert_eq!(unasked.size, (1904, 1002));
    assert_follows_its_pick(unasked);

    let sized = held.configured(ask(1000, 600), SCALE1, false, false);
    let restored = (sized.configured(ask(1920, 1010), SCALE1, false, true)).configured(
        ask(1000, 600),
        SCALE1,
        false,
        false,
    );
    assert!(!restored.at_pick());
    let grown = restored.configured(restored.asked, Some((1912, 1016)), false, false);
    assert_eq!(grown.size, (1000, 600));
}

/// Explorer held at its pick is snapped to the left half and back.
#[test]
fn snap_and_unsnap_leave_a_window_at_its_pick() {
    let ask = |w, h| (Some(w), Some(h));
    let held = explorer_opened().configured((None, None), SCALE1, false, false);
    let snapped = held.configured(ask(944, 1002), SCALE1, false, true);
    assert_eq!(snapped.size, (944, 1002));
    assert!(snapped.at_pick());
    let unsnapped = snapped.configured(ask(1904, 1002), SCALE1, false, false);
    assert_follows_its_pick(unsnapped);
}

/// Explorer snapped to the left half hears new bounds while its zone stays: it keeps the
/// zone's size, and still follows its pick once unsnapped.
#[test]
fn a_snapped_window_keeps_its_zone_size_when_the_bounds_change() {
    let ask = |w, h| (Some(w), Some(h));
    let held = explorer_opened().configured((None, None), SCALE1, false, false);
    let snapped = held.configured(ask(944, 1002), SCALE1, false, true);
    let rebounded = snapped.configured(ask(944, 1002), Some((1912, 1016)), false, true);
    assert_eq!(rebounded.size, (944, 1002));
    assert!(rebounded.at_pick());
    let unsnapped = rebounded.configured(ask(1904, 1002), SCALE1, false, false);
    assert_follows_its_pick(unsnapped);
}

/// A program asks for another minimum while its window is snapped or full screen, and then not.
#[test]
fn a_snapped_window_keeps_its_zone_size_when_its_minimum_changes() {
    let ask = |w, h| (Some(w), Some(h));
    let held = explorer_opened().configured((None, None), SCALE1, false, false);
    let snapped = held.configured(ask(944, 1002), SCALE1, false, true);
    let more = snapped.refitted((240, 280), None, Some((1912, 1016)), 100);
    assert_eq!(more.size, (944, 1002));
    let less = more.refitted((120, 60), None, Some((1912, 1016)), 100);
    assert_eq!(less.size, (944, 1002));
    let unsnapped = less.configured(ask(1904, 1002), SCALE1, false, false);
    assert_follows_its_pick(unsnapped);
}

/// A fixed 800x680 window was asked 600x400 inside its 680x465 bounds. Its new 817x700 pick
/// is cut to the bounds and held there, so larger bounds give it all.
#[test]
fn a_new_pick_cut_by_the_bounds_is_held() {
    let ask = |w, h| (Some(w), Some(h));
    let cut = (680, 465);
    let given = Fit {
        size: (800, 680),
        picked: (800, 680),
        bounds: None,
        asked: (None, None),
        own: false,
        left: None,
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    }
    .configured(ask(600, 400), Some(cut), false, false);
    assert!(!given.at_pick());
    let barred = given.refitted(cut, Some(cut), Some((817, 700)), 100);
    assert_eq!(barred.size, cut);
    assert!(barred.at_pick());
    let grown = barred.configured(ask(680, 465), Some((1904, 1002)), false, false);
    assert_eq!(grown.size, (817, 700));
}

/// Settings sized by the compositor at 952x528 grows to its 200% minimum under the old
/// bounds, then hears the smaller ones the taller caption and taskbar leave.
#[test]
fn a_window_grown_past_new_bounds_is_held_inside_them() {
    let (pick, now) = ((760, 680), Some((1912, 990)));
    assert_eq!(
        rebounded((1088, 1016), pick, (false, false), now),
        (1088, 990)
    );
}

/// Settings under Glass at output scale 2 has the width the compositor asked and the height
/// its bounds hold at its pick; Classic's taller bounds grow the height alone.
#[test]
fn a_side_at_its_pick_follows_new_bounds_while_the_other_keeps_its_length() {
    let glass = settings_opened(GLASS);
    assert_eq!(glass.held, (false, true));
    let classic = glass.configured(glass.asked, Some(CLASSIC), false, false);
    assert_eq!(classic.size, (568, 486));
    let back = classic.configured(classic.asked, Some(GLASS), false, false);
    assert_eq!(back.size, (568, 462));
}

/// The compositor composes a configure from the size it last saw, so one sent before it sees the
/// window size itself for a new text size asks for the size the window left: that is no ask.
#[test]
fn a_configure_asking_the_size_the_window_left_keeps_its_new_size() {
    let grown = Fit {
        size: (1912, 1000),
        picked: (1920, 1000),
        bounds: Some((1912, 1026)),
        asked: (Some(952), Some(486)),
        own: true,
        left: Some((960, 500)),
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    };
    let fit = grown.configured((Some(960), Some(500)), Some((1912, 1000)), false, false);
    assert_eq!(fit.size, (1912, 1000), "200% keeps its grown size");
    let fit = fit.configured((Some(1912), Some(1000)), None, false, false);
    assert_eq!(fit.size, (1912, 1000));

    let shrunk = Fit {
        size: (960, 500),
        picked: (960, 500),
        bounds: Some((1912, 1000)),
        asked: (Some(952), Some(460)),
        own: true,
        left: Some((1912, 1000)),
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    };
    let fit = shrunk.configured((Some(1912), Some(1000)), Some((1912, 1026)), false, false);
    assert_eq!(fit.size, (960, 500), "100% keeps its shrunk size");

    let asked = shrunk.configured((Some(1200), Some(700)), None, false, false);
    assert_eq!(asked.size, (1200, 700), "any other size asked for wins");
    assert_eq!(asked.left, None);
    let dragged = shrunk.configured((Some(1912), Some(1000)), None, true, false);
    assert_eq!(dragged.size, (1912, 1000), "so does a resize drag's");
}

/// The Sound sheet cut short at 100% grows for 150% while the taller caption shrinks its
/// bounds: the compositor's configure asks the width it left, held inside the new bounds, and
/// the sheet keeps its grown width.
#[test]
fn a_configure_asking_the_size_the_window_left_inside_new_bounds_keeps_its_new_size() {
    let grown = Fit {
        size: (584, 478),
        picked: (584, 723),
        bounds: Some((954, 478)),
        asked: (None, None),
        own: true,
        left: Some((378, 478)),
        given: None,
        held: (true, true),
        stated: false,
        text: 150,
    };
    let fit = grown.configured((Some(378), Some(464)), Some((954, 464)), false, false);
    assert_eq!(fit.size, (584, 464));
}

#[test]
fn a_maximize_same_bounds_or_a_later_configure_asking_the_size_the_window_left_takes_it() {
    let grown = Fit {
        size: (584, 478),
        picked: (584, 723),
        bounds: Some((954, 478)),
        asked: (None, None),
        own: true,
        left: Some((378, 478)),
        given: None,
        held: (true, true),
        stated: false,
        text: 150,
    };
    let maxed = grown.configured((Some(378), Some(464)), Some((954, 464)), false, true);
    assert_eq!(maxed.size, (378, 464), "a maximize");
    let bounded = Fit {
        size: (584, 464),
        bounds: Some((954, 464)),
        ..grown
    };
    let kept = bounded.configured((Some(378), Some(464)), Some((954, 464)), false, false);
    assert_eq!(kept.size, (378, 464), "a configure under the same bounds");
    let later = grown.configured((None, None), Some((954, 478)), false, false);
    assert_eq!(later.size, (584, 478));
    let later = later.configured((Some(378), Some(478)), Some((954, 478)), false, false);
    assert_eq!(later.size, (378, 478), "a configure after the first");
}

// Settings' bounds at output scale 2 on a 1920x1080 screen. It picks 552x532 and the
// compositor asks the 568 px width its remembered frame gives.
const CLASSIC: (i32, i32) = (952, 486);
const BLUE: (i32, i32) = (952, 476);
const GLASS: (i32, i32) = (944, 462);

/// A Settings window opened under the interface whose bounds are `bounds`: the compositor
/// asks the remembered width and as much height as the bounds hold.
fn settings_opened(bounds: (i32, i32)) -> Fit {
    let pick = (552, 532);
    let fit = Fit {
        size: pick,
        picked: pick,
        bounds: None,
        asked: (None, None),
        own: false,
        left: None,
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    };
    fit.configured((Some(568), Some(bounds.1)), Some(bounds), false, false)
}

/// After a switch the compositor sends the new bounds, asking a height inside them when the
/// window no longer fits and repeating its last ask otherwise.
fn switched(fit: Fit, bounds: (i32, i32)) -> Fit {
    let last = fit.asked.1.expect("asked a height");
    let asked = (
        fit.asked.0,
        Some(if fit.size.1 > bounds.1 {
            bounds.1
        } else {
            last
        }),
    );
    fit.configured(asked, Some(bounds), false, false)
        .configured(asked, None, false, false)
}

#[test]
fn an_interface_switch_leaves_a_window_held_by_its_bounds_at_the_size_a_fresh_open_gets() {
    let looks = [("Classic", CLASSIC), ("Blue", BLUE), ("Glass", GLASS)];
    for (from, was) in looks {
        for (to, now) in looks {
            let fit = switched(settings_opened(was), now);
            assert_eq!(
                fit.size,
                settings_opened(now).size,
                "{from} to {to} is {:?}",
                settings_opened(now).size
            );
        }
    }
    let there_and_back = switched(switched(settings_opened(CLASSIC), GLASS), CLASSIC);
    assert_eq!(there_and_back.size, (568, 486), "Glass back to Classic");
}

/// At 100% the 552x532 sheet fits under every interface and keeps its size.
#[test]
fn an_interface_switch_leaves_a_window_inside_its_bounds_at_its_size() {
    let (classic, glass) = ((1912, 1016), (1904, 992));
    let fit = Fit {
        size: (552, 532),
        picked: (552, 532),
        bounds: None,
        asked: (None, None),
        own: false,
        left: None,
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    }
    .configured((None, None), Some(classic), false, false);
    assert_eq!(
        fit.configured((None, None), Some(glass), false, false).size,
        (552, 532)
    );
}

/// A window that picks its own size stays inside the compositor's bounds: a Settings sheet
/// grown past a 1080-line screen opens as tall as the work area. A side the compositor asks
/// for (maximized, fullscreen) is its own.
#[test]
fn a_size_the_window_picks_stays_inside_the_bounds() {
    let bounds = Some((1914, 1026));
    assert_eq!(held_size((1200, 1300), (None, None), bounds), (1200, 1026));
    assert_eq!(held_size((2100, 900), (None, None), bounds), (1914, 900));
    assert_eq!(
        held_size((1920, 1080), (Some(1920), Some(1080)), bounds),
        (1920, 1080)
    );
    assert_eq!(
        held_size((1200, 1300), (Some(1200), None), bounds),
        (1200, 1026)
    );
    assert_eq!(held_size((1200, 1300), (None, None), None), (1200, 1300));
}

#[test]
fn a_kept_canvas_copies_what_the_buffer_missed_over_the_last_two_frames() {
    let mut stale = [None, None];
    let (a, b, c) = ((0, 0, 4, 4), (10, 0, 2, 2), (20, 4, 6, 6));
    assert_eq!(stale_copy(&mut stale, 0, true, Some(vec![a])), None);
    assert_eq!(stale_copy(&mut stale, 1, true, Some(vec![b])), None);
    assert_eq!(
        stale_copy(&mut stale, 0, false, Some(vec![c])),
        Some(vec![b, c])
    );
    assert_eq!(
        stale_copy(&mut stale, 1, false, Some(vec![])),
        Some(vec![c])
    );
    assert_eq!(
        stale_copy(&mut stale, 1, false, Some(vec![a])),
        Some(vec![a]),
        "a buffer drawn twice running lags only the new damage"
    );
    assert_eq!(
        stale_copy(&mut stale, 0, false, Some(vec![])),
        Some(vec![a])
    );
}

#[test]
fn a_new_buffer_or_a_canvas_drawn_whole_copies_whole() {
    let mut stale = [Some(vec![]), Some(vec![])];
    let a = (0, 0, 4, 4);
    assert_eq!(
        stale_copy(&mut stale, 0, true, Some(vec![a])),
        None,
        "a buffer made for a resize or scale change"
    );
    assert_eq!(stale_copy(&mut stale, 1, false, None), None);
    assert_eq!(
        stale_copy(&mut stale, 0, false, Some(vec![a])),
        None,
        "the buffer missed a frame drawn whole"
    );
    assert_eq!(
        stale_copy(&mut stale, 0, false, Some(vec![a])),
        Some(vec![a])
    );
}

#[test]
fn a_buffer_left_unused_lags_at_most_32_rects_covering_every_frame() {
    let mut stale = [None, Some(vec![])];
    for i in 0..100 {
        stale_copy(&mut stale, 0, false, Some(vec![(i, 2 * i, 1, 1)]));
    }
    let rects = stale[1].clone().expect("rects");
    assert!(rects.len() <= 32, "{} rects", rects.len());
    let covered = |px: i32, py: i32| {
        rects
            .iter()
            .any(|&(x, y, w, h)| (x..x + w).contains(&px) && (y..y + h).contains(&py))
    };
    assert!((0..100).all(|i| covered(i, 2 * i)));
}

#[test]
fn rect_copies_touch_only_the_rects_inside_the_buffer() {
    let pixels: Vec<u32> = (1..=12).collect();
    let mut target = [0u8; 48];
    copy_rects(
        &mut target,
        &pixels,
        4,
        Some(&[(1, 1, 2, 1), (3, 2, 5, 9), (-2, -2, 3, 3)]),
    );
    let got: Vec<u32> = target
        .chunks(4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .collect();
    assert_eq!(got, [1, 0, 0, 0, 0, 6, 7, 0, 0, 0, 0, 12]);
    copy_rects(&mut target, &pixels, 4, None);
    assert_eq!(target[44..], 12u32.to_le_bytes());
    assert_eq!(target[..4], 1u32.to_le_bytes());
}

#[test]
fn the_frame_check_finds_a_rect_the_buffer_missed() {
    let mut whole = Canvas::with_scale(20, 10, 2);
    let mut buffer = vec![0; whole.pixels.len() * 4];
    copy_pixels(&mut buffer, &whole.pixels);
    assert!(differs_in(&buffer, &whole).is_empty());
    let row = Rect::new(4, 2, 6, 3);
    whole.fill_rect(row, reprisekit::theme::Color::rgb(1, 2, 3));
    assert_eq!(differs_in(&buffer, &whole), row);
    copy_rects(
        &mut buffer,
        &whole.pixels,
        40,
        Some(&buffer_damage(&[row], 2)),
    );
    assert!(differs_in(&buffer, &whole).is_empty());
}

#[test]
fn rects_as_large_as_the_buffer_copy_it_whole() {
    let pixels: Vec<u32> = (1..=12).collect();
    let mut target = [0u8; 48];
    copy_rects(&mut target, &pixels, 4, Some(&[(0, 0, 4, 2), (0, 0, 4, 1)]));
    assert_eq!(target[44..], 12u32.to_le_bytes(), "a row no rect covers");
}

#[test]
fn a_rect_another_holds_is_listed_once() {
    let mut stale = [Some(vec![]), Some(vec![])];
    let (meter, light) = ((10, 10, 4, 40), (10, 20, 4, 4));
    stale_copy(&mut stale, 0, false, Some(vec![light, meter]));
    assert_eq!(
        stale_copy(&mut stale, 1, false, Some(vec![meter])),
        Some(vec![meter])
    );
}

#[test]
fn pixels_land_in_shm_byte_order() {
    let pixels = [0xAABB_CCDDu32, 0x0102_0304];
    let mut target = [0u8; 8];
    copy_pixels(&mut target, &pixels);
    assert_eq!(target, [0xDD, 0xCC, 0xBB, 0xAA, 0x04, 0x03, 0x02, 0x01]);
    let mut short = [0u8; 4];
    copy_pixels(&mut short, &pixels);
    assert_eq!(short, [0xDD, 0xCC, 0xBB, 0xAA]);
}

fn child(id: WinId) -> Child {
    Child {
        id,
        title: format!("{id:?}"),
        size: (300, 150),
        fixed: true,
        modal: false,
    }
}

#[test]
fn a_paste_writer_that_never_writes_is_dropped_at_the_timeout() {
    use smithay_client_toolkit::reexports::calloop::EventLoop;
    use std::io::{ErrorKind, Write};

    let mut event_loop: EventLoop<Option<bool>> = EventLoop::try_new().expect("event loop");
    let (reader, mut writer) = std::io::pipe().expect("pipe");
    read_capped(
        &event_loop.handle(),
        ReadPipe::from(std::os::fd::OwnedFd::from(reader)),
        Duration::from_millis(30),
        |got: &mut Option<bool>, buf: Option<PasteBuf>| *got = Some(buf.is_some()),
    );
    let mut got = None;
    for _ in 0..10 {
        event_loop
            .dispatch(Duration::from_millis(20), &mut got)
            .expect("dispatch");
    }
    let err = writer.write(b"x").expect_err("the read end is closed");
    assert_eq!(err.kind(), ErrorKind::BrokenPipe);
    assert_eq!(got, Some(false), "a timed-out read reports no bytes");
}

#[test]
fn a_run_of_missing_shm_buffers_is_logged_once_and_told_once() {
    let mut t = crate::draw::ShmTrouble::default();
    assert!(!t.drawn(), "nothing to recover from");
    assert_eq!(t.failed(), (true, false), "the first failure is logged");
    for _ in 2..crate::draw::SHM_TELL_AFTER {
        assert_eq!(t.failed(), (false, false));
    }
    assert_eq!(t.failed(), (false, true), "the program hears of it once");
    assert_eq!(t.failed(), (false, false));
    assert!(t.drawn(), "a frame ends the run");
    assert_eq!(t.failed(), (true, false), "the next run is logged again");
}

#[test]
fn the_blink_goes_to_the_keyboard_then_the_pointer_then_nowhere() {
    let find = WinId::named("find");
    let all = |_| true;
    assert_eq!(blink_target(Some(find), Some(MAIN), all), Some(find));
    assert_eq!(blink_target(None, Some(MAIN), all), Some(MAIN));
    assert_eq!(blink_target(None, None, all), None);
    let main_only = |w| w == MAIN;
    assert_eq!(
        blink_target(Some(find), Some(MAIN), main_only),
        Some(MAIN),
        "a keyboard window without a caret leaves the blink to the pointer's tip"
    );
    assert_eq!(blink_target(Some(MAIN), Some(find), |_| false), None);
}

#[test]
fn only_the_keyboards_window_blinks_its_caret_and_a_waiting_tip_blinks_anywhere() {
    let find = WinId::named("find");
    assert!(takes_blinks(MAIN, true, false, Some(MAIN)));
    assert!(
        !takes_blinks(MAIN, true, false, Some(find)),
        "a caret in a window without the keyboard"
    );
    assert!(
        !takes_blinks(MAIN, true, false, None),
        "nothing has the keyboard"
    );
    assert!(takes_blinks(MAIN, false, true, None), "a label tip waits");
    assert!(!takes_blinks(MAIN, false, false, Some(MAIN)));
}

#[test]
fn frames_alternate_between_two_buffers() {
    assert_eq!(next_buffer([None, None], 0), (0, true));
    assert_eq!(next_buffer([Some(false), None], 0), (1, true));
    assert_eq!(next_buffer([Some(true), Some(false)], 1), (0, false));
    assert_eq!(next_buffer([Some(false), Some(true)], 0), (1, false));
    assert_eq!(next_buffer([Some(false), Some(false)], 0), (1, true));
}

#[test]
fn a_window_side_is_clamped_between_1_and_16384() {
    assert_eq!(sane_side(i64::from(u32::MAX)), 16384);
    assert_eq!(sane_side(i64::from(1u32 << 31)), 16384);
    assert_eq!(sane_side(-300), 1);
    assert_eq!(sane_side(0), 1);
    assert_eq!(sane_side(640), 640);
}

#[test]
fn nothing_open_and_nothing_wanted_is_a_no_op() {
    let (drop, make) = reconcile(&[], &[]);
    assert!(drop.is_empty() && make.is_empty());
}

#[test]
fn a_new_child_is_created() {
    let want = [child(WinId::named("find"))];
    let (drop, make) = reconcile(&[], &want.iter().collect::<Vec<_>>());
    assert!(drop.is_empty());
    assert_eq!(make, vec![0]);
}

#[test]
fn a_child_that_went_away_is_destroyed() {
    let (drop, make) = reconcile(&[WinId::named("find")], &[]);
    assert_eq!(drop, vec![WinId::named("find")]);
    assert!(make.is_empty());
}

#[test]
fn a_child_that_is_still_wanted_is_left_alone() {
    let want = [child(WinId::named("find")), child(WinId::named("replace"))];
    let (drop, make) = reconcile(&[WinId::named("find")], &want.iter().collect::<Vec<_>>());
    assert!(drop.is_empty());
    assert_eq!(make, vec![1]);
}

#[test]
fn one_child_swapped_for_another() {
    let want = [child(WinId::named("replace"))];
    let (drop, make) = reconcile(&[WinId::named("find")], &want.iter().collect::<Vec<_>>());
    assert_eq!(drop, vec![WinId::named("find")]);
    assert_eq!(make, vec![0]);
}

#[test]
fn a_shown_main_window_that_is_missing_is_created() {
    assert_eq!(main_wanted(false, false), Some(true));
}

#[test]
fn a_hidden_main_window_that_exists_is_dropped() {
    assert_eq!(main_wanted(true, true), Some(false));
}

#[test]
fn a_main_window_that_already_matches_is_left_alone() {
    assert_eq!(main_wanted(false, true), None);
    assert_eq!(main_wanted(true, false), None);
}

#[test]
fn a_ping_from_another_thread_wakes_the_loop() {
    use smithay_client_toolkit::reexports::calloop::{EventLoop, ping::make_ping};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut event_loop: EventLoop<()> = EventLoop::try_new().expect("event loop");
    let (ping, source) = make_ping().expect("ping");
    let woke = Arc::new(AtomicBool::new(false));
    let flag = woke.clone();
    event_loop
        .handle()
        .insert_source(source, move |_, _, _: &mut ()| {
            flag.store(true, Ordering::SeqCst);
        })
        .expect("ping source");

    let waker = Waker(Arc::new(ping));
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(20));
        waker.wake();
    });

    for _ in 0..20 {
        event_loop
            .dispatch(Duration::from_millis(50), &mut ())
            .expect("dispatch");
        if woke.load(Ordering::SeqCst) {
            return;
        }
    }
    panic!("the ping never reached the loop");
}

#[test]
fn a_protocol_error_ends_the_loop_instead_of_spinning() {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let conn = Connection::from_socket(client).expect("connection");
    let mut event_loop: EventLoop<()> = EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), conn.new_event_queue::<()>())
        .insert(event_loop.handle())
        .expect("wayland source");
    // wl_display.error(object 1, code 0, "boom"), then the compositor hangs up.
    let words: [u32; 7] = [1, 28 << 16, 1, 0, 5, u32::from_le_bytes(*b"boom"), 0];
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    server.write_all(&bytes).expect("error event");
    drop(server);
    for _ in 0..100 {
        if let Err(e) = turn(&mut event_loop, &mut ()) {
            assert!(
                e.contains("Protocol error 0 on object wl_display@1: boom"),
                "the loop ends on the protocol error, got {e}"
            );
            return;
        }
    }
    panic!("the loop kept turning after the protocol error");
}

#[test]
fn a_panicking_step_rescues_its_data_before_the_panic_goes_on() {
    let mut saved = Vec::new();
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        runloop::rescued(
            &mut saved,
            |s: &mut Vec<&str>| {
                s.push("typed");
                panic!("draw failed");
            },
            |s| s.push("rescued"),
        )
    }));
    assert!(out.is_err(), "the panic carries on past the rescue");
    assert_eq!(saved, ["typed", "rescued"]);
}

#[test]
fn only_a_window_without_a_caption_asks_for_no_frame() {
    for c in [
        Caption::Window,
        Caption::Prompt,
        Caption::Help,
        Caption::Fixed,
    ] {
        assert_eq!(decorations(c), WindowDecorations::RequestServer, "{c:?}");
        assert_eq!(decoration_mode(c), DecorationMode::Server, "{c:?}");
    }
    assert_eq!(decorations(Caption::None), WindowDecorations::RequestClient);
    assert_eq!(decoration_mode(Caption::None), DecorationMode::Client);
}

/// Terminal Options (a fixed 800x680 child) opens on a 683x512 screen cut to its 680x465
/// bounds, and its sheet asks for its bar beside the cut page. A larger screen's bounds give
/// back what the sheet asks, no more; a resizable window the user sized keeps its size.
#[test]
fn a_fixed_window_cut_by_its_bounds_regrows_when_they_grow() {
    let ask = |w, h| (Some(w), Some(h));
    let (cut, big) = ((680, 465), Some((1904, 1002)));
    let opened = Fit {
        size: (800, 680),
        picked: (800, 680),
        bounds: None,
        asked: (None, None),
        own: false,
        left: None,
        given: None,
        held: (true, true),
        stated: false,
        text: 100,
    };
    let opened = opened.configured(ask(680, 465), Some(cut), false, false);
    assert_eq!(opened.size, cut);
    let sheet = (817, 680);
    let barred = opened.refitted(cut, Some(cut), Some(sheet), 100);
    assert_eq!(barred.size, cut);
    let grown = barred.configured(ask(680, 465), big, false, false);
    assert_eq!(grown.size, sheet, "the sheet's whole ask");
    let moved = barred.configured(ask(680, 465), Some((900, 600)), false, false);
    assert_eq!(moved.size, (817, 600), "held inside the new bounds");

    let sized = Fit {
        size: (600, 400),
        picked: (948, 532),
        bounds: Some(cut),
        asked: ask(600, 400),
        own: false,
        left: None,
        given: None,
        held: (false, false),
        stated: false,
        text: 100,
    };
    let sized = sized.refitted((544, 300), None, Some((948, 532)), 100);
    assert_eq!(
        sized.configured(ask(600, 400), big, false, false).size,
        (600, 400)
    );
}

#[test]
fn a_toplevel_the_keyboard_left_draws_inactive_until_the_keyboard_or_a_new_activation_comes() {
    let mut a = Activation::NEW;
    assert!(a.left(), "a leave while activated turns it inactive");
    assert!(!a.shows());
    assert!(!a.left(), "a second leave changes nothing");
    assert!(a.entered(), "the enter turns it active");
    assert!(a.shows());

    a.left();
    a.configured(true);
    assert!(
        !a.shows(),
        "a configure keeping it activated keeps it inactive"
    );
    a.configured(false);
    a.configured(true);
    assert!(a.shows(), "a new activation turns it active");

    a.configured(false);
    assert!(!a.left(), "a leave while not activated changes nothing");
    assert!(!a.entered());
    a.configured(true);
    assert!(a.shows());
}

/// An icon cache over a theme with one icon, `name`, a solid 0xff20_8040 square at 16 to 64 px.
pub(crate) fn one_icon_theme(root: &std::path::Path, name: &str) -> IconCache {
    let theme = root.join("flat");
    let dirs = [
        "16x16/apps",
        "24x24/apps",
        "32x32/apps",
        "48x48/apps",
        "64x64/apps",
    ];
    let mut index = format!("[Icon Theme]\nName=Flat\nDirectories={}\n", dirs.join(","));
    for (d, px) in dirs.iter().zip([16u32, 24, 32, 48, 64]) {
        index += &format!("\n[{d}]\nSize={px}\nType=Fixed\n");
        std::fs::create_dir_all(theme.join(d)).expect("mkdir");
        let mut c = Canvas::new(px, px);
        c.pixels.fill(0xff20_8040);
        let png = reprisekit::raster::to_png(&c);
        std::fs::write(theme.join(d).join(format!("{name}.png")), &png).expect("write");
    }
    std::fs::write(theme.join("index.theme"), index).expect("write");
    IconCache::new(IconTheme::load("flat", &[root.to_path_buf()]))
}

fn box_ctx(icons: IconCache) -> Ctx {
    let theme = Theme::default();
    Ctx::new(
        theme.clone(),
        Rc::new(TextRenderer::load(&theme.fonts)),
        icons,
        Waker::noop(),
    )
}

#[test]
fn a_box_icon_the_theme_carries_is_the_theme_s_picture() {
    let root = tempfile::tempdir().expect("a temp dir");
    let mut ctx = box_ctx(one_icon_theme(root.path(), "dialog-error"));
    let icon = ctx.box_icon(ERROR_ICON);
    assert_ne!(icon, reprisekit::art::standin::draw(ERROR_ICON, 32, 1));
    assert_eq!((icon.width, icon.height), (32, 32));
    assert!(
        icon.pixels.iter().all(|&p| p == 0xff20_8040),
        "the theme's square"
    );
}

#[test]
fn a_box_icon_at_scale_2_is_64_device_px() {
    let root = tempfile::tempdir().expect("a temp dir");
    let mut ctx = box_ctx(one_icon_theme(root.path(), "dialog-error"));
    ctx.icons.set_scale(2);
    let icon = ctx.box_icon(ERROR_ICON);
    assert_eq!((icon.device_size(), icon.scale()), ((64, 64), 2));
    assert!(
        icon.pixels.iter().all(|&p| p == 0xff20_8040),
        "the theme's square"
    );
    let standin = ctx.box_icon(QUESTION_ICON);
    assert_eq!((standin.device_size(), standin.scale()), ((64, 64), 2));
}
