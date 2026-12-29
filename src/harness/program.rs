//! A program's real window host ([`repriseapp::run_on`]) on a thread of its own, against the
//! harness. Neither side waits for the other's clock: [`Harness::settle`] turns them by hand.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Instant;

use repriseapp::filedlg::{self, Driven};
use repriseapp::{App, Child, Ctx, Event, Extended, FileDrop, Flyout, MAIN, Reply, Waker, WinId};
use reprisebus::mutex::lock;
use reprisekit::controls::filedlg::{FileDlg, Hit};
use reprisekit::raster::{Canvas, Rect};
use smithay::reexports::calloop::channel::Sender;
use smithay::reexports::wayland_server::Client;

use super::{CEILING, Harness, SHORT};
use crate::window::WindowId;

/// What the window host handed the program.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Event(WinId, Event),
    Draw(WinId, Draw),
    /// What `emergency` saved of the document.
    Rescued(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Draw {
    /// Logical px.
    pub size: (i32, i32),
    /// Canvas px to a logical one.
    pub scale: i32,
    /// A flyout's click point; (0, 0) in another window.
    pub anchor: (i32, i32),
}

#[derive(Default)]
struct Shared {
    /// Oldest first, without the wakes.
    told: Vec<Told>,
    /// Wakes sent, and how many of them a wake heard since then answers.
    asked: usize,
    answered: usize,
    flyout: Option<Flyout>,
    children: Vec<Child>,
    /// The next event takes every child down, with this [`Reply::withdrawn`], and widens the main
    /// window.
    drops: Option<Option<WinId>>,
    /// Where the last tile of the file dialog is.
    last_place: Option<(i32, i32)>,
    /// The document, never saved.
    typed: String,
    quit: bool,
}

type Link = Arc<(Mutex<Shared>, Condvar)>;

/// The box over [`SECOND`].
const QUESTION: WinId = WinId::named("question");
/// A window beside the main one.
const SECOND: WinId = WinId::named("second");

/// A password box.
const PASSWORD: WinId = WinId::named("password");

type Picker = (filedlg::Host, FileDlg);

/// One resizable window, larger at a larger text size, and the flyout and children a test asks for.
/// The window is the file dialog, when it has one.
struct TestApp(Link, Option<Picker>);

impl App for TestApp {
    fn title(&self) -> String {
        "Test Program".into()
    }
    fn app_id(&self) -> String {
        "test.program".into()
    }
    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        let units = ctx.form_units();
        match &self.1 {
            Some((_, dlg)) => dlg.client(),
            None => (units.len(400), units.len(250)),
        }
    }
    fn children(&self, _: &Ctx) -> Vec<Child> {
        lock(&self.0.0).children.clone()
    }
    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        let driven = (self.1.as_mut()).map(|(host, dlg)| host.drive(dlg, &ev, ctx));
        let mut shared = lock(&self.0.0);
        if let Some((_, dlg)) = &self.1 {
            let (r, px) = (Rect::new(0, 0, ctx.size.0, ctx.size.1), ctx.forms().fonts.size_px);
            let last = Some(Hit::Places(dlg.places().len() - 1));
            let mut column = (0..r.height).map(|y| (40, y));
            shared.last_place = column.find(|&(x, y)| dlg.hit(&ctx.text, px, r, x, y) == last);
        }
        match ev {
            Event::Wake => {
                shared.answered = shared.asked;
                self.0.1.notify_all();
            }
            ev => {
                match &ev {
                    Event::CloseRequest => shared.children.retain(|c| c.id != win),
                    Event::Key(k) => shared.typed.extend(k.utf8.as_deref()),
                    _ => {}
                }
                shared.told.push(Told::Event(win, ev));
            }
        }
        let reply = match (driven, shared.drops.take()) {
            (Some(Driven::Reply(reply)), _) => *reply,
            (_, Some(withdrawn)) => {
                shared.children.clear();
                Reply { withdrawn, size: Some((450, 250)), ..Reply::none() }
            }
            _ => Reply::none(),
        };
        Reply { quit: shared.quit, ..reply }
    }
    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        let draw = Draw { size: ctx.size, scale: c.scale(), anchor: ctx.anchor() };
        lock(&self.0.0).told.push(Told::Draw(win, draw));
    }
}

impl Extended for TestApp {
    fn flyout(&self) -> Option<Flyout> {
        lock(&self.0.0).flyout.clone()
    }
    fn takes_password(&self, win: WinId) -> bool {
        win == PASSWORD
    }
    fn parent(&self, win: WinId) -> Option<WinId> {
        (win == QUESTION).then_some(SECOND)
    }
    fn drop_file_dialog(&mut self, win: WinId) -> Option<FileDrop<'_>> {
        let (host, dlg) = self.1.as_mut().filter(|_| win == MAIN)?;
        Some(FileDrop { dlg, host })
    }
    fn emergency(&mut self) {
        let mut shared = lock(&self.0.0);
        let typed = std::mem::take(&mut shared.typed);
        shared.told.push(Told::Rescued(typed));
    }
}

/// Quits as it drops, unless it [`ended`](Program::ended) before; a panic of the program fails the
/// test then.
pub struct Program {
    link: Link,
    waker: Waker,
    look: Sender<String>,
    /// The compositor's side of the connection.
    server: Client,
    thread: Option<std::thread::JoinHandle<Option<i32>>>,
}

impl Program {
    /// What it was told since the last call.
    pub fn take(&self) -> Vec<Told> {
        std::mem::take(&mut lock(&self.link.0).told)
    }

    /// The bus brings the look of config file `toml`.
    pub fn look(&self, toml: &str) {
        let look = repriseconf::look::text(&toml.parse().expect("a config file"), false);
        self.look.send(look).expect("the program follows its look");
    }

    pub fn show_flyout(&self, flyout: Flyout) {
        lock(&self.link.0).flyout = Some(flyout);
        self.waker.wake();
    }

    pub fn show_children(&self, children: Vec<Child>) {
        lock(&self.link.0).children = children;
        self.waker.wake();
    }

    /// What [`repriseapp::run_on`] returned, once it did.
    pub fn ended(&mut self) -> Option<i32> {
        let thread = self.thread.take().expect("ends once");
        reprisebus::testbus::until("the program ends", || thread.is_finished());
        thread.join().expect("the program did not panic")
    }

    /// Returns once the program handled all that was sent to it and sent its answers.
    pub fn catch_up(&self) {
        // Its loop may hear the first wake in a turn that began before the send, and the second
        // one ahead of what was sent.
        for _ in 0..3 {
            let mut shared = lock(&self.link.0);
            shared.asked += 1;
            self.waker.wake();
            let waiting = |s: &mut Shared| s.answered < s.asked;
            let (shared, _) = (self.link.1)
                .wait_timeout_while(shared, CEILING, waiting)
                .expect("the program did not panic");
            assert_eq!(shared.answered, shared.asked, "the program wakes within {CEILING:?}");
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        if self.thread.is_none() {
            return;
        }
        lock(&self.link.0).quit = true;
        self.waker.wake();
        if !std::thread::panicking() {
            assert_eq!(self.ended(), None, "the program quits");
        }
    }
}

impl Harness {
    /// A program and its window, which is mapped and has the keyboard.
    pub fn program(&mut self) -> (Program, WindowId) {
        self.program_as(None, || None)
    }

    /// [`Harness::program`] that stands for process `pid`, with the file dialog of `open`.
    fn program_as(
        &mut self,
        pid: Option<i32>,
        open: fn() -> Option<Picker>,
    ) -> (Program, WindowId) {
        let (server, conn) =
            self.insert_client(None, |d| pid.into_iter().for_each(|pid| super::stand_for(d, pid)));
        let link = Link::default();
        let shared = link.clone();
        let (tx, started) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let app = TestApp(shared, open());
            let ended = repriseapp::run_on(conn, Box::new(app), move |look, _| {
                let _ = tx.send((repriseapp::waker(), look));
            });
            ended.expect("the compositor has what a program needs")
        });
        // The program's round trips at its start need the harness turning.
        let end = Instant::now() + CEILING;
        let (waker, look) = loop {
            match started.try_recv() {
                Ok(s) => break s,
                Err(_) => assert!(Instant::now() < end, "the program starts within {CEILING:?}"),
            }
            self.turn(SHORT);
        };
        let p = Program { link, waker, look, server, thread: Some(thread) };
        self.settle(&p);
        (p, self.state.focused.expect("the program's window has the keyboard"))
    }

    /// Turns the harness and `p` by turns, every output showing a frame each time, until `p` is
    /// told nothing more.
    pub fn settle(&mut self, p: &Program) {
        let told = || lock(&p.link.0).told.len();
        let end = Instant::now() + CEILING;
        // A first commit tells `p` nothing until the harness answers it.
        p.catch_up();
        loop {
            let before = told();
            assert!(
                Instant::now() < end,
                "the program is still told something after {CEILING:?}, last {:?}",
                lock(&p.link.0).told.last()
            );
            // What `p` committed is in the frame, and the turn after it sends what that brings.
            self.dispatch();
            self.show_frames();
            for output in self.state.scene.outputs().to_vec() {
                crate::backend::send_frame_callbacks(&mut self.state, &output);
            }
            self.dispatch();
            p.catch_up();
            if told() == before {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::keys::*;
    use crate::harness::{LEFT, scratch_dir};
    use crate::inputproto::InputSource;
    use crate::mapfocus::{TEST_PROMPT_PID, TEST_SETTINGS_PID};
    use crate::window::tests::above;
    use repriseapp::PointerInput;
    use reprisefs::netshare::mount;
    use reprisefs::pins::{self, Pins};
    use reprisekit::controls::filedlg::{DlgMode, Fields};
    use smithay::backend::input::InputTime;
    use smithay::desktop::PopupManager;
    use smithay::output::{Mode, Output};

    const SCALES: [f64; 2] = [1.0, 1.5];
    /// The program's own at 100% text.
    const OWN: (i32, i32) = (400, 250);

    /// A 1920x1080 screen at `scale` with a program's window on it. A program repeats a held key by
    /// the machine's clock, so none repeats.
    fn screen(scale: f64) -> (Harness, Output, Program, WindowId) {
        let mut h = Harness::with_toml("[keyboard]\nrepeat_rate = 0\n");
        let out = h.output("TEST-1", 1920, 1080);
        h.rescale(&out, scale);
        let (p, w) = h.program();
        (h, out, p, w)
    }

    fn draws(told: &[Told], of: WinId) -> Vec<Draw> {
        let draw = |t: &Told| match t {
            Told::Draw(win, d) => (*win == of).then_some(*d),
            _ => None,
        };
        told.iter().filter_map(draw).collect()
    }

    /// The size the compositor has window `w` at, which its program drew last.
    #[track_caller]
    fn agreed(h: &Harness, p: &Program, w: WindowId) -> (i32, i32) {
        let size = h.state.win(w).expect("the window").client_size();
        let told = p.take();
        assert_eq!(draws(&told, MAIN).last().map(|d| d.size), Some(size), "{told:?}");
        size
    }

    fn super_and(h: &mut Harness, key: u32) {
        h.key(KEY_LEFTMETA, true);
        h.tap_key(key);
        h.key(KEY_LEFTMETA, false);
    }

    fn mode(h: &mut Harness, out: &Output, w: i32, height: i32) {
        let mode = Mode { size: (w, height).into(), refresh: 60_000 };
        out.change_current_state(Some(mode), None, None, None);
        h.state.update_layout();
    }

    #[test]
    fn a_program_maps_at_its_own_size_and_hears_the_click_that_gives_it_the_keyboard() {
        for scale in SCALES {
            let (mut h, _out, p, w) = screen(scale);
            let drawn = draws(&p.take(), MAIN);
            let own = Draw { size: OWN, scale: scale.ceil() as i32, anchor: (0, 0) };
            assert!(!drawn.is_empty() && drawn.iter().all(|d| *d == own), "at {scale}: {drawn:?}");
            assert_eq!(h.state.win(w).unwrap().client_size(), OWN, "at {scale}");
            let _other = h.client("test.other", 200, 200);
            h.settle(&p);
            assert!(p.take().contains(&Told::Event(MAIN, Event::Focus(false))));
            let frame = h.state.win(w).unwrap().frame_rect();
            h.click(f64::from(frame.x + 20), f64::from(frame.bottom() - 20));
            h.settle(&p);
            let heard: Vec<Event> = (p.take().into_iter())
                .filter_map(|t| match t {
                    Told::Event(_, Event::Pointer(PointerInput::Motion { .. })) => None,
                    Told::Event(_, e) => Some(e),
                    _ => None,
                })
                .collect();
            use Event::{Focus, FocusClick, Pointer};
            use PointerInput::{Press, Release};
            assert!(
                matches!(
                    &heard[..],
                    [Focus(true), FocusClick, Pointer(Press { .. }), Pointer(Release { .. })]
                ),
                "at {scale}: {heard:?}"
            );
        }
    }

    #[test]
    fn a_snapped_program_keeps_its_zone_under_new_bounds_and_unsnaps_to_its_own_size() {
        for scale in SCALES {
            let (mut h, out, p, w) = screen(scale);
            super_and(&mut h, KEY_LEFT);
            h.settle(&p);
            let zone = agreed(&h, &p, w);
            assert!(zone.1 > OWN.1, "at {scale}: {zone:?}");
            let frame = h.state.win(w).unwrap().frame_rect();
            assert_eq!((frame.x, frame.width), (0, (1920.0 / scale) as i32 / 2), "at {scale}");
            // Half of a screen a pixel narrower is as wide, so the ask brings new bounds alone.
            mode(&mut h, &out, 1919, 1080);
            h.settle(&p);
            let drawn = draws(&p.take(), MAIN);
            assert!(!drawn.is_empty(), "at {scale} the bounds came");
            assert!(drawn.iter().all(|d| d.size == zone), "at {scale}: {zone:?}, {drawn:?}");
            mode(&mut h, &out, 1920, 1200);
            h.settle(&p);
            assert!(agreed(&h, &p, w).1 > zone.1, "at {scale} the zone grows with the screen");
            super_and(&mut h, KEY_DOWN);
            h.settle(&p);
            assert_eq!(agreed(&h, &p, w), OWN, "at {scale}");
        }
    }

    #[test]
    fn a_window_sized_by_hand_grows_with_the_text_and_takes_its_size_back() {
        for scale in SCALES {
            let (mut h, _out, p, w) = screen(scale);
            let r = h.state.win(w).unwrap().frame_rect();
            let (x, y) = (f64::from(r.right() - 1), f64::from(r.bottom() - 1));
            h.pointer_to(x, y);
            h.button(LEFT, true);
            h.pointer_to(x + 300.0, y + 60.0);
            h.settle(&p);
            h.button(LEFT, false);
            h.settle(&p);
            let given = (OWN.0 + 300, OWN.1 + 60);
            assert_eq!(agreed(&h, &p, w), given, "at {scale}");
            let mut text_size = |percent: u32, program_first: bool| {
                let toml = format!("[accessibility]\ntext_size = {percent}\n");
                let config = crate::config::Config::parse(&toml).unwrap();
                if program_first {
                    p.look(&toml);
                    p.catch_up();
                }
                crate::configwatch::reload(&mut h.state, config);
                h.settle(&p);
                if !program_first {
                    p.look(&toml);
                    h.settle(&p);
                }
                agreed(&h, &p, w)
            };
            let at150 = text_size(150, false);
            assert!(at150.0 >= given.0 && at150.1 > given.1, "at {scale}: {at150:?}");
            // The compositor asks for the size at 150% before it hears of the program's new one.
            let at200 = text_size(200, true);
            assert!(at200.0 >= at150.0 && at200.1 > at150.1, "at {scale}: {at200:?}");
            assert_eq!(text_size(100, false), given, "at {scale}");
        }
    }

    #[test]
    fn an_open_flyout_follows_its_output_to_another_scale_and_back() {
        for (scale, other) in [(SCALES[0], SCALES[1]), (SCALES[1], SCALES[0])] {
            let (mut h, out, p, _w) = screen(scale);
            let flyout = WinId::named("flyout");
            // As far from the corner as a tray icon.
            let point = |(w, h): (i32, i32)| (w - 120, h - 20);
            let size = |scale: f64| ((1920.0 / scale) as i32, (1080.0 / scale) as i32);
            p.show_flyout(Flyout {
                id: flyout,
                at: point(size(scale)),
                title: "Flyout".into(),
                panel: None,
                by_key: false,
            });
            h.settle(&p);
            for now in [scale, other, scale] {
                h.rescale(&out, now);
                h.settle(&p);
                let size = size(now);
                let want = Draw { size, scale: now.ceil() as i32, anchor: point(size) };
                let told = p.take();
                assert_eq!(draws(&told, flyout).last(), Some(&want), "{scale} to {now}: {told:?}");
            }
        }
    }

    #[test]
    fn a_question_holds_the_window_under_it_and_closes_once_that_one_is_gone() {
        for scale in SCALES {
            let (mut h, _out, p, main) = screen(scale);
            let second = Child { fixed: false, ..Child::sheet(SECOND, "Second".into(), OWN) };
            let question = Child::modal(QUESTION, "Question".into(), (200, 100));
            p.show_children(vec![second, question.clone()]);
            h.settle(&p);
            let asks = h.state.focused.expect("the question has the keyboard");
            let owner = h.state.owner(asks).expect("the question is over a window");
            assert_ne!(owner, main);
            p.take();

            let (x, y) = h.state.win(owner).unwrap().client_origin();
            h.click(f64::from(x + 4), f64::from(y + 4));
            h.tap_key(KEY_A);
            h.state.close_from_outside(&[owner]);
            h.settle(&p);
            assert_eq!(h.state.focused, Some(asks), "at {scale}");
            assert!(above(&h, asks, owner), "at {scale}");
            let told = p.take();
            assert!(
                matches!(
                    &told[..],
                    [Told::Event(QUESTION, Event::Key(_)), Told::Event(QUESTION, Event::KeyUp(_))]
                ),
                "at {scale}: {told:?}"
            );

            p.show_children(vec![question]);
            h.settle(&p);
            assert!(p.take().contains(&Told::Event(QUESTION, Event::CloseRequest)), "at {scale}");
            assert_eq!(h.state.windows.iter().map(|w| w.id).collect::<Vec<_>>(), [main]);
            assert_eq!(h.state.focused, Some(main), "at {scale}");
        }
    }

    #[test]
    fn a_password_box_gives_the_keyboard_back_unless_its_reply_calls_it_withdrawn() {
        for (withdrawn, back) in [(None, true), (Some(PASSWORD), false)] {
            let mut h = Harness::with_toml("[keyboard]\nrepeat_rate = 0\n");
            h.output("TEST-1", 1920, 1080);
            let (p, main) = h.program_as(Some(TEST_SETTINGS_PID), || None);
            p.show_children(vec![Child::modal(PASSWORD, "Password".into(), (200, 100))]);
            h.settle(&p);
            assert_ne!(h.state.focused, Some(main));
            lock(&p.link.0).drops = Some(withdrawn);
            p.waker.wake();
            h.settle(&p);
            assert_eq!(h.state.windows.len(), 1, "it went");
            assert_eq!(h.state.focused, back.then_some(main));
        }
    }

    /// A dialog whose last tile pins a folder of a share that is not connected.
    fn pinned_share() -> Option<Picker> {
        let dir = scratch_dir("pinned-share");
        let file = dir.join("bookmarks");
        let pin = pins::Target::Uri("smb://nas/public/Letters".into());
        pins::edit_at(&file, |b| b.pin(&pin)).expect("a bookmarks file");
        let pins = Pins::start_at(file, || {});
        pins.wait_first(CEILING);
        let mut host = filedlg::Host::default();
        host.share_pins(pins);
        let fields = Fields {
            title: "Save As".into(),
            accept_label: "Save".into(),
            filters: vec!["All Files".into()],
            mode: DlgMode::Save,
        };
        let dlg = host.open(&dir, fields, repriseapp::start_forms().text);
        Some((host, dlg))
    }

    fn settle_until(h: &mut Harness, p: &Program, what: &str, done: impl Fn(&Harness) -> bool) {
        let end = Instant::now() + CEILING;
        while !done(h) {
            assert!(Instant::now() < end, "{what} within {CEILING:?}");
            h.settle(p);
        }
    }

    /// Settings with the password box of a share over its file dialog, after a click on the pin.
    fn asks_for_a_shares_password() -> (Harness, Program, WindowId) {
        struct Server;
        impl mount::Operation for Server {
            fn reply(&self, _: mount::Reply) {}
            fn cancel(&self) {}
        }
        filedlg::connect_shares_for_tests(|_, post| {
            post(mount::Event::Password(mount::Ask {
                message: "Password required for share public on nas".into(),
                user: "alice".into(),
                needs_user: false,
                guest: false,
                keeps: false,
            }));
            Ok(Arc::new(Server))
        });
        let mut h =
            Harness::with_toml("[keyboard]\nrepeat_rate = 0\n[clipboard]\nhistory = false\n");
        h.output("TEST-1", 1920, 1080);
        let (p, w) = h.program_as(Some(TEST_SETTINGS_PID), pinned_share);
        let (x, y) = h.state.win(w).unwrap().client_origin();
        let pin = lock(&p.link.0).last_place.expect("the pin's tile");
        h.click(f64::from(x + pin.0), f64::from(y + pin.1));
        settle_until(&mut h, &p, "a password box has the keyboard", |h| {
            let holder = h.state.focused.and_then(|w| h.state.win(w));
            holder.is_some_and(|x| h.state.is_password_box(x))
        });
        let asks = h.state.focused.unwrap();
        (h, p, asks)
    }

    #[test]
    fn a_prompt_waits_under_the_box_for_a_shares_password() {
        let (mut h, _p, asks) = asks_for_a_shares_password();
        let mut c = h.connect_as(TEST_PROMPT_PID);
        let prompt = h.map_toplevel(&mut c, "reprise.polkit", 300, 150);
        assert_eq!(h.state.focused, Some(asks));
        assert!(above(&h, asks, prompt.id));
    }

    #[test]
    fn the_box_for_a_shares_password_takes_no_paste_and_no_edit_menu_as_it_gets_the_keyboard() {
        let (mut h, p, asks) = asks_for_a_shares_password();
        let (mut c, other) = h.client("test.other", 200, 100);
        h.state.focus_window(other.id);
        h.roundtrip(&mut c);
        c.copy(&["text/plain;charset=utf-8"], b"for the other window");
        h.roundtrip(&mut c);
        let menu = |h: &Harness| {
            let x = h.state.win(asks).expect("the password box");
            PopupManager::popups_for_surface(x.wl_surface()).next().is_some()
        };
        let paste = |h: &mut Harness| {
            h.key(KEY_LEFTCTRL, true);
            h.tap_key(KEY_V);
            h.key(KEY_LEFTCTRL, false);
        };
        h.state.focus_window(asks);
        let end = Instant::now() + CEILING;
        while c.side.source_sends.is_empty() || !menu(&h) {
            assert!(Instant::now() < end, "it pastes and opens its menu within {CEILING:?}");
            if c.side.source_sends.is_empty() {
                paste(&mut h);
            } else {
                h.tap_key(KEY_COMPOSE);
            }
            h.settle(&p);
            h.roundtrip(&mut c);
        }
        h.tap_key(KEY_ESC);
        h.settle(&p);
        c.side.source_sends.clear();

        // In one turn, so the program hears the keys before it draws the box waiting.
        h.from(InputSource::Physical, |s| {
            s.focus_window(other.id);
            s.focus_window(asks);
            for (key, down) in [
                (KEY_LEFTCTRL, true),
                (KEY_V, true),
                (KEY_V, false),
                (KEY_LEFTCTRL, false),
                (KEY_COMPOSE, true),
                (KEY_COMPOSE, false),
            ] {
                s.handle_key((key + 8).into(), down, InputTime::now());
            }
        });
        h.settle(&p);
        h.roundtrip(&mut c);
        h.settle(&p);
        assert!(!menu(&h), "a menu");
        assert!(c.side.source_sends.is_empty(), "a paste");
    }

    #[test]
    fn a_program_whose_desktop_goes_away_saves_what_was_typed_and_ends() {
        let (mut h, _out, mut p, _w) = screen(1.0);
        h.tap_key(KEY_H);
        h.tap_key(KEY_A);
        h.settle(&p);
        p.take();
        h.state.drop_client(p.server.id());
        h.dispatch();
        assert_eq!(p.ended(), Some(1));
        assert_eq!(p.take(), [Told::Rescued("ha".into())]);
    }
}
