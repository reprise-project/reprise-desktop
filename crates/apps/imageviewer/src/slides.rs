//! The slideshow: its pace, Shuffle, Loop and Titles, kept between runs, how it steps along the
//! folder, and the menu a right-click opens while it runs.

use super::*;
use crate::menu::title;
use crate::walk::Walk;
use reprisekit::controls::imageview;
use serde::{Deserialize, Serialize};

/// How long each picture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Pace {
    Slowest,
    Slower,
    Slow,
    Medium,
    Fast,
}

impl Pace {
    pub(crate) fn every(self) -> Duration {
        match self {
            Pace::Slowest => SLIDE * 10,
            Pace::Slower => Duration::from_secs(10),
            Pace::Slow => SLIDE * 2,
            Pace::Medium => SLIDE,
            Pace::Fast => SLIDE / 2,
        }
    }
}

/// The slideshow menu's rows, under [`title::SLIDESHOW`].
pub(crate) mod row {
    pub const PLAY: usize = 0;
    pub const NEXT: usize = 1;
    pub const BACK: usize = 2;
    pub const SHUFFLE: usize = 3;
    pub const LOOP: usize = 4;
    pub const TITLES: usize = 5;
    pub const SLOWEST: usize = 6;
    pub const SLOWER: usize = 7;
    pub const SLOW: usize = 8;
    pub const MEDIUM: usize = 9;
    pub const FAST: usize = 10;
    pub const EXIT: usize = 11;
}

/// What Image Viewer keeps between runs, in `$XDG_STATE_HOME/reprise/imageviewer.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Kept {
    /// The slideshow shows each picture's Title over it.
    pub(crate) slide_titles: bool,
    pub(crate) pace: Pace,
    pub(crate) shuffle: bool,
    /// Past the last picture the show starts over; without it the show pauses there.
    #[serde(rename = "loop")]
    pub(crate) looping: bool,
}

impl Default for Kept {
    fn default() -> Kept {
        Kept {
            slide_titles: true,
            pace: Pace::Medium,
            shuffle: false,
            looping: true,
        }
    }
}

/// The slideshow's settings and where a running one stands.
#[derive(Default)]
pub(crate) struct Slides {
    /// A slideshow runs, playing or paused; it plays while [`Viewer::slide_due`] is set.
    pub(crate) on: bool,
    /// Whether the slideshow played that ended with a full screen the viewer did not end.
    pub(crate) held: Option<bool>,
    pub(crate) kept: Kept,
    /// The file [`Slides::kept`] is in; None under test.
    pub(crate) state: Option<PathBuf>,
    /// The pictures this shuffled round has shown, in order, so Back retraces them.
    shown: Vec<PathBuf>,
}

impl Slides {
    /// Takes what is kept in `state`.
    pub(crate) fn restore(&mut self, state: PathBuf) {
        self.kept = repriseconf::statefile::load(&state);
        self.state = Some(state);
    }

    /// A new round: Shuffle picks from every picture again.
    pub(crate) fn restart(&mut self) {
        self.shown.clear();
    }

    /// The pictures a shuffled step may land on.
    fn unshown<'a>(&'a self, folder: &'a Folder) -> impl Iterator<Item = usize> + 'a {
        let current = folder.current();
        (folder.pictures.iter().enumerate())
            .filter(move |(_, p)| Some(p.as_path()) != current && !self.shown.contains(p))
            .map(|(i, _)| i)
    }

    /// Whether the round has shown every picture, so only Loop steps on.
    pub(crate) fn at_end(&self, folder: &Folder) -> bool {
        match self.kept.shuffle {
            true => self.unshown(folder).next().is_none(),
            false => folder.at + 1 >= folder.pictures.len(),
        }
    }

    /// Whether [`Slides::advance`] moves on, or with `back` back.
    pub(crate) fn can_step(&self, folder: &Folder, back: bool) -> bool {
        folder.pictures.len() > 1
            && match (self.kept.shuffle, back) {
                (true, true) => !self.shown.is_empty(),
                (false, true) => self.kept.looping || folder.at > 0,
                (_, false) => self.kept.looping || !self.at_end(folder),
            }
    }

    /// Moves `folder` to the show's next picture, or with `back` the one before it; false where
    /// the round ends without Loop, or with one picture. A shuffled round records each picture
    /// by its address in `walk`, as the folder holds it once another shows.
    pub(crate) fn advance(&mut self, folder: &mut Folder, walk: Option<&Walk>, back: bool) -> bool {
        if folder.pictures.len() < 2 {
            return false;
        }
        if !self.kept.shuffle {
            let at_edge = match back {
                true => folder.at == 0,
                false => folder.at + 1 >= folder.pictures.len(),
            };
            if at_edge && !self.kept.looping {
                return false;
            }
            return folder.step(if back { Step::Previous } else { Step::Next });
        }
        if back {
            while let Some(p) = self.shown.pop() {
                if let Some(i) = folder.pictures.iter().position(|q| *q == p) {
                    folder.at = i;
                    return true;
                }
            }
            return false;
        }
        if self.at_end(folder) {
            if !self.kept.looping {
                return false;
            }
            self.shown.clear();
        }
        let left: Vec<usize> = self.unshown(folder).collect();
        let Some(&to) = left.get(reprisefs::pictures::roll() as usize % left.len().max(1)) else {
            return false;
        };
        let here = folder.current().map(|p| walk.map_or(p, |w| w.address(p)));
        self.shown.extend(here.map(Path::to_path_buf));
        folder.at = to;
        true
    }
}

impl Viewer {
    /// The menu a right-click or the Menu key opens while a slideshow runs.
    pub(crate) fn slide_rows(&self) -> Vec<(MenuItem, Option<(usize, usize)>)> {
        let s = &self.slides;
        let can = |back| s.can_step(&self.folder, back);
        let play = match self.slide_due {
            Some(_) => tr!("slides-pause"),
            None => tr!("slides-play"),
        };
        let pace = |p: Pace| s.kept.pace == p;
        let rows = [
            Some((
                MenuItem::item(&play).shortcut(Some("Space".into())),
                row::PLAY,
            )),
            Some((
                mi(&tr!("slides-next"), "Right").enabled(can(false)),
                row::NEXT,
            )),
            Some((
                mi(&tr!("slides-back"), "Left").enabled(can(true)),
                row::BACK,
            )),
            None,
            Some((
                MenuItem::item(&tr!("slides-shuffle")).checked(s.kept.shuffle),
                row::SHUFFLE,
            )),
            Some((
                MenuItem::item(&tr!("slides-loop")).checked(s.kept.looping),
                row::LOOP,
            )),
            Some((
                mi(&tr!("slides-titles"), "T").checked(s.kept.slide_titles),
                row::TITLES,
            )),
            None,
            Some((
                radio(&tr!("slides-slowest"), pace(Pace::Slowest)),
                row::SLOWEST,
            )),
            Some((
                radio(&tr!("slides-slower"), pace(Pace::Slower)),
                row::SLOWER,
            )),
            Some((radio(&tr!("slides-slow"), pace(Pace::Slow)), row::SLOW)),
            Some((
                radio(&tr!("slides-medium"), pace(Pace::Medium)),
                row::MEDIUM,
            )),
            Some((radio(&tr!("slides-fast"), pace(Pace::Fast)), row::FAST)),
            None,
            Some((mi(&tr!("slides-exit"), "Esc"), row::EXIT)),
        ];
        (rows.into_iter())
            .map(|r| match r {
                Some((item, r)) => {
                    let live = matches!(item, MenuItem::Entry { enabled: true, .. });
                    (item, live.then_some((title::SLIDESHOW, r)))
                }
                None => (MenuItem::Separator, None),
            })
            .collect()
    }

    /// A row of the slideshow menu.
    pub(crate) fn slide_command(&mut self, r: usize) -> Reply {
        match r {
            row::PLAY => return self.play(self.slide_due.is_none()),
            row::NEXT => return self.slide_step(false),
            row::BACK => return self.slide_step(true),
            row::SHUFFLE => {
                self.keep(|k| k.shuffle = !k.shuffle);
                self.slides.restart();
            }
            row::LOOP => self.keep(|k| k.looping = !k.looping),
            row::TITLES => return self.toggle_titles(),
            row::SLOWEST | row::SLOWER | row::SLOW | row::MEDIUM | row::FAST => {
                let pace = match r {
                    row::SLOWEST => Pace::Slowest,
                    row::SLOWER => Pace::Slower,
                    row::SLOW => Pace::Slow,
                    row::MEDIUM => Pace::Medium,
                    _ => Pace::Fast,
                };
                self.keep(|k| k.pace = pace);
                if self.slide_due.is_some() {
                    self.slide_due = Some(self.now() + self.slides.kept.pace.every());
                    self.arm();
                }
            }
            row::EXIT => return self.full_screen(false),
            _ => {}
        }
        Reply::redraw()
    }

    /// Plays the slideshow, starting over at the end of a round without Loop (asking first about
    /// an unsaved turn), or pauses it.
    pub(crate) fn play(&mut self, on: bool) -> Reply {
        self.slide_due = on.then(|| self.now() + self.slides.kept.pace.every());
        self.arm();
        if on && !self.slides.kept.looping && self.slides.at_end(&self.folder) {
            self.slides.restart();
            if !self.slides.kept.shuffle && self.folder.pictures.len() > 1 {
                return self.leave(save::Leave::Step(Step::First));
            }
        }
        Reply::redraw()
    }

    /// Shows or hides the pictures' Titles, now and in later runs.
    fn toggle_titles(&mut self) -> Reply {
        self.keep(|k| k.slide_titles = !k.slide_titles);
        Reply::redraw()
    }

    /// Makes `change`, for this run and later ones.
    fn keep(&mut self, change: impl FnOnce(&mut Kept)) {
        let was = self.slides.kept;
        change(&mut self.slides.kept);
        if let Some(state) = &self.slides.state {
            repriseconf::statefile::save_changes(state, &was, &self.slides.kept);
        }
    }

    /// The Title over the picture a slideshow shows; None without one or with Titles off.
    pub(crate) fn caption(&self) -> Option<&str> {
        let shown = self.slides.on && self.full && self.slides.kept.slide_titles;
        self.picture.as_ref()?.title.as_deref().filter(|_| shown)
    }

    /// The caption over the picture on `c`'s device px, whose (0, 0) is device px `origin`.
    pub(crate) fn draw_caption(
        &self,
        c: &mut Canvas,
        lay: &imageview::Layout,
        origin: (i32, i32),
        ctx: &Ctx,
    ) {
        if let Some(title) = self.caption() {
            let v = lay.device_view();
            let least = (f64::from(ctx.theme.fonts.size_px) * lay.d).round() as u32;
            let px = imageview::caption_px((v.width, v.height), least);
            let r = Rect::new(v.x - origin.0, v.y - origin.1, v.width, v.height);
            imageview::draw_caption(c, &ctx.text, r, title, px);
        }
    }

    /// The slideshow's own keys: Space plays and pauses, the arrows step, T shows the Titles.
    pub(crate) fn slide_key(&mut self, sym: u32) -> Option<Reply> {
        use reprisekit::textedit::keysym;
        if !self.slides.on {
            return None;
        }
        Some(match sym {
            keysym::SPACE => self.play(self.slide_due.is_none()),
            keysym::RIGHT | keysym::KP_RIGHT => self.slide_step(false),
            keysym::LEFT | keysym::KP_LEFT => self.slide_step(true),
            _ if char::from_u32(sym).is_some_and(|c| c.eq_ignore_ascii_case(&'t')) => {
                self.toggle_titles()
            }
            _ => return None,
        })
    }

    /// Next, or with `back` Back; a step that would not move asks nothing about an unsaved turn.
    fn slide_step(&mut self, back: bool) -> Reply {
        if !self.slides.can_step(&self.folder, back) {
            return Reply::none();
        }
        self.go(if back { Step::Previous } else { Step::Next })
    }
}

fn mi(label: &str, key: &str) -> MenuItem {
    MenuItem::item(label).shortcut(Some(key.into()))
}

fn radio(label: &str, on: bool) -> MenuItem {
    MenuItem::item(label).checked(on).radio(true)
}
