//! A program's real window host ([`repriseapp::run_on`]) on a thread of its own, against the
//! harness. Neither side waits for the other's clock: [`Harness::settle`] turns them by hand.

use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Instant;

use repriseapp::{App, Ctx, Event, Extended, Flyout, Reply, Waker, WinId};
use reprisebus::mutex::lock;
use reprisekit::raster::Canvas;
use smithay::reexports::calloop::channel::Sender;

use super::{CEILING, Harness, SHORT};
use crate::window::WindowId;

/// What the window host handed the program.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Event(WinId, Event),
    Draw(WinId, Draw),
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
    quit: bool,
}

type Link = Arc<(Mutex<Shared>, Condvar)>;

/// One resizable window, larger at a larger text size, and a flyout while a test asks for it.
struct TestApp(Link);

impl App for TestApp {
    fn title(&self) -> String {
        "Test Program".into()
    }
    fn app_id(&self) -> String {
        "test.program".into()
    }
    fn initial_size(&self, ctx: &Ctx) -> (i32, i32) {
        let units = ctx.form_units();
        (units.len(400), units.len(250))
    }
    fn event(&mut self, win: WinId, ev: Event, _: &mut Ctx) -> Reply {
        let mut shared = lock(&self.0.0);
        match ev {
            Event::Wake => {
                shared.answered = shared.asked;
                self.0.1.notify_all();
            }
            ev => shared.told.push(Told::Event(win, ev)),
        }
        Reply { quit: shared.quit, ..Reply::none() }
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
}

/// Quits as it drops, which fails the test when the program panicked.
pub struct Program {
    link: Link,
    waker: Waker,
    look: Sender<String>,
    thread: Option<std::thread::JoinHandle<()>>,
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
        lock(&self.link.0).quit = true;
        self.waker.wake();
        if std::thread::panicking() {
            return;
        }
        let thread = self.thread.take().expect("dropped once");
        reprisebus::testbus::until("the program quits", || thread.is_finished());
        thread.join().expect("the program did not panic");
    }
}

impl Harness {
    /// A program and its window, which is mapped and has the keyboard.
    pub fn program(&mut self) -> (Program, WindowId) {
        let (_, conn) = self.insert_client(None, |_| {});
        let link = Link::default();
        let app = TestApp(link.clone());
        let (tx, started) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let ended = repriseapp::run_on(conn, Box::new(app), move |look, _| {
                let _ = tx.send((repriseapp::waker(), look));
            });
            assert_eq!(ended.expect("the compositor has what a program needs"), None);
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
        let p = Program { link, waker, look, thread: Some(thread) };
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
    use crate::harness::LEFT;
    use crate::harness::keys::*;
    use repriseapp::{MAIN, PointerInput};
    use smithay::output::{Mode, Output};

    const SCALES: [f64; 2] = [1.0, 1.5];
    /// The program's own at 100% text.
    const OWN: (i32, i32) = (400, 250);

    /// A 1920x1080 screen at `scale` with a program's window on it.
    fn screen(scale: f64) -> (Harness, Output, Program, WindowId) {
        let mut h = Harness::new();
        let out = h.output("TEST-1", 1920, 1080);
        h.rescale(&out, scale);
        let (p, w) = h.program();
        (h, out, p, w)
    }

    fn draws(told: &[Told], of: WinId) -> Vec<Draw> {
        let draw = |t: &Told| match t {
            Told::Draw(win, d) => (*win == of).then_some(*d),
            Told::Event(..) => None,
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
                    Told::Draw(..) => None,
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
}
