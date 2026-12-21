//! Window rules (`[[window_rules]]`) and remembered window geometry: what a new window asks of its
//! placement, applied by `window.rs` at map.

use serde::{Deserialize, Serialize};

use crate::outputset::MonitorId;

pub use repriseconf::glob::glob;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    Normal,
    Maximized,
    Minimized,
    Fullscreen,
}

impl WindowState {
    pub const ALL: [WindowState; 4] = [
        WindowState::Normal,
        WindowState::Maximized,
        WindowState::Minimized,
        WindowState::Fullscreen,
    ];

    pub fn name(self) -> &'static str {
        match self {
            WindowState::Normal => "normal",
            WindowState::Maximized => "maximized",
            WindowState::Minimized => "minimized",
            WindowState::Fullscreen => "fullscreen",
        }
    }

    pub fn parse(s: &str) -> Option<WindowState> {
        WindowState::ALL.into_iter().find(|w| w.name() == s)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowRule {
    pub app_id: String,
    pub title: Option<String>,
    pub size: Option<(i32, i32)>,
    pub position: Option<(i32, i32)>,
    pub output: Option<String>,
    pub state: Option<WindowState>,
    /// 0-based; the file counts from 1.
    pub desktop: Option<usize>,
    pub always_on_top: Option<bool>,
    pub sticky: Option<bool>,
    /// Windows matching rules with the same name share one tab group.
    pub tab_group: Option<String>,
    /// Written by the window menu's Always Open Here (`from_menu = true`), which checks, replaces
    /// and removes it.
    pub from_menu: bool,
}

impl WindowRule {
    pub fn matches(&self, app_id: &str, title: &str) -> bool {
        glob(&self.app_id, app_id) && self.title.as_deref().is_none_or(|t| glob(t, title))
    }

    /// The rule Always Open Here writes for `app_id`: frame `at` (the normal frame, relative to
    /// its screen) on monitor `monitor`, maximized or not, on top and sticky only when set.
    pub fn open_here(
        app_id: &str,
        monitor: String,
        at: &Remembered,
        on_top: bool,
        sticky: bool,
    ) -> WindowRule {
        let side = |v: i32| v.clamp(1, 32767);
        let coord = |v: i32| v.clamp(-32768, 32767);
        WindowRule {
            app_id: app_id.into(),
            size: Some((side(at.width), side(at.height))),
            position: Some((coord(at.x), coord(at.y))),
            output: Some(monitor),
            state: Some(if at.maximized {
                WindowState::Maximized
            } else {
                WindowState::Normal
            }),
            always_on_top: on_top.then_some(true),
            sticky: sticky.then_some(true),
            from_menu: true,
            ..WindowRule::default()
        }
    }

    /// The rule as a `[[window_rules]]` table, with only the keys it sets.
    pub fn to_table(&self) -> toml_edit::Table {
        use toml_edit::{Array, value};
        let pair = |(a, b): (i32, i32)| value(Array::from_iter([i64::from(a), i64::from(b)]));
        let mut t = toml_edit::Table::new();
        t["app_id"] = value(&self.app_id);
        if let Some(s) = &self.title {
            t["title"] = value(s);
        }
        if let Some(s) = self.size {
            t["size"] = pair(s);
        }
        if let Some(p) = self.position {
            t["position"] = pair(p);
        }
        if let Some(o) = &self.output {
            t["output"] = value(o);
        }
        if let Some(s) = self.state {
            t["state"] = value(s.name());
        }
        if let Some(d) = self.desktop {
            t["desktop"] = value(d as i64 + 1);
        }
        if let Some(on) = self.always_on_top {
            t["always_on_top"] = value(on);
        }
        if let Some(on) = self.sticky {
            t["sticky"] = value(on);
        }
        if let Some(g) = &self.tab_group {
            t["tab_group"] = value(g);
        }
        if self.from_menu {
            t["from_menu"] = value(true);
        }
        t
    }
}

/// Whether `rules` hold Always Open Here's rule for `app_id`.
pub fn has_open_here(rules: &[WindowRule], app_id: &str) -> bool {
    rules.iter().any(|r| r.from_menu && r.app_id == app_id)
}

/// Drops Always Open Here's rule for `app_id` from `rules` and appends `rule` in its place, so
/// it applies after every hand-written rule.
pub fn put_open_here(rules: &mut Vec<WindowRule>, app_id: &str, rule: Option<WindowRule>) {
    rules.retain(|r| !(r.from_menu && r.app_id == app_id));
    rules.extend(rule);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    At(i32, i32),
    Cascade,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Want {
    pub size: Option<(i32, i32)>,
    pub position: Option<Position>,
    pub output: Option<String>,
    pub state: Option<WindowState>,
    pub desktop: Option<usize>,
    pub always_on_top: Option<bool>,
    pub sticky: Option<bool>,
    pub tab_group: Option<String>,
    /// A normal frame kept at another text size: `size` is left to the program.
    pub rescaled: Option<Rescaled>,
}

impl Want {
    /// This placement, which names the frame a window shows, for a window whose client draws
    /// `shadow` around that frame inside its own.
    pub fn around_shadow(mut self, shadow: crate::raster::Insets) -> Want {
        let s = shadow;
        let grow = |(w, h): (i32, i32)| (w + s.left + s.right, h + s.top + s.bottom);
        self.size = self.size.map(grow);
        self.rescaled = (self.rescaled).map(|r| Rescaled {
            to: grow(r.to),
            kept: grow(r.kept),
        });
        if let Some(Position::At(x, y)) = self.position {
            self.position = Some(Position::At(x - s.left, y - s.top));
        }
        self
    }
}

/// A normal frame kept at another text size than now. The window opens at its program's own
/// size, then takes that size held between the frame it was kept at and that frame scaled by
/// the ratio of the two text sizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rescaled {
    pub to: (i32, i32),
    pub kept: (i32, i32),
}

impl Rescaled {
    /// The frame size of a window that opened at frame size `opening`.
    pub fn size(self, opening: (i32, i32)) -> (i32, i32) {
        let side = |to: i32, kept: i32, opening: i32| opening.clamp(to.min(kept), to.max(kept));
        (
            side(self.to.0, self.kept.0, opening.0),
            side(self.to.1, self.kept.1, opening.1),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remembered {
    pub output: MonitorId,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    #[serde(default)]
    pub maximized: bool,
    /// `[accessibility] text_size` when the frame took its size.
    #[serde(default = "full_size")]
    pub text_size: u32,
    /// `width` and `height` are the client area's, the frame left out, so the window opens at
    /// the same client size under any interface. Without it they are the outer frame's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub client: bool,
    /// `width` and `height` are a size the program took itself, which no one gave it: the next
    /// window opens at the place alone and picks its own size again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub picked: bool,
    /// The size an X11 program gave as the user's (USSize) when it opened, in X pixels: the next
    /// window asking another one keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<(i32, i32)>,
}

fn full_size() -> u32 {
    100
}

impl Remembered {
    /// This memory with the client size of a window whose frame adds `frame` to it.
    pub fn without_frame(self, frame: (i32, i32)) -> Remembered {
        if self.client {
            return self;
        }
        Remembered {
            width: (self.width - frame.0).max(1),
            height: (self.height - frame.1).max(1),
            client: true,
            ..self
        }
    }

    /// This memory with the outer size of a window whose frame adds `frame` to its client.
    pub fn with_frame(&self, frame: (i32, i32)) -> Remembered {
        if !self.client {
            return self.clone();
        }
        Remembered {
            width: self.width + frame.0,
            height: self.height + frame.1,
            client: false,
            ..self.clone()
        }
    }

    /// Where the app's next window opens at `text_size`: a frame kept at another text size
    /// scales by the ratio of the two, so a window that grew or shrank with the text does so
    /// again, but no further than its program's own size ([`Rescaled`]). A maximized one
    /// restores to the scaled size. A size the program picked itself is left out.
    pub fn want(&self, first: bool, text_size: u32) -> Want {
        let kept = (self.width, self.height);
        // A state file edited by hand may say 0.
        let kept_at = match self.text_size {
            0 => full_size(),
            n => n,
        };
        let rescaled = (!self.picked && kept_at != text_size).then(|| {
            let scale = |v: i32| (i64::from(v) * i64::from(text_size) / i64::from(kept_at)) as i32;
            Rescaled {
                to: (scale(kept.0), scale(kept.1)),
                kept,
            }
        });
        let maximized = first && self.maximized;
        Want {
            size: match rescaled {
                Some(s) if maximized => Some(s.to),
                Some(_) => None,
                None => (!self.picked).then_some(kept),
            },
            rescaled: rescaled.filter(|_| !maximized),
            position: Some(if first {
                Position::At(self.x, self.y)
            } else {
                Position::Cascade
            }),
            output: first.then(|| self.output.0.clone()),
            state: (first && self.maximized).then_some(WindowState::Maximized),
            ..Want::default()
        }
    }
}

/// The English titles Firefox and Chromium give a picture-in-picture video's window.
const PICTURE_IN_PICTURE: [&str; 2] = ["Picture-in-Picture", "Picture in picture"];

/// The rules before the config's own: a picture-in-picture window stays on top on every desktop.
fn built_in() -> impl Iterator<Item = WindowRule> {
    PICTURE_IN_PICTURE.into_iter().map(|title| WindowRule {
        app_id: "*".into(),
        title: Some(title.into()),
        always_on_top: Some(true),
        sticky: Some(true),
        ..WindowRule::default()
    })
}

pub fn want(rules: &[WindowRule], app_id: &str, title: &str, base: Want) -> Want {
    let built_in: Vec<WindowRule> = built_in().collect();
    built_in
        .iter()
        .chain(rules)
        .filter(|r| r.matches(app_id, title))
        .fold(base, |mut w, r| {
            fn over<T: Clone>(slot: &mut Option<T>, v: &Option<T>) {
                if v.is_some() {
                    slot.clone_from(v);
                }
            }
            over(&mut w.size, &r.size);
            if r.size.is_some() {
                w.rescaled = None;
            }
            over(
                &mut w.position,
                &r.position.map(|(x, y)| Position::At(x, y)),
            );
            over(&mut w.output, &r.output);
            over(&mut w.state, &r.state);
            over(&mut w.desktop, &r.desktop);
            over(&mut w.always_on_top, &r.always_on_top);
            over(&mut w.sticky, &r.sticky);
            over(&mut w.tab_group, &r.tab_group);
            w
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(app_id: &str) -> WindowRule {
        WindowRule {
            app_id: app_id.into(),
            ..WindowRule::default()
        }
    }

    #[test]
    fn a_picture_in_picture_window_stays_on_top_on_every_desktop_unless_a_rule_says_not() {
        let pip = want(&[], "firefox", "Picture-in-Picture", Want::default());
        assert_eq!((pip.always_on_top, pip.sticky), (Some(true), Some(true)));
        let chromium = want(&[], "chromium", "Picture in picture", Want::default());
        assert_eq!(chromium.always_on_top, Some(true));
        assert_eq!(
            want(&[], "firefox", "Mozilla Firefox", Want::default()),
            Want::default()
        );
        let off = WindowRule {
            title: Some("Picture-in-Picture".into()),
            always_on_top: Some(false),
            ..rule("firefox")
        };
        let kept = want(&[off], "firefox", "Picture-in-Picture", Want::default());
        assert_eq!((kept.always_on_top, kept.sticky), (Some(false), Some(true)));
    }

    #[test]
    fn a_translated_picture_in_picture_title_needs_its_own_rule() {
        for title in ["Bild-im-Bild", "Bild im Bild"] {
            assert_eq!(
                want(&[], "firefox", title, Want::default()),
                Want::default()
            );
        }
        let german = WindowRule {
            title: Some("Bild-im-Bild".into()),
            always_on_top: Some(true),
            sticky: Some(true),
            ..rule("*")
        };
        let pip = want(&[german], "firefox", "Bild-im-Bild", Want::default());
        assert_eq!((pip.always_on_top, pip.sticky), (Some(true), Some(true)));
    }

    #[test]
    fn a_rule_with_a_title_needs_both_to_match() {
        let r = WindowRule {
            title: Some("*Mail*".into()),
            ..rule("firefox")
        };
        assert!(r.matches("firefox", "Inbox - Mail - Firefox"));
        assert!(!r.matches("firefox", "News"));
        assert!(!r.matches("chromium", "Mail"));
        assert!(rule("firefox").matches("firefox", ""));
    }

    #[test]
    fn remembered_geometry_opens_the_first_window_there_and_cascades_the_rest() {
        let m = Remembered {
            output: "DP-1".into(),
            x: 100,
            y: 80,
            width: 640,
            height: 480,
            maximized: true,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        };
        assert_eq!(
            m.want(true, 100),
            Want {
                size: Some((640, 480)),
                position: Some(Position::At(100, 80)),
                output: Some("DP-1".into()),
                state: Some(WindowState::Maximized),
                ..Want::default()
            }
        );
        assert_eq!(
            m.want(false, 100),
            Want {
                size: Some((640, 480)),
                position: Some(Position::Cascade),
                ..Want::default()
            }
        );
    }

    #[test]
    fn a_frame_kept_at_another_text_size_scales_toward_the_programs_size() {
        let m = Remembered {
            output: "DP-1".into(),
            x: 100,
            y: 80,
            width: 1088,
            height: 976,
            maximized: false,
            text_size: 200,
            client: false,
            picked: false,
            asked: None,
        };
        let opened = |pct: u32, opening: (i32, i32)| {
            let want = m.want(true, pct);
            want.size.or(want.rescaled.map(|s| s.size(opening)))
        };
        assert_eq!(opened(100, (500, 400)), Some((544, 488)));
        assert_eq!(opened(150, (500, 400)), Some((816, 732)));
        assert_eq!(opened(200, (500, 400)), Some((1088, 976)), "the same size");
        let zero = Remembered {
            text_size: 0,
            ..m.clone()
        };
        assert_eq!(
            zero.want(true, 100).size,
            Some((1088, 976)),
            "a text size of 0 reads as 100"
        );
        assert_eq!(
            opened(100, (766, 709)),
            Some((766, 709)),
            "no smaller than the program opens at"
        );
        assert_eq!(
            opened(100, (1200, 709)),
            Some((1088, 709)),
            "nor larger than it was kept"
        );
        assert_eq!(
            m.want(true, 100).size,
            None,
            "the program picks its size first"
        );
        let maximized = Remembered {
            maximized: true,
            ..m.clone()
        };
        assert_eq!(maximized.want(true, 100).size, Some((544, 488)));
        assert_eq!(maximized.want(true, 100).rescaled, None);
        let rule = WindowRule {
            size: Some((800, 600)),
            ..rule("app")
        };
        let ruled = want(&[rule], "app", "", m.want(true, 100));
        assert_eq!(
            (ruled.size, ruled.rescaled),
            (Some((800, 600)), None),
            "a rule's size wins"
        );
        let small = Remembered {
            text_size: 100,
            client: false,
            ..m.clone()
        };
        let grown = |opening: (i32, i32)| {
            let want = small.want(true, 200);
            want.size.or(want.rescaled.map(|s| s.size(opening)))
        };
        assert_eq!(
            grown((1520, 1100)),
            Some((1520, 1100)),
            "kept smaller: grows"
        );
        assert_eq!(
            grown((500, 400)),
            Some((1088, 976)),
            "no smaller than it was kept"
        );
        assert_eq!(
            grown((3000, 900)),
            Some((2176, 976)),
            "nor larger than twice that"
        );
        let old: Remembered =
            toml::from_str("output = \"DP-1\"\nx = 0\ny = 0\nwidth = 900\nheight = 700\n").unwrap();
        assert_eq!(old.text_size, 100, "a frame kept before the text size was");
    }

    #[test]
    fn rules_beat_memory_field_by_field_and_later_rules_win() {
        let base = Remembered {
            output: "DP-1".into(),
            x: 100,
            y: 80,
            width: 640,
            height: 480,
            maximized: true,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        }
        .want(true, 100);
        let rules = [
            WindowRule {
                size: Some((800, 600)),
                desktop: Some(1),
                ..rule("foot")
            },
            WindowRule {
                state: Some(WindowState::Normal),
                always_on_top: Some(true),
                ..rule("f*")
            },
            WindowRule {
                size: Some((1, 1)),
                ..rule("kitty")
            },
            WindowRule {
                desktop: Some(2),
                title: Some("build".into()),
                tab_group: Some("shells".into()),
                ..rule("foot")
            },
        ];
        let w = want(&rules, "foot", "shell", base.clone());
        assert_eq!(
            w,
            Want {
                size: Some((800, 600)),
                position: Some(Position::At(100, 80)),
                output: Some("DP-1".into()),
                state: Some(WindowState::Normal),
                desktop: Some(1),
                always_on_top: Some(true),
                sticky: None,
                tab_group: None,
                rescaled: None,
            }
        );
        let build = want(&rules, "foot", "build", base);
        assert_eq!(build.desktop, Some(2));
        assert_eq!(build.tab_group.as_deref(), Some("shells"));
        assert_eq!(want(&[], "foot", "", Want::default()), Want::default());
    }

    #[test]
    fn always_open_here_pins_the_frame_screen_and_set_flags_only() {
        let at = Remembered {
            output: "DP-1".into(),
            x: 120,
            y: -8,
            width: 700,
            height: 500,
            maximized: false,
            text_size: 150,
            client: false,
            picked: false,
            asked: None,
        };
        let r = WindowRule::open_here("foot", "Dell|U2720Q|ABC".into(), &at, false, false);
        assert_eq!(
            r,
            WindowRule {
                size: Some((700, 500)),
                position: Some((120, -8)),
                output: Some("Dell|U2720Q|ABC".into()),
                state: Some(WindowState::Normal),
                from_menu: true,
                ..rule("foot")
            }
        );
        let max = Remembered {
            maximized: true,
            ..at
        };
        let r = WindowRule::open_here("foot", "eDP-1".into(), &max, true, true);
        assert_eq!(r.state, Some(WindowState::Maximized));
        assert_eq!(r.size, Some((700, 500)), "the restored size");
        assert_eq!((r.always_on_top, r.sticky), (Some(true), Some(true)));
        assert_eq!(r.desktop, None);
        assert_eq!(r.title, None);
    }

    #[test]
    fn open_here_replaces_its_own_rule_last_and_keeps_hand_written_ones() {
        let hand = WindowRule {
            size: Some((300, 200)),
            ..rule("foot")
        };
        let mine = |x: i32| WindowRule {
            position: Some((x, 0)),
            from_menu: true,
            ..rule("foot")
        };
        let other = WindowRule {
            from_menu: true,
            ..rule("kitty")
        };
        let mut rules = vec![mine(1), hand.clone(), other.clone()];
        assert!(has_open_here(&rules, "foot"));
        assert!(!has_open_here(std::slice::from_ref(&hand), "foot"));
        put_open_here(&mut rules, "foot", Some(mine(2)));
        assert_eq!(rules, [hand.clone(), other.clone(), mine(2)]);
        put_open_here(&mut rules, "foot", None);
        assert_eq!(rules, [hand, other]);
    }

    #[test]
    fn state_names_round_trip() {
        for s in WindowState::ALL {
            assert_eq!(WindowState::parse(s.name()), Some(s));
        }
        assert_eq!(WindowState::parse("Maximized"), None);
    }
}
