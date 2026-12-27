//! Region select for a screenshot or a screen recording, which V switches: the screen dims, a drag
//! keeps a rectangle, and a click picks the point, whose window the host takes. For a screenshot
//! an app asked for, V and a click do nothing: the app opens the overlay when it likes, so a click
//! meant for a window must not take it.
//!
//! By keys, Tab, Shift+Tab or the arrows step through the windows the host listed, Shift+arrows
//! mark an area from the middle of the screen, which the arrows alone then move, and S steps
//! through the screens. Enter takes what is marked. An app's screenshot takes no window by keys.

use crate::access::{self, Tree, accesskit};
use crate::controls::askingapp::{AskingApp, id_said, kept_end};
use crate::controls::tooltip::{draw_noted_tip, draw_tip, noted_tip_size, tip_size};
use crate::keycap::shown_chord;
use crate::raster::{Canvas, Rect};
use crate::text::{TextRenderer, wrap};
use crate::textedit::keysym;
use crate::theme::{Theme, small_print};
use accesskit::NodeId;

/// How far the pointer moves (either axis, logical px) before a press becomes a drag.
pub const DRAG_PX: i32 = 4;

/// The dim over everything outside the selection: black at 40 %, premultiplied ARGB.
pub const DIM: u32 = 0x6600_0000;
pub const BORDER: u32 = 0xffff_ffff;

/// The size tip's distance from the pointer, on its other side where it would leave the screen.
pub const READOUT_OFFSET: i32 = 16;

/// The mode tip's distance from the top or the bottom of the pointer's screen.
pub const MODE_TOP: i32 = 24;

/// The mode tip's least distance from the sides of the pointer's screen.
pub const MODE_MARGIN: i32 = 8;

/// How far (logical px) an arrow moves a keyed area, or Shift+arrow moves its edge.
pub const KEY_STEP: i32 = 10;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionSelect {
    anchor: Option<(i32, i32)>,
    pointer: (i32, i32),
    dragging: bool,
    record: bool,
    /// The app the screenshot goes to.
    app: Option<AskingApp>,
    /// The windows Tab steps through, topmost first, each with its title.
    windows: Vec<(Rect, String)>,
    /// The screens S steps through, left to right, each with its name.
    screens: Vec<(Rect, String)>,
    /// What the keys marked, while no drag is going.
    keyed: Option<Keyed>,
    /// The last layout put the mode tip at the screen bottom ([`keep_mode`](Self::keep_mode)).
    mode_low: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keyed {
    /// An index into `windows`.
    Window(usize),
    Area(Rect),
    Screen(Rect),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Cancel,
    Region(Rect),
    /// A window of [`RegionSelect::with_windows`], by its place in the list.
    Window(usize),
    Point(i32, i32),
}

impl RegionSelect {
    pub fn new(pointer: (i32, i32), record: bool) -> RegionSelect {
        RegionSelect { pointer, record, ..RegionSelect::default() }
    }

    pub fn for_app(pointer: (i32, i32), app: AskingApp) -> RegionSelect {
        RegionSelect { pointer, app: Some(app), ..RegionSelect::default() }
    }

    /// The windows Tab steps through, topmost first, each the area it takes and its title.
    pub fn with_windows(self, windows: Vec<(Rect, String)>) -> RegionSelect {
        RegionSelect { windows, ..self }
    }

    pub fn with_screens(self, mut screens: Vec<(Rect, String)>) -> RegionSelect {
        screens.sort_by_key(|(r, _)| (r.x, r.y));
        screens.dedup_by_key(|(r, _)| *r);
        RegionSelect { screens, ..self }
    }

    pub fn app(&self) -> Option<&AskingApp> {
        self.app.as_ref()
    }

    pub fn set_app_id(&mut self, id: &str) {
        if let Some(app) = &mut self.app {
            app.id = id.into();
        }
    }

    pub fn records(&self) -> bool {
        self.record
    }

    pub fn toggle_record(&mut self) -> Event {
        if self.app.is_some() {
            return Event::None;
        }
        self.record = !self.record;
        Event::Redraw
    }

    pub fn press(&mut self, p: (i32, i32)) -> Event {
        self.keyed = None;
        self.anchor = Some(p);
        self.pointer = p;
        self.dragging = false;
        Event::Redraw
    }

    /// None before a drag: only the screen of the tips hangs on the pointer then.
    pub fn motion(&mut self, p: (i32, i32)) -> Event {
        self.pointer = p;
        if let Some((ax, ay)) = self.anchor
            && ((p.0 - ax).abs() >= DRAG_PX || (p.1 - ay).abs() >= DRAG_PX)
        {
            self.dragging = true;
        }
        if self.dragging { Event::Redraw } else { Event::None }
    }

    /// A drag that ends where it began is Cancel; a click for an app picks nothing.
    pub fn release(&mut self, p: (i32, i32)) -> Event {
        self.motion(p);
        let Some(anchor) = self.anchor else {
            return Event::None;
        };
        if !self.dragging && self.app.is_some() {
            self.anchor = None;
            return Event::Redraw;
        }
        if !self.dragging {
            return Event::Point(anchor.0, anchor.1);
        }
        match self.selection() {
            Some(r) if !r.is_empty() => Event::Region(r),
            _ => Event::Cancel,
        }
    }

    pub fn escape(&mut self) -> Event {
        Event::Cancel
    }

    /// A keyed area starts in the middle of `screen` and stays inside `area`.
    pub fn key(&mut self, sym: u32, shift: bool, screen: Rect, area: Rect) -> Event {
        let (dx, dy) = match sym {
            keysym::ESCAPE => return self.escape(),
            V | V_UPPER => return self.toggle_record(),
            S | S_UPPER => return self.step_screen(screen),
            keysym::RETURN | keysym::KP_ENTER => return self.take(),
            keysym::TAB => return self.step_window(if shift { -1 } else { 1 }),
            keysym::ISO_LEFT_TAB => return self.step_window(-1),
            keysym::LEFT | keysym::KP_LEFT => (-1, 0),
            keysym::RIGHT | keysym::KP_RIGHT => (1, 0),
            keysym::UP | keysym::KP_UP => (0, -1),
            keysym::DOWN | keysym::KP_DOWN => (0, 1),
            _ => return Event::None,
        };
        if self.anchor.is_some() {
            return Event::None;
        }
        let (cx, cy) = (screen.x + screen.width / 2, screen.y + screen.height / 2);
        let r = match self.keyed {
            Some(Keyed::Area(r)) => r,
            _ if shift => Rect::new(cx, cy, 0, 0),
            _ => return self.step_window(dx + dy),
        };
        let r = if shift {
            let w = (r.width + dx * KEY_STEP).min(area.right() - r.x).max(0);
            let h = (r.height + dy * KEY_STEP).min(area.bottom() - r.y).max(0);
            Rect::new(r.x, r.y, w, h)
        } else {
            let x = (r.x + dx * KEY_STEP).min(area.right() - r.width).max(area.x);
            let y = (r.y + dy * KEY_STEP).min(area.bottom() - r.height).max(area.y);
            Rect::new(x, y, r.width, r.height)
        };
        self.keyed = Some(Keyed::Area(r));
        Event::Redraw
    }

    /// Marks the next window (`by` 1) or the one before (-1), round the list.
    fn step_window(&mut self, by: i32) -> Event {
        let n = self.windows.len() as i32;
        if self.app.is_some() || n == 0 || self.anchor.is_some() {
            return Event::None;
        }
        let at = match self.keyed {
            Some(Keyed::Window(i)) => (i as i32 + by).rem_euclid(n),
            _ if by < 0 => n - 1,
            _ => 0,
        };
        self.keyed = Some(Keyed::Window(at as usize));
        Event::Redraw
    }

    /// A `screen` not in the list (the tips in a gap between screens) marks the first.
    fn step_screen(&mut self, screen: Rect) -> Event {
        let at = |r: Rect| self.screens.iter().position(|(s, _)| *s == r);
        let i = match self.keyed {
            Some(Keyed::Screen(r)) => at(r).map_or(0, |i| (i + 1) % self.screens.len()),
            _ => at(screen).unwrap_or(0),
        };
        match self.screens.get(i) {
            Some(&(r, _)) if self.anchor.is_none() => {
                self.keyed = Some(Keyed::Screen(r));
                Event::Redraw
            }
            _ => Event::None,
        }
    }

    fn take(&mut self) -> Event {
        if let (Some(Keyed::Window(i)), None) = (self.keyed, self.anchor) {
            return Event::Window(i);
        }
        match self.selection() {
            Some(r) if self.anchor.is_none() && !r.is_empty() => Event::Region(r),
            _ => Event::None,
        }
    }

    /// Keeps a mode tip at the screen bottom there for the next layout, while it covers nothing.
    pub fn keep_mode(&mut self, lay: &Layout) {
        self.mode_low = lay.mode_low;
    }

    /// The dragged rectangle, the pointer's corner exclusive, else what the keys marked.
    pub fn selection(&self) -> Option<Rect> {
        let Some((ax, ay)) = self.anchor.filter(|_| self.dragging) else {
            return match self.keyed? {
                Keyed::Window(i) => self.windows.get(i).map(|(r, _)| *r),
                Keyed::Area(r) | Keyed::Screen(r) => Some(r),
            };
        };
        let (px, py) = self.pointer;
        Some(Rect::new(ax.min(px), ay.min(py), (px - ax).abs(), (py - ay).abs()))
    }

    /// The name of the window or the screen that the keys marked.
    fn marked(&self) -> Option<&str> {
        let (_, name) = match self.keyed? {
            Keyed::Window(i) => self.windows.get(i),
            Keyed::Screen(r) => self.screens.iter().find(|(s, _)| *s == r),
            Keyed::Area(_) => None,
        }?;
        Some(name).filter(|n| !n.is_empty()).map(String::as_str)
    }

    /// The pointer, or the bottom right corner of what the keys marked, on its main screen.
    pub fn spot(&self, screens: &[Rect]) -> (i32, i32) {
        match self.selection() {
            Some(r) if !self.dragging => {
                let r = (screens.iter())
                    .map(|s| r.intersect(s))
                    .filter(|s| !s.is_empty())
                    .max_by_key(|s| i64::from(s.width) * i64::from(s.height))
                    .unwrap_or(r);
                (r.right() - 1, r.bottom() - 1)
            }
            _ => self.pointer,
        }
    }
}

const V: u32 = b'v' as u32;
const V_UPPER: u32 = b'V' as u32;
const S: u32 = b's' as u32;
const S_UPPER: u32 = b'S' as u32;

/// Where everything goes, in the coordinates of `area`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// Filled with `DIM`: `area` less the selection.
    pub dim: Vec<Rect>,
    /// Filled with `BORDER`, over the dim.
    pub border: Vec<Rect>,
    /// The size tip, while something is selected.
    pub readout: Option<Rect>,
    /// The mode tip, centred at the top or the bottom of the pointer's screen.
    pub mode: Rect,
    pub mode_low: bool,
    /// The mode tip's text, wrapped to fit the pointer's screen at its scale, for [`draw_mode`].
    pub mode_label: String,
    /// Which line of it is the app id, in small print.
    pub mode_id: Option<usize>,
    /// The output scale `mode_label` was wrapped for.
    pub scale: i32,
}

/// `area` is every output, `screen` the pointer's at `scale`; `theme` and `text` are at scale 1.
pub fn layout(
    m: &RegionSelect,
    text: &TextRenderer,
    theme: &Theme,
    area: Rect,
    screen: Rect,
    scale: i32,
) -> Layout {
    debug_assert_eq!(theme.scale, 1, "layout scales the theme itself");
    let ModeTip { label: mode_label, id: mode_id, size } =
        mode_tip(&mode_parts(m), text, theme, screen.width, scale);
    let sel = m.selection().map(|s| s.intersect(&area));
    let readout =
        sel.map(|sel| place_readout(m.spot(&[screen]), tip_size(text, theme, &label(sel)), screen));
    let (mode, mode_low) = place_mode(size, screen, sel, readout, m.mode_low && m.dragging);
    let Some(sel) = sel else {
        return Layout {
            dim: vec![area],
            border: Vec::new(),
            readout: None,
            mode,
            mode_low,
            mode_label,
            mode_id,
            scale,
        };
    };
    let (dim, border) = (area.around(&sel), sel.inset(-1).around(&sel));
    let keep = |rs: [Rect; 4]| -> Vec<Rect> {
        rs.iter().map(|r| r.intersect(&area)).filter(|r| !r.is_empty()).collect()
    };
    let (dim, border) = (keep(dim), keep(border));
    Layout { dim, border, readout, mode, mode_low, mode_label, mode_id, scale }
}

/// The mode tip as a reader hears it.
pub fn mode_text(m: &RegionSelect) -> String {
    parts_said(&mode_parts(m))
}

/// What an overlay's tip says: what it does, the app id under that and the keys.
pub(crate) type Parts = (String, Option<String>, String);

pub(crate) fn parts_said((mode, id, keys): &Parts) -> String {
    let id = id.as_deref().map(id_said);
    let id = id.as_deref();
    [Some(mode.as_str()), id, Some(keys)].into_iter().flatten().collect::<Vec<_>>().join("\n")
}

fn mode_parts(m: &RegionSelect) -> Parts {
    let (v, s) = (shown_chord("V"), shown_chord("S"));
    let (tab, shift, enter) = (shown_chord("Tab"), shown_chord("Shift"), shown_chord("Enter"));
    let app = m.app.as_ref().map(AskingApp::said);
    let (mode, keys) = match (app.as_deref(), m.record) {
        (Some(""), _) => (tr!("regionselect-shot-app"), None),
        (Some(app), _) => (tr!("regionselect-shot-for", app = app), None),
        (None, false) => (tr!("regionselect-shot", v = v), Some(tab)),
        (None, true) => (tr!("regionselect-record", v = v), Some(tab)),
    };
    let esc = shown_chord("Esc");
    let keys = match keys {
        Some(tab) => {
            tr!("regionselect-keys", tab = tab, s = s, shift = shift, enter = enter, esc = esc)
        }
        None => tr!("regionselect-keys-area", s = s, shift = shift, enter = enter, esc = esc),
    };
    let id = m.app.as_ref().and_then(|app| app.id_under(&mode));
    (mode, id, keys)
}

/// An overlay's tip for a screen `screen_w` wide at `scale`: its lines, which of them is the app
/// id, and its logical size. `theme` and `text` are at scale 1.
pub struct ModeTip {
    pub(crate) label: String,
    pub(crate) id: Option<usize>,
    pub(crate) size: (i32, i32),
}

pub(crate) fn mode_tip(
    parts: &Parts,
    text: &TextRenderer,
    theme: &Theme,
    screen_w: i32,
    scale: i32,
) -> ModeTip {
    let (scaled, t) = (theme.scaled(scale), text.for_output(scale));
    let (label, id) = mode_label(parts, t, &scaled, screen_w);
    let (w, h) = noted_tip_size(t, &scaled, &label, id);
    let size = ((w + scale - 1) / scale, (h + scale - 1) / scale);
    ModeTip { label, id, size }
}

/// Wrapped so its tip fits `screen_w` logical px less `MODE_MARGIN` each side, and which line is
/// the app id, cut to one.
fn mode_label(
    parts: &Parts,
    text: &TextRenderer,
    theme: &Theme,
    screen_w: i32,
) -> (String, Option<usize>) {
    let (mode, id, keys) = parts;
    let room = (screen_w - 2 * MODE_MARGIN) * theme.scale - tip_size(text, theme, "").0;
    let px = theme.fonts.size_px;
    let text = text.lang_of(&parts_said(parts));
    let mut lines = wrap(text, mode, room, px);
    let at = id.as_ref().map(|id| {
        let cut = text.ellipsize_keeping(id, kept_end(id), room, false, small_print(px));
        lines.push(cut.into_owned());
        lines.len() - 1
    });
    lines.extend(wrap(text, keys, room, px));
    (lines.join("\n"), at)
}

/// At the top of `screen`, or at its bottom (true) when that covers neither `sel` nor `readout`
/// and either the top would cover `sel` or the tip is `low` already.
pub(crate) fn place_mode(
    (w, h): (i32, i32),
    screen: Rect,
    sel: Option<Rect>,
    readout: Option<Rect>,
    low: bool,
) -> (Rect, bool) {
    let x = (screen.x + (screen.width - w) / 2).max(screen.x);
    let top = Rect::new(x, screen.y + MODE_TOP, w, h);
    let bottom = Rect::new(x, screen.bottom() - MODE_TOP - h, w, h);
    let covers = |r: Rect, o: Option<Rect>| o.is_some_and(|o| r.intersects(o));
    let clear = !covers(bottom, sel) && !covers(bottom, readout);
    match clear && (low || covers(top, sel)) {
        true => (bottom, true),
        false => (top, false),
    }
}

fn label(sel: Rect) -> String {
    format!("{} x {}", sel.width, sel.height)
}

/// On the other side of `p` on an axis where it would run past `screen`.
fn place_readout(p: (i32, i32), (w, h): (i32, i32), screen: Rect) -> Rect {
    let along = |p: i32, len: i32, lo: i32, hi: i32| {
        let after = p + READOUT_OFFSET;
        let at = if after + len > hi { p - READOUT_OFFSET - len } else { after };
        at.min(hi - len).max(lo)
    };
    Rect::new(
        along(p.0, w, screen.x, screen.right()),
        along(p.1, h, screen.y, screen.bottom()),
        w,
        h,
    )
}

/// The size tip, while something is selected.
pub fn draw_readout(theme: &Theme, text: &TextRenderer, m: &RegionSelect) -> Option<Canvas> {
    m.selection().map(|sel| draw_tip(theme, text, &label(sel)))
}

/// The mode tip with the lines `lay` wrapped, drawn at the scale `lay` was laid out for.
pub fn draw_mode(theme: &Theme, text: &TextRenderer, lay: &Layout) -> Canvas {
    debug_assert_eq!(theme.scale, lay.scale, "the mode tip draws at its layout's scale");
    draw_noted_tip(theme, text, &lay.mode_label, lay.mode_id)
}

pub fn access(m: &RegionSelect, lay: &Layout, tree: &mut Tree, parent: NodeId) {
    let mode = mode_text(m);
    tree.push(parent, "mode", access::static_text(lay.mode, &mode, true));
    if m.app.is_some() {
        tree.ask(mode);
    }
    if let (Some(r), Some(sel)) = (lay.readout, m.selection()) {
        let size = label(sel);
        let said = match m.marked() {
            Some(name) => tr!("regionselect-marked", name = name, size = size),
            None => size,
        };
        tree.push(parent, "size", access::live_text(r, &said));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::accesskit::Role;
    use crate::theme::FontConfig;

    fn paint() -> AskingApp {
        AskingApp { name: "Paint".into(), id: "org.example.Paint".into() }
    }

    fn dragged(from: (i32, i32), to: (i32, i32)) -> RegionSelect {
        let mut m = RegionSelect::new(from, false);
        m.press(from);
        m.motion(to);
        m
    }

    #[test]
    fn a_drag_in_any_direction_keeps_the_same_rectangle() {
        let want = Rect::new(100, 100, 200, 100);
        for (from, to) in [
            ((100, 100), (300, 200)),
            ((300, 200), (100, 100)),
            ((300, 100), (100, 200)),
            ((100, 200), (300, 100)),
        ] {
            let mut m = dragged(from, to);
            assert_eq!(m.release(to), Event::Region(want), "{from:?} to {to:?}");
        }
    }

    #[test]
    fn a_press_that_stays_within_drag_px_is_a_click_on_its_point() {
        let mut m = RegionSelect::new((0, 0), false);
        m.press((50, 60));
        assert_eq!(m.motion((53, 57)), Event::None);
        assert_eq!(m.selection(), None);
        assert_eq!(m.release((53, 57)), Event::Point(50, 60));
    }

    #[test]
    fn a_click_for_an_app_picks_nothing_and_a_drag_after_it_still_picks() {
        let mut m = RegionSelect::for_app((0, 0), paint());
        m.press((50, 60));
        assert_eq!(m.release((51, 60)), Event::Redraw);
        assert_eq!(m.selection(), None, "the click leaves no anchor");
        m.press((10, 10));
        m.motion((40, 30));
        assert_eq!(m.release((40, 30)), Event::Region(Rect::new(10, 10, 30, 20)));
    }

    #[test]
    fn a_drag_that_comes_back_to_its_start_cancels() {
        let mut m = dragged((50, 50), (80, 80));
        assert_eq!(m.release((50, 50)), Event::Cancel);
    }

    #[test]
    fn escape_cancels_and_a_release_without_a_press_does_nothing() {
        let mut m = RegionSelect::new((0, 0), false);
        assert_eq!(m.release((10, 10)), Event::None);
        assert_eq!(m.escape(), Event::Cancel);
    }

    #[test]
    fn before_a_drag_the_whole_area_is_dimmed_and_nothing_else_is_shown() {
        let text = TextRenderer::load(&FontConfig::default());
        let area = Rect::new(0, 0, 800, 600);
        let lay =
            layout(&RegionSelect::new((5, 5), false), &text, &Theme::default(), area, area, 1);
        assert_eq!(lay.dim, vec![area]);
        assert!(lay.border.is_empty());
        assert_eq!(lay.readout, None);
    }

    #[test]
    fn the_dim_goes_around_the_selection_with_a_border_just_outside_it() {
        let text = TextRenderer::load(&FontConfig::default());
        let area = Rect::new(0, 0, 800, 600);
        let m = dragged((100, 100), (300, 200));
        let lay = layout(&m, &text, &Theme::default(), area, area, 1);
        assert_eq!(
            lay.dim,
            vec![
                Rect::new(0, 0, 800, 100),
                Rect::new(0, 200, 800, 400),
                Rect::new(0, 100, 100, 100),
                Rect::new(300, 100, 500, 100),
            ]
        );
        assert_eq!(
            lay.border,
            vec![
                Rect::new(99, 99, 202, 1),
                Rect::new(99, 200, 202, 1),
                Rect::new(99, 100, 1, 100),
                Rect::new(300, 100, 1, 100),
            ]
        );
    }

    #[test]
    fn the_readout_sits_below_right_of_the_pointer_and_flips_at_the_screen_edge() {
        let screen = Rect::new(0, 0, 800, 600);
        assert_eq!(place_readout((300, 200), (60, 18), screen), Rect::new(316, 216, 60, 18));
        assert_eq!(place_readout((790, 590), (60, 18), screen), Rect::new(714, 556, 60, 18));
        assert_eq!(
            place_readout((20, 590), (60, 18), Rect::new(0, 0, 70, 600)),
            Rect::new(0, 556, 60, 18)
        );
    }

    #[test]
    fn v_switches_the_pick_between_a_screenshot_and_a_recording() {
        let mut m = RegionSelect::new((0, 0), false);
        assert!(!m.records());
        assert_eq!(m.toggle_record(), Event::Redraw);
        assert!(m.records());
        assert!(mode_text(&m).starts_with("Record:"));
        m.toggle_record();
        assert!(mode_text(&m).starts_with("Screenshot:"));
    }

    #[test]
    fn a_screenshot_for_an_app_names_it_and_v_keeps_it_a_screenshot() {
        let mut m = RegionSelect::for_app((0, 0), paint());
        assert_eq!(m.toggle_record(), Event::None);
        assert!(!m.records());
        assert_eq!(
            mode_text(&m),
            "Screenshot for Paint: drag an area.\n\
             The system knows this program by the app ID org.example.Paint.\n\
             Or press S to pick a screen, or hold Shift and press the arrow keys to mark an area, \
             then press Enter. Esc or a right click cancels."
        );
        let m = RegionSelect::for_app((0, 0), AskingApp::default());
        assert!(mode_text(&m).starts_with("Screenshot for an app:"));
        let own = mode_text(&RegionSelect::new((0, 0), false));
        assert!(own.ends_with("Esc or a right click cancels."), "{own}");
    }

    const SCREEN: Rect = Rect::new(0, 0, 800, 600);
    const WINDOWS: [Rect; 3] =
        [Rect::new(10, 10, 200, 100), Rect::new(300, 50, 400, 300), Rect::new(500, 400, 100, 100)];

    /// "1" and on, by the place in `rects`.
    fn named(rects: &[Rect]) -> Vec<(Rect, String)> {
        (1..).zip(rects).map(|(n, &r)| (r, n.to_string())).collect()
    }

    fn keyed(m: &mut RegionSelect, sym: u32, shift: bool) -> Event {
        m.key(sym, shift, SCREEN, SCREEN)
    }

    #[test]
    fn tab_and_the_arrows_step_round_the_windows_and_enter_takes_the_marked_one() {
        let mut m = RegionSelect::new((0, 0), false).with_windows(named(&WINDOWS));
        assert_eq!(keyed(&mut m, keysym::RETURN, false), Event::None);
        assert_eq!(keyed(&mut m, keysym::TAB, false), Event::Redraw);
        assert_eq!(m.selection(), Some(WINDOWS[0]));
        keyed(&mut m, keysym::RIGHT, false);
        assert_eq!(m.selection(), Some(WINDOWS[1]));
        keyed(&mut m, keysym::DOWN, false);
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(m.selection(), Some(WINDOWS[0]), "Tab wraps to the first");
        keyed(&mut m, keysym::ISO_LEFT_TAB, true);
        assert_eq!(m.selection(), Some(WINDOWS[2]), "Shift+Tab wraps to the last");
        keyed(&mut m, keysym::LEFT, false);
        assert_eq!(m.selection(), Some(WINDOWS[1]));
        assert_eq!(m.spot(&[SCREEN]), (699, 349), "the size tip follows the mark");
        assert_eq!(keyed(&mut m, keysym::KP_ENTER, false), Event::Window(1));
        let mut m = RegionSelect::new((0, 0), false);
        assert_eq!(keyed(&mut m, keysym::TAB, false), Event::None, "no windows");
        assert_eq!(m.selection(), None);
    }

    #[test]
    fn a_window_hanging_past_the_layout_puts_the_spot_on_its_shown_corner() {
        let past = Rect::new(600, 500, 400, 300);
        let mut m = RegionSelect::new((0, 0), false).with_windows(named(&[past]));
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(m.spot(&[SCREEN]), (799, 599));
    }

    #[test]
    fn a_window_hanging_off_the_shorter_screen_puts_the_spot_on_that_screen() {
        let screens = [Rect::new(0, 0, 1920, 1080), Rect::new(1920, 0, 1280, 1024)];
        let hanging = Rect::new(2400, 800, 400, 400);
        let mut m = RegionSelect::new((0, 0), false).with_windows(named(&[hanging]));
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(m.spot(&screens), (2799, 1023));
        let straddling = Rect::new(1800, 100, 400, 200);
        let mut m = RegionSelect::new((0, 0), false).with_windows(named(&[straddling]));
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(m.spot(&screens), (2199, 299), "the screen it covers most");
    }

    #[test]
    fn shift_arrows_size_an_area_from_the_screen_middle_and_the_arrows_move_it() {
        let mut m = RegionSelect::new((0, 0), false).with_windows(named(&WINDOWS));
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(keyed(&mut m, keysym::RIGHT, true), Event::Redraw);
        assert_eq!(m.selection(), Some(Rect::new(400, 300, KEY_STEP, 0)));
        assert_eq!(keyed(&mut m, keysym::RETURN, false), Event::None, "empty");
        for _ in 0..3 {
            keyed(&mut m, keysym::DOWN, true);
        }
        keyed(&mut m, keysym::UP, true);
        keyed(&mut m, keysym::RIGHT, true);
        assert_eq!(m.selection(), Some(Rect::new(400, 300, 20, 20)));
        keyed(&mut m, keysym::LEFT, false);
        keyed(&mut m, keysym::UP, false);
        assert_eq!(m.selection(), Some(Rect::new(390, 290, 20, 20)));
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(m.selection(), Some(WINDOWS[0]), "Tab goes back to the windows");
        keyed(&mut m, keysym::DOWN, true);
        assert_eq!(
            m.selection(),
            Some(Rect::new(400, 300, 0, KEY_STEP)),
            "a new area starts in the middle again"
        );
        assert_eq!(
            keyed(&mut m, keysym::RETURN, false),
            Event::None,
            "an empty area takes nothing"
        );
        for _ in 0..50 {
            keyed(&mut m, keysym::RIGHT, true);
            keyed(&mut m, keysym::DOWN, true);
        }
        for _ in 0..5 {
            keyed(&mut m, keysym::RIGHT, false);
            keyed(&mut m, keysym::DOWN, false);
        }
        assert_eq!(
            m.selection(),
            Some(Rect::new(400, 300, 400, 300)),
            "the area grows and moves only inside the screens"
        );
        for _ in 0..50 {
            keyed(&mut m, keysym::LEFT, false);
        }
        assert_eq!(
            keyed(&mut m, keysym::RETURN, false),
            Event::Region(Rect::new(0, 300, 400, 300))
        );
    }

    #[test]
    fn s_marks_the_tips_screen_then_steps_round_the_screens_left_to_right() {
        let (left, right) = (Rect::new(0, 0, 800, 600), Rect::new(800, 0, 1024, 768));
        let area = Rect::new(0, 0, 1824, 768);
        let mut m = RegionSelect::new((900, 100), false).with_screens(named(&[right, left]));
        assert_eq!(m.key(S, false, right, area), Event::Redraw);
        assert_eq!(m.selection(), Some(right));
        assert_eq!(m.spot(&[left, right]), (1823, 767), "the tips follow the mark");
        m.key(S_UPPER, true, right, area);
        assert_eq!(m.selection(), Some(left), "the next one wraps round");
        m.key(S, false, left, area);
        assert_eq!(m.key(keysym::RETURN, false, right, area), Event::Region(right));
        let mut m = RegionSelect::for_app((0, 0), paint()).with_screens(named(&[left]));
        m.key(S, false, left, area);
        assert_eq!(
            m.key(keysym::RETURN, false, left, area),
            Event::Region(left),
            "an app's screenshot takes a screen too"
        );
    }

    #[test]
    fn s_steps_over_a_mirrored_screen_and_marks_the_first_from_a_gap() {
        let (a, b) = (Rect::new(0, 0, 800, 600), Rect::new(800, 0, 800, 600));
        let area = Rect::new(0, 0, 1600, 600);
        let mut m = RegionSelect::new((0, 0), false).with_screens(named(&[a, b, a]));
        m.key(S, false, a, area);
        m.key(S, false, a, area);
        assert_eq!(m.selection(), Some(b), "the mirror of a is not a stop");
        m.key(S, false, b, area);
        assert_eq!(m.selection(), Some(a));
        let mut m = RegionSelect::new((0, 0), false).with_screens(named(&[b, a]));
        m.key(S, false, area, area);
        assert_eq!(m.selection(), Some(a), "tips off every screen mark the first");
        let mut m = RegionSelect::new((0, 0), false);
        assert_eq!(m.key(S, false, area, area), Event::None, "no screens");
    }

    #[test]
    fn an_apps_screenshot_steps_through_no_window_by_keys_but_takes_an_area() {
        let mut m = RegionSelect::for_app((0, 0), paint()).with_windows(named(&WINDOWS));
        assert_eq!(keyed(&mut m, keysym::TAB, false), Event::None);
        assert_eq!(keyed(&mut m, keysym::RIGHT, false), Event::None);
        assert_eq!(m.selection(), None);
        keyed(&mut m, keysym::RIGHT, true);
        keyed(&mut m, keysym::DOWN, true);
        assert_eq!(
            keyed(&mut m, keysym::RETURN, false),
            Event::Region(Rect::new(400, 300, KEY_STEP, KEY_STEP))
        );
    }

    #[test]
    fn escape_and_v_work_by_key_and_a_press_drops_the_keyed_mark() {
        let mut m = RegionSelect::new((0, 0), false).with_windows(named(&WINDOWS));
        assert_eq!(keyed(&mut m, b'v' as u32, false), Event::Redraw);
        assert!(m.records());
        keyed(&mut m, keysym::TAB, false);
        m.press((5, 5));
        assert_eq!(m.selection(), None);
        assert_eq!(keyed(&mut m, keysym::TAB, false), Event::None, "while held");
        assert_eq!(keyed(&mut m, S, false), Event::None, "while held");
        assert_eq!(keyed(&mut m, keysym::ESCAPE, false), Event::Cancel);
    }

    #[test]
    fn the_mode_tip_sits_top_centre_of_the_pointer_screen() {
        let screen = Rect::new(1920, 0, 1280, 1024);
        assert_eq!(
            place_mode((400, 20), screen, None, None, false).0,
            Rect::new(2360, MODE_TOP, 400, 20)
        );
        assert_eq!(
            place_mode((1400, 20), screen, None, None, false).0,
            Rect::new(1920, MODE_TOP, 1400, 20),
            "a tip wider than the screen starts at its left edge"
        );
    }

    #[test]
    fn the_mode_tip_wraps_to_stay_inside_a_narrow_screen() {
        let text = TextRenderer::load(&FontConfig::default());
        let screen = Rect::new(0, 0, 360, 600);
        let m = RegionSelect::new((0, 0), false);
        let theme = Theme::default();
        for s in [1, 2] {
            let lay = layout(&m, &text, &theme, screen, screen, s);
            let mode = lay.mode;
            assert!(
                mode.x >= MODE_MARGIN && mode.right() <= screen.width - MODE_MARGIN,
                "at scale {s} the tip stays {MODE_MARGIN} px inside the screen: {mode:?}"
            );
            let tip = draw_mode(&theme.scaled(s), text.for_output(s), &lay);
            assert!(
                tip.width as i32 <= (screen.width - 2 * MODE_MARGIN) * s,
                "at scale {s} the drawn tip is at most {} px wide, not {}",
                (screen.width - 2 * MODE_MARGIN) * s,
                tip.width
            );
        }
    }

    #[test]
    fn the_mode_tip_draws_at_every_scale_the_lines_its_layout_wrapped() {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = Theme::default();
        let long = AskingApp { id: format!("org.example.{}.Paint", "a".repeat(200)), ..paint() };
        let m = RegionSelect::for_app((0, 0), long);
        for w in (240..=900).step_by(2) {
            let screen = Rect::new(0, 0, w, 600);
            for s in [1, 2] {
                let lay = layout(&m, &text, &theme, screen, screen, s);
                let tip = draw_mode(&theme.scaled(s), text.for_output(s), &lay);
                let drawn = (tip.width as i32 + s - 1) / s;
                let tall = (tip.height as i32 + s - 1) / s;
                assert_eq!(
                    (drawn, tall),
                    (lay.mode.width, lay.mode.height),
                    "a {w} px screen at scale {s}: the tip is as laid out"
                );
                assert!(lay.mode.width <= w - 2 * MODE_MARGIN, "{w} px at {s}");
                assert!(lay.mode_label.contains(".Paint\n"), "{:?}", lay.mode_label);
            }
        }
    }

    #[test]
    fn the_mode_tip_moves_to_the_screen_bottom_off_a_window_marked_under_it() {
        let text = TextRenderer::load(&FontConfig::default());
        let screen = Rect::new(0, 0, 1280, 720);
        let windows = vec![Rect::new(100, 30, 1000, 400), Rect::new(900, 400, 200, 200), screen];
        let mut m = RegionSelect::new((0, 0), false).with_windows(named(&windows));
        let tab = |m: &mut RegionSelect| {
            m.key(keysym::TAB, false, screen, screen);
            layout(m, &text, &Theme::default(), screen, screen, 1).mode
        };
        let mode = tab(&mut m);
        assert_eq!(
            mode.bottom(),
            screen.bottom() - MODE_TOP,
            "the tip sits {MODE_TOP} px above the screen bottom"
        );
        assert!(!mode.intersects(windows[0]));
        assert_eq!(tab(&mut m).y, MODE_TOP, "back at the top over another");
        assert_eq!(tab(&mut m).y, MODE_TOP, "at the top over a whole screen");
        let (sel, readout) = (Rect::new(100, 30, 400, 400), Rect::new(500, 660, 60, 20));
        assert_eq!(
            place_mode((400, 40), screen, Some(sel), Some(readout), false).0.y,
            MODE_TOP,
            "at the top where the bottom one would cover the size tip"
        );
    }

    #[test]
    fn during_a_drag_the_mode_tip_stays_at_the_bottom_until_it_would_cover_something() {
        let text = TextRenderer::load(&FontConfig::default());
        let screen = Rect::new(0, 0, 1280, 720);
        let mut m = dragged((900, 500), (300, 40));
        let to = |m: &mut RegionSelect, p: (i32, i32)| {
            m.motion(p);
            let lay = layout(m, &text, &Theme::default(), screen, screen, 1);
            m.keep_mode(&lay);
            (lay.mode_low, lay.mode.y)
        };
        let low = to(&mut m, (300, 40));
        assert!(low.0, "at the bottom off a selection under the top: {low:?}");
        let low = to(&mut m, (300, 200));
        assert!(low.0, "still at the bottom once the selection leaves the top: {low:?}");
        let off = (false, MODE_TOP);
        assert_eq!(to(&mut m, (300, 690)), off, "at the top off a selection under the bottom");
        assert_eq!(to(&mut m, (300, 200)), off);
    }

    #[test]
    fn a_reader_hears_the_mode_the_size_and_what_the_keys_marked() {
        let text = TextRenderer::load(&FontConfig::default());
        let said = |m: &RegionSelect| {
            let lay = layout(m, &text, &Theme::default(), SCREEN, SCREEN, 1);
            let mut tree = Tree::window("Screenshot", (800, 600));
            access(m, &lay, &mut tree, access::ROOT);
            assert!(tree.find(Role::Label, &mode_text(m)).is_some());
            let asks = tree.get(access::ROOT).unwrap().description().map(str::to_owned);
            assert_eq!(asks, m.app().map(|_| mode_text(m)), "said at once for a program");
            let live = tree.nodes().filter(|(_, n)| n.live().is_some());
            live.filter_map(|(_, n)| n.value().map(str::to_owned)).collect::<String>()
        };
        assert_eq!(said(&dragged((100, 100), (300, 200))), "200 x 100");
        assert_eq!(said(&RegionSelect::for_app((0, 0), paint())), "");
        let mut windows = named(&WINDOWS);
        windows[1].1.clear();
        let mut m = RegionSelect::new((0, 0), false)
            .with_windows(windows)
            .with_screens(vec![(SCREEN, "2. Beamer".into())]);
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(said(&m), "1, 200 x 100");
        keyed(&mut m, keysym::TAB, false);
        assert_eq!(said(&m), "400 x 300", "a window without a title");
        keyed(&mut m, u32::from('s'), false);
        assert_eq!(said(&m), "2. Beamer, 800 x 600");
        keyed(&mut m, keysym::RIGHT, true);
        assert_eq!(said(&m), "10 x 0", "an area has no name");
    }

    #[test]
    fn the_mode_tip_pins_its_pixels_in_every_mode_under_every_interface() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let base = crate::interfaces::theme_for(i);
            let text = TextRenderer::load(&base.fonts);
            let modes = [
                ("record=false", RegionSelect::new((0, 0), false)),
                ("record=true", RegionSelect::new((0, 0), true)),
                ("app", RegionSelect::for_app((0, 0), paint())),
            ];
            let screen = Rect::new(0, 0, 1280, 1024);
            for (mode, m) in &modes {
                for s in [1, 2] {
                    let lay = layout(m, &text, &base, screen, screen, s);
                    let c = draw_mode(&base.scaled(s), text.for_output(s), &lay);
                    got.push((format!("{i:?} {mode} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("region_mode_tip", &got);
    }

    use crate::pins::fnv;
}
