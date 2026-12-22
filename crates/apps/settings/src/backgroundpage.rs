//! Background page: a monitor showing the pending wallpaper over the desktop
//! colour, one picture or a slideshow, their position, the colour, the
//! slideshow interval, the desktop icons and widgets, and desktop water. The
//! host fills the list (scan and thumbnails run on threads) and hands in the
//! decoded or drawn picture; this module lays the page out and composes the
//! monitor's screen.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use repriseconf::config::PLAIN_WALLPAPER;
use reprisekit::classic::assets::MONITOR_SCREEN;
use reprisekit::classic::widgets::BUTTON_W;
use reprisekit::controls::colorbutton::ColorButton;
use reprisekit::controls::combo::ListItem;
use reprisekit::controls::form::{Control, Form, Item, Screen};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::raster::{Canvas, Rect, RectF};
use reprisekit::schemes;
use reprisekit::theme::Color;
use reprisekit::wallpaper::{Position, compose, spanned};
use reprisekit::wallpapers::{self, Builtin, Design, Variant};

use crate::model::{
    EXTENSION_CHOICES, POSITIONS, SLIDE_INTERVALS, Settings, WALLPAPER_MODES, WATER_STYLES,
};
use crate::pages::{Area, GX, WATER, WATER_STYLE, X, button, choice, combo_of};
use crate::wallpapers::expand;
use reprisekit::tr;

pub const MONITOR: &str = "monitor";
pub const MODE: &str = "wallpaper_mode";
pub const WALLPAPER: &str = "wallpaper";
pub const BROWSE: &str = "browse";
/// What a pick is for: every desktop and monitor, or one desktop or monitor with a picture of
/// its own.
pub const USE_FOR: &str = "wallpaper_for";
const USE_FOR_LABEL: &str = "use_for_label";
pub fn all_desktops() -> String {
    tr!("backgroundpage-all-desktops")
}
pub fn all_monitors() -> String {
    tr!("backgroundpage-all-monitors")
}
/// The first Use for row with both desktops and monitors listed.
pub fn everywhere() -> String {
    tr!("backgroundpage-everywhere")
}
pub const POSITION: &str = "wallpaper_position";
/// The file name extensions combo: `[folders] hide_extensions`, which Explorer reads too, so it
/// stays live while the desktop shows no files.
pub const EXTENSIONS: &str = "extensions";
const EXTENSIONS_LABEL: &str = "extensions_label";
/// The slideshow row's top at [`Area::MIN`], 10 px under the Desktop icons group.
const SLIDE_Y: i32 = 392;
/// The slideshow's interval combo and Shuffle check, greyed for one picture.
pub const INTERVAL: &str = "slideshow_interval";
const SLIDE_CONTROLS: [&str; 3] = ["interval_label", INTERVAL, "slideshow_shuffle"];
const WATER_NOTE: &str = "water_note";
pub fn none_row_text() -> String {
    tr!("backgroundpage-none")
}
pub const MONITOR_RECT: Rect = Rect::new(X, 44, 191, 168);
/// The right column, beside the monitor; 159 px wide at [`Area::MIN`].
const RX: i32 = 219;
fn rw(a: Area) -> i32 {
    a.right() - RX
}
/// The list, which takes the right column's width and the page's extra height.
pub fn list_rect(a: Area) -> Rect {
    Rect::new(RX, 66, rw(a), 123 + a.dh)
}
/// Rows the list shows at [`Area::MIN`]: 7 of 17 px inside its 2 px frame.
/// A picked row is scrolled to within these.
const LIST_ROWS: usize = 7;
/// Width of the screen the monitor stands for; sets how small a centred or
/// tiled picture shows on it.
const SCREEN_W: f32 = 1920.0;
/// Largest decode for the monitor: four times its screen, so a centred or
/// tiled picture up to 7680 px wide keeps every pixel shown.
pub const DECODE_MAX: (u32, u32) = (608, 448);

/// A decoded wallpaper for the monitor. `canvas` is None when the file
/// did not decode; `source_w` is the file's own width, which `canvas`
/// may have been shrunk from.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub path: String,
    pub canvas: Option<Canvas>,
    pub source_w: u32,
}

/// The built-in wallpapers the list offers after "(None)": every design
/// in each named variant, and the hue-driven ones also in the glass
/// colour.
pub fn builtins() -> Vec<Builtin> {
    Design::ALL
        .iter()
        .flat_map(|&d| {
            let named = d
                .variants()
                .iter()
                .filter_map(move |v| Builtin::named(d, v));
            let glass = d.hue_driven().then_some(Builtin {
                design: d,
                variant: Variant::Glass,
            });
            named.chain(glass)
        })
        .collect()
}

/// The built-ins the list offers while the config names `picked`: the [`builtins`], then the
/// built-in `picked` names when they lack it (a grey or hue picture written by hand).
pub fn listed_builtins(picked: &str) -> Vec<Builtin> {
    let mut built = builtins();
    if let Some(b) = builtin(picked)
        && !built.contains(&b)
    {
        built.push(b);
    }
    built
}

pub fn builtin_label(b: Builtin) -> String {
    let name = b.design.name();
    let cap = name[..1].to_uppercase() + &name[1..];
    match b.variant {
        Variant::Named(v) => tr!("backgroundpage-variant-named", cap = cap, v = v),
        Variant::Glass => tr!("backgroundpage-variant-glass", cap = cap),
        Variant::Hue { hue, dark: false } => {
            tr!(
                "backgroundpage-variant-hue",
                cap = cap,
                hue = hue.to_string()
            )
        }
        Variant::Hue { hue, dark: true } => {
            tr!(
                "backgroundpage-variant-hue-dark",
                cap = cap,
                hue = hue.to_string()
            )
        }
        Variant::Grey { dark: false } => tr!("backgroundpage-variant-grey", cap = cap),
        Variant::Grey { dark: true } => tr!("backgroundpage-variant-grey-dark", cap = cap),
    }
}

pub fn builtin_detail() -> String {
    tr!("backgroundpage-reprise")
}

/// The built-in `[wallpaper] image = s` names, if it names one.
pub fn builtin(s: &str) -> Option<Builtin> {
    Builtin::from_uri(s)?.ok()
}

/// `b` in `glass`'s colour drawn at `w` x `h` through the drawn-picture
/// cache: a list thumbnail or the monitor's screen.
pub fn draw_builtin(b: Builtin, glass: &reprisekit::glass::Settings, w: u32, h: u32) -> Canvas {
    let b = reprisekit::interfaces::resolve_wallpaper(b, glass);
    let name = wallpapers::cache_name(b, w, h, wallpapers::SEED);
    let dir = reprisefs::drawncache::default_dir();
    let px = reprisefs::drawncache::get_or_make(dir.as_deref(), &name, w, h, || {
        wallpapers::render(b, w, h, wallpapers::SEED).pixels
    });
    Canvas::from_pixels(w, h, px)
}

/// `b`'s row icon at `scale`: the picture drawn into the list's `px` square.
pub fn thumb(b: Builtin, glass: &reprisekit::glass::Settings, px: i32, scale: i32) -> Canvas {
    let n = (px * scale.max(1)) as u32;
    let mut t = Canvas::with_scale(px as u32, px as u32, scale);
    t.pixels = draw_builtin(b, glass, n, n).pixels;
    t
}

pub fn label(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Each of `paths` as its list row names it, and the dimmed detail after the name: its
/// [`label`], or its file name when another of `paths` has the same label (photo.jpg and
/// photo.png), with its folder's name as the detail when another has the same file name too.
fn row_labels(paths: &[PathBuf]) -> Vec<(String, String)> {
    fn counts<'a>(
        keys: impl Iterator<Item = &'a str>,
    ) -> std::collections::HashMap<&'a str, usize> {
        let mut count = std::collections::HashMap::new();
        for k in keys {
            *count.entry(k).or_default() += 1;
        }
        count
    }
    let labels: Vec<String> = paths.iter().map(|p| label(p)).collect();
    let names: Vec<String> = (paths.iter())
        .map(|p| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let (by_label, by_name) = (
        counts(labels.iter().map(String::as_str)),
        counts(names.iter().map(String::as_str)),
    );
    let folder = |p: &Path| {
        (p.parent().and_then(Path::file_name))
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    (labels.iter().zip(&names).zip(paths))
        .map(
            |((l, n), p)| match (by_label[l.as_str()] > 1, by_name[n.as_str()] > 1) {
                (false, _) => (l.clone(), String::new()),
                (true, false) => (n.clone(), String::new()),
                (true, true) => (n.clone(), folder(p)),
            },
        )
        .collect()
}

/// The page with an empty list and a black monitor; the host fills the
/// list ([`fill`] or [`fill_folders`]) and the screen ([`show`]). The
/// list takes the page's extra height; the controls under it in the
/// right column, the slideshow row and the water row move down, and the
/// Desktop icons group stays under the monitor. Tab runs down the left
/// column, then the right, then the rows under both; the page opens on the
/// Background combo.
pub fn page(a: Area) -> Form {
    let right = a.right() - BUTTON_W;
    // A column narrowed for the page's scrollbar takes the width from the colour button.
    let (color_x, color_w) = (right + a.under_min(), BUTTON_W - a.under_min());
    let dh = a.dh;
    Form::new(vec![
        Item::new(MONITOR, MONITOR_RECT, Control::Monitor(Screen::Black)),
        Item::group(
            "icons_group",
            Rect::new(X, 222, 191, 160),
            &tr!("backgroundpage-desktop-icons"),
        ),
        Item::check("documents", GX, 244, &tr!("backgroundpage-documents")),
        Item::check("computer", GX, 266, &tr!("backgroundpage-computer")),
        Item::check("home", GX, 288, &home_check()),
        Item::check(
            "desktop_icons",
            GX,
            310,
            &tr!("backgroundpage-show-the-files-in-desktop"),
        ),
        Item::label_at(
            EXTENSIONS_LABEL,
            GX,
            334,
            167,
            &tr!("backgroundpage-file-name-extensions"),
        ),
        choice(EXTENSIONS, GX, 350, 167, EXTENSION_CHOICES),
        Item::label_at(
            "wallpaper_label",
            RX,
            44,
            66,
            &tr!("backgroundpage-background"),
        ),
        choice(
            MODE,
            RX + 70,
            40,
            rw(Area::MIN) - 70 - a.under_min(),
            WALLPAPER_MODES,
        ),
        Item::new(
            WALLPAPER,
            list_rect(a),
            Control::ListBox {
                list: ListBox::new(vec![none_row_text()], Some(0)),
                icons: vec![None],
            },
        )
        .named(tr!("backgroundpage-pictures")),
        button(BROWSE, right, 196 + dh, &tr!("backgroundpage-browse")),
        Item::label_at(
            "position_label",
            RX,
            230 + dh,
            BUTTON_W,
            &tr!("backgroundpage-position"),
        ),
        choice(POSITION, RX, 246 + dh, BUTTON_W, POSITIONS),
        Item::label_at(
            "color_label",
            color_x,
            230 + dh,
            color_w,
            &tr!("backgroundpage-color"),
        ),
        Item::new(
            "background",
            Rect::new(color_x, 246 + dh, color_w, 21),
            Control::Color(ColorButton::new(
                Color::rgb(0, 0, 0),
                schemes::PALETTE.to_vec(),
            )),
        ),
        Item::label_at(
            USE_FOR_LABEL,
            RX,
            276 + dh,
            44,
            &tr!("backgroundpage-use-for"),
        ),
        use_for(a),
        Item::group(
            "widgets_group",
            Rect::new(RX, 300 + dh, rw(a), 82),
            &tr!("backgroundpage-desktop-widgets"),
        ),
        Item::check(
            "widget_clock",
            RX + 12,
            322 + dh,
            &tr!("backgroundpage-clock"),
        ),
        Item::check(
            "widget_calendar",
            RX + 12,
            344 + dh,
            &tr!("backgroundpage-calendar"),
        ),
        Item::check(
            "widget_meter",
            RX + 12,
            366 + dh,
            &tr!("backgroundpage-system-meter"),
        ),
        Item::label_at(
            "interval_label",
            X,
            SLIDE_Y + 4 + dh,
            130,
            &tr!("backgroundpage-change-picture-every"),
        ),
        combo_of(INTERVAL, X + 134, SLIDE_Y + dh, 120, SLIDE_INTERVALS),
        Item::check(
            "slideshow_shuffle",
            X + 264,
            SLIDE_Y + 4 + dh,
            &tr!("backgroundpage-shuffle"),
        ),
        Item::check(
            WATER,
            X,
            SLIDE_Y + 32 + dh,
            &tr!("backgroundpage-desktop-water"),
        ),
        choice(WATER_STYLE, X + 112, SLIDE_Y + 28 + dh, 80, WATER_STYLES)
            .named(tr!("backgroundpage-water-style")),
        Item::label_at(
            WATER_NOTE,
            X + 198,
            SLIDE_Y + 32 + dh,
            a.w - 198,
            &tr!("backgroundpage-drag-on-the-desktop-to-stir"),
        ),
    ])
    .opening_on(MODE)
}

/// The Use for combo, whose monitor rows are named by their make and model, any length; it grows
/// with the column as other combos do, and a row too long for it keeps its connector.
fn use_for(a: Area) -> Item {
    let mut item = Item::combo(
        USE_FOR,
        RX + 48,
        272 + a.dh,
        a.combo(rw(Area::MIN) - 48),
        &[&all_desktops()],
        1,
    );
    if let Control::Combo(c) = &mut item.control {
        c.elide = true;
    }
    item
}

pub fn slideshow(s: &Settings) -> bool {
    !s.slideshow.is_empty()
}

/// A connected monitor the Use for list offers: its connector name, its Display page label and
/// its box in the layout (empty while it is off).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub label: String,
    /// The bytes at the end of `label` a row cut to an ellipsis keeps, the part telling it
    /// from the other monitors.
    pub keep: usize,
    pub rect: Rect,
}

/// What a pick on the page is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    All,
    Desktop(usize),
    /// A monitor by connector name.
    Monitor(String),
}

fn desktop_rows(s: &Settings) -> usize {
    if s.desktops > 1 {
        s.desktops as usize
    } else {
        0
    }
}

/// What the Use for combo picks: its rows are [`use_for_rows`] of `s` and `monitors`.
pub fn target(form: &Form, s: &Settings, monitors: &[Monitor]) -> Target {
    let Some(i) = form.combo_selected(USE_FOR).and_then(|i| i.checked_sub(1)) else {
        return Target::All;
    };
    let n = desktop_rows(s);
    if i < n {
        return Target::Desktop(i);
    }
    (monitors.get(i - n)).map_or(Target::All, |m| Target::Monitor(m.name.clone()))
}

/// The Use for combo's rows: everywhere, then each of the `s.desktops` by name, then each of
/// `monitors` (the host lists them while two or more are connected).
pub fn use_for_rows(s: &Settings, monitors: &[Monitor]) -> Vec<String> {
    let n = desktop_rows(s);
    let first = match (n > 0, monitors.is_empty()) {
        (true, false) => everywhere(),
        (false, false) => all_monitors(),
        _ => all_desktops(),
    };
    std::iter::once(first.to_string())
        .chain((0..n).map(|i| repriseconf::config::desktop_name(&s.desktop_names, i)))
        .chain(monitors.iter().map(|m| m.label.clone()))
        .collect()
}

/// `target`'s picture as `s` spells it: "" for a desktop or a monitor without one of its own, and
/// [`PLAIN_WALLPAPER`] for a monitor showing the desktop colour alone.
pub fn picked<'a>(s: &'a Settings, target: &Target) -> &'a str {
    let own = match target {
        Target::All => Some(&s.wallpaper),
        Target::Desktop(n) => s.wallpaper_desktops.get(*n),
        Target::Monitor(name) => (s.output_wallpapers.iter())
            .find(|o| o.name == *name)
            .map(|o| &o.wallpaper),
    };
    own.map_or("", String::as_str)
}

/// `s` as the page shows it for `target`: its picture and position (its own, else the ones for
/// all), never a slideshow; under a slideshow, no picture unless its own ([`preview`]).
pub fn view<'a>(s: &'a Settings, target: &Target) -> Cow<'a, Settings> {
    if *target == Target::All {
        return Cow::Borrowed(s);
    }
    let wallpaper = match picked(s, target) {
        "" if slideshow(s) => "",
        "" => &s.wallpaper,
        PLAIN_WALLPAPER => "",
        own => own,
    };
    let position = match target {
        Target::Monitor(name) => (s.output_wallpapers.iter())
            .find(|o| o.name == *name && !o.position.is_empty())
            .map(|o| &o.position),
        _ => None,
    };
    Cow::Owned(Settings {
        wallpaper: wallpaper.to_string(),
        wallpaper_position: position.unwrap_or(&s.wallpaper_position).clone(),
        slideshow: String::new(),
        ..s.clone()
    })
}

/// `s` as the monitor shows it for `target`: [`view`], with the slideshow for a desktop or
/// monitor without a picture of its own.
pub fn preview<'a>(s: &'a Settings, target: &Target) -> Cow<'a, Settings> {
    let mut v = view(s, target);
    if picked(s, target).is_empty() && !slideshow(&v) && slideshow(s) {
        v.to_mut().slideshow = s.slideshow.clone();
    }
    v
}

/// Whether `picked` is the picture for all: none, or `s`'s own picture while no slideshow runs.
fn is_shared(s: &Settings, picked: &str) -> bool {
    picked.is_empty()
        || (!slideshow(s)
            && (picked == s.wallpaper
                || (builtin(picked).is_none() && expand(picked) == expand(&s.wallpaper))))
}

/// Give desktop `n` the picture `picked`; the picture for all desktops (or none) leaves it
/// without one of its own. Trailing empty entries are dropped.
pub fn set_for_desktop(s: &mut Settings, n: usize, picked: String) {
    let shared = is_shared(s, &picked);
    let list = &mut s.wallpaper_desktops;
    if list.len() <= n {
        list.resize(n + 1, String::new());
    }
    list[n] = if shared { String::new() } else { picked };
    while list.last().is_some_and(String::is_empty) {
        list.pop();
    }
}

/// Which of a monitor's own keys a pick sets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OwnKey {
    Wallpaper,
    Position,
}

impl OwnKey {
    /// The `[[outputs]]` key it stands for.
    pub fn key(self) -> &'static str {
        match self {
            OwnKey::Wallpaper => "wallpaper",
            OwnKey::Position => "wallpaper_position",
        }
    }

    /// The page's control that sets it for every monitor.
    pub fn control(self) -> &'static str {
        match self {
            OwnKey::Wallpaper => "wallpaper",
            OwnKey::Position => "wallpaper_position",
        }
    }

    /// `o`'s value for it; "" for none.
    pub fn of(self, o: &crate::model::OutputWallpaper) -> &str {
        match self {
            OwnKey::Wallpaper => &o.wallpaper,
            OwnKey::Position => &o.position,
        }
    }
}

/// Give monitor `name` its own `value` for `key`; none, or the position for all monitors, leaves
/// it without one. An entry left with neither is dropped.
pub fn set_for_monitor(s: &mut Settings, name: &str, key: OwnKey, value: String) {
    let shared = match key {
        OwnKey::Wallpaper => value.is_empty(),
        OwnKey::Position => value.is_empty() || value == s.wallpaper_position,
    };
    let list = &mut s.output_wallpapers;
    let i = (list.iter().position(|o| o.name == name)).unwrap_or_else(|| {
        list.push(crate::model::OutputWallpaper {
            name: name.to_string(),
            ..Default::default()
        });
        list.len() - 1
    });
    let field = match key {
        OwnKey::Wallpaper => &mut list[i].wallpaper,
        OwnKey::Position => &mut list[i].position,
    };
    *field = if shared { String::new() } else { value };
    list.retain(|o| !o.wallpaper.is_empty() || !o.position.is_empty());
}

/// A pick for all monitors: each of `connected` (by connector name) shows it, so their own
/// `key` goes. A monitor not connected keeps its own.
pub fn clear_for_monitors(s: &mut Settings, connected: &[String], key: OwnKey) {
    for name in connected {
        set_for_monitor(s, name, key, String::new());
    }
}

/// Make `picked` the picture of every monitor, as a Picture row picked for All Screens: no
/// slideshow runs, and each of `connected` gives up a picture of its own.
pub fn set_for_all(s: &mut Settings, connected: &[String], picked: String) {
    s.slideshow.clear();
    s.wallpaper = picked;
    clear_for_monitors(s, connected, OwnKey::Wallpaper);
}

/// The folders the slideshow list offers: each folder holding one of
/// `pictures`, and `extra` (the pending folder, which may hold none the
/// scan found), sorted by row name.
pub fn folders(pictures: &[PathBuf], extra: Option<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = pictures
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .chain(extra)
        .collect();
    out.sort_by_key(|p| (label_folder(p).to_lowercase(), p.clone()));
    out.dedup();
    out
}

pub fn label_folder(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// Fill the list with `folders` for a slideshow, `picked` (the config's
/// spelling) selected and scrolled into view. `icon` is a folder's.
pub fn fill_folders(form: &mut Form, folders: &[PathBuf], picked: &str, icon: Option<&Canvas>) {
    let at = expand(picked).and_then(|p| folders.iter().position(|q| *q == p));
    if let Some(Control::ListBox { list, icons }) = form.item_mut(WALLPAPER).map(|i| &mut i.control)
    {
        *list = ListBox::new(folders.iter().map(|p| label_folder(p)).collect(), None);
        if let Some(at) = at {
            list.select(at, LIST_ROWS);
        }
        *icons = vec![icon.cloned().map(Rc::new); folders.len()];
    }
}

/// The file the monitor shows for `s`: the pending wallpaper, or for a
/// slideshow `live` ([`live_slide`]) while it lies in its folder, else the
/// first picture in `listed` (its folder's `reprisefs::pictures::in_folder`,
/// the desktop's first slide); empty for none. A built-in is its `reprise:`
/// spelling in `s`'s glass colour, so a new glass colour is a new picture.
pub fn monitor_file(s: &Settings, listed: &[PathBuf], live: Option<&Path>) -> String {
    if !slideshow(s) {
        let glass = crate::appearancepage::glass(s);
        return match builtin(&s.wallpaper) {
            Some(b) => reprisekit::interfaces::resolve_wallpaper(b, &glass).uri(),
            None => s.wallpaper.clone(),
        };
    }
    let Some(folder) = expand(&s.slideshow) else {
        return String::new();
    };
    let first = || listed.iter().find(|p| p.parent() == Some(folder.as_path()));
    live.filter(|p| p.parent() == Some(folder.as_path()))
        .or_else(|| first().map(PathBuf::as_path))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The picture the running slideshow shows now (`now`, the compositor's
/// [`repriseconf::SLIDESHOW_PICTURE`]) while the pending slideshow `want`
/// is the `applied` one; None for another folder, not yet applied.
pub fn live_slide<'a>(
    applied: &Settings,
    want: &Settings,
    now: Option<&'a Path>,
) -> Option<&'a Path> {
    let running = expand(&applied.slideshow)?;
    (expand(&want.slideshow) == Some(running)).then_some(now?)
}

/// The folder a slideshow starts on, as the config spells it: `last`,
/// the one picked before, else the pending `wallpaper`'s folder; `None`
/// when neither is a folder on disk.
pub fn slideshow_start(last: &str, wallpaper: &str) -> Option<String> {
    if expand(last).is_some_and(|p| crate::wallpapers::is_folder(p) == Some(true)) {
        return Some(last.to_string());
    }
    if builtin(wallpaper).is_some() {
        return None;
    }
    let parent = expand(wallpaper)?.parent()?.to_path_buf();
    (crate::wallpapers::is_folder(parent.clone()) == Some(true))
        .then(|| parent.to_string_lossy().into_owned())
}

/// The Home icon's check: its desktop label ("<user>'s Home"), H its
/// access key.
fn home_check() -> String {
    let label = reprisekit::text::escape_mnemonic(&reprisefs::places::home_label());
    match label.strip_suffix("Home") {
        Some(owner) => tr!("backgroundpage-home-owned", owner = owner),
        None => label,
    }
}

/// What each row of the list stands for, top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed(Vec<Row>);

impl Listed {
    pub fn row(&self, i: usize) -> Option<Row> {
        self.0.get(i).copied()
    }

    pub fn builtins(&self) -> Vec<Builtin> {
        (self.0.iter())
            .filter_map(|r| match r {
                Row::Builtin(b) => Some(*b),
                _ => None,
            })
            .collect()
    }
}

/// The rows above the built-ins for `target`: a desktop or a monitor can go without a picture of
/// its own, and only a monitor can show none.
fn lead(target: &Target) -> &'static [Row] {
    match target {
        Target::All => &[Row::None],
        Target::Desktop(_) => &[Row::Shared],
        Target::Monitor(_) => &[Row::Shared, Row::None],
    }
}

/// Fill the list with [`rows`]. Returns what it lists.
pub fn fill(
    form: &mut Form,
    target: &Target,
    paths: &[PathBuf],
    picked: &str,
    icons: Option<&RowIcons>,
    thumbs: &[(Builtin, Rc<Canvas>)],
) -> Listed {
    let (rows, row_icons, listed) = rows(target, paths, picked, icons, thumbs);
    if let Some(Control::ListBox { list, icons }) = form.item_mut(WALLPAPER).map(|i| &mut i.control)
    {
        list.refill(rows);
        *icons = row_icons;
    }
    listed
}

/// The [`lead`] rows' icon and a picture row's, each shared by the rows that wear it.
pub type RowIcons = (Option<Rc<Canvas>>, Option<Rc<Canvas>>);

/// The list's rows: the [`lead`] of `target`, then under a heading the supplied pictures (the
/// [`listed_builtins`] by [`builtin_label`] and those of `paths` in the system's folders), then
/// under another the person's own, each of `paths` by its [`row_labels`] with its path as its
/// tip. `picked` (the config's value: a path, `~/` opening at home, a `reprise:` built-in,
/// [`PLAIN_WALLPAPER`], or empty for the first row) is selected and scrolled into view. Also
/// returns each row's icon and what it lists. `icons` are the "(None)" row's and a picture
/// row's; `thumbs` the built-ins' drawn so far.
pub fn rows(
    target: &Target,
    paths: &[PathBuf],
    picked: &str,
    icons: Option<&RowIcons>,
    thumbs: &[(Builtin, Rc<Canvas>)],
) -> (ListBox, Vec<Option<Rc<Canvas>>>, Listed) {
    let (supplied, own): (Vec<usize>, Vec<usize>) =
        (0..paths.len()).partition(|&i| crate::wallpapers::is_supplied(&paths[i]));
    let mut listed = lead(target).to_vec();
    listed.push(Row::Supplied);
    listed.extend(listed_builtins(picked).into_iter().map(Row::Builtin));
    listed.extend(supplied.into_iter().map(Row::Picture));
    if !own.is_empty() {
        listed.push(Row::Own);
        listed.extend(own.into_iter().map(Row::Picture));
    }
    let want = match (picked, builtin(picked)) {
        (PLAIN_WALLPAPER, _) => Some(Row::None),
        (_, Some(b)) => Some(Row::Builtin(b)),
        (_, None) => expand(picked)
            .and_then(|p| paths.iter().position(|q| *q == p))
            .map(Row::Picture),
    };
    let at = want.and_then(|w| listed.iter().position(|r| *r == w));
    let names = row_labels(paths);
    let (none, picture) = icons.cloned().unwrap_or_default();
    let mut list = ListBox::new(Vec::with_capacity(listed.len()), None);
    let mut row_icons = Vec::with_capacity(listed.len());
    for r in &listed {
        let (name, detail, tip, icon) = match *r {
            Row::Shared => (tr!("backgroundpage-shared"), None, None, none.clone()),
            Row::None => (none_row_text(), None, None, none.clone()),
            Row::Supplied => (tr!("backgroundpage-supplied"), None, None, None),
            Row::Own => (tr!("backgroundpage-own"), None, None, None),
            Row::Builtin(b) => (
                builtin_label(b),
                Some(builtin_detail()),
                None,
                thumb_of(thumbs, b),
            ),
            Row::Picture(i) => (
                names[i].0.clone(),
                Some(names[i].1.clone()),
                Some(paths[i].display().to_string()),
                picture.clone(),
            ),
        };
        list.items.push(name);
        list.detail.push(detail.unwrap_or_default());
        list.tips.push(tip.unwrap_or_default());
        list.headings.push(matches!(r, Row::Supplied | Row::Own));
        row_icons.push(icon);
    }
    list.select(at.unwrap_or(0), LIST_ROWS);
    (list, row_icons, Listed(listed))
}

fn thumb_of(thumbs: &[(Builtin, Rc<Canvas>)], b: Builtin) -> Option<Rc<Canvas>> {
    thumbs.iter().find(|t| t.0 == b).map(|t| t.1.clone())
}

/// Put `thumbs` on the rows of the built-ins of `listed`, a list [`fill`] filled,
/// leaving its selection and scroll as they are.
pub fn set_thumbs(form: &mut Form, listed: &Listed, thumbs: &[(Builtin, Rc<Canvas>)]) {
    if let Some(Control::ListBox { icons, .. }) = form.item_mut(WALLPAPER).map(|i| &mut i.control) {
        for (slot, r) in icons.iter_mut().zip(&listed.0) {
            if let Row::Builtin(b) = r {
                *slot = thumb_of(thumbs, *b);
            }
        }
    }
}

/// Put `pictures`' row icons on the rows of `paths`, the pictures of `listed`, a list [`fill`]
/// filled; a path without one keeps the picture icon.
pub fn set_pictures(
    form: &mut Form,
    listed: &Listed,
    paths: &[PathBuf],
    pictures: &HashMap<PathBuf, Rc<Canvas>>,
) {
    if let Some(Control::ListBox { icons, .. }) = form.item_mut(WALLPAPER).map(|i| &mut i.control) {
        put_pictures(icons, listed, paths, pictures);
    }
}

/// [`set_pictures`] on `icons`, the rows' own.
pub fn put_pictures(
    icons: &mut [Option<Rc<Canvas>>],
    listed: &Listed,
    paths: &[PathBuf],
    pictures: &HashMap<PathBuf, Rc<Canvas>>,
) {
    for (slot, r) in icons.iter_mut().zip(&listed.0) {
        if let Row::Picture(i) = r
            && let Some(t) = paths.get(*i).and_then(|p| pictures.get(p))
        {
            *slot = Some(t.clone());
        }
    }
}

/// The pictures of `paths` whose rows the list shows: `listed`, which [`fill`] filled, laid out
/// with `cm`.
pub fn pictures_in_view<'a>(
    form: &Form,
    listed: &Listed,
    paths: &'a [PathBuf],
    cm: &ControlMetrics,
) -> Vec<&'a PathBuf> {
    let (Some(rect), Some(Control::ListBox { list, .. })) = (
        form.rect(WALLPAPER),
        form.item(WALLPAPER).map(|i| &i.control),
    ) else {
        return Vec::new();
    };
    let shown = list.rows_shown(listbox::layout(list, rect, cm).visible);
    (listed.0.iter().skip(list.top).take(shown))
        .filter_map(|r| match r {
            Row::Picture(i) => paths.get(*i),
            _ => None,
        })
        .collect()
}

/// A picture's row icon at `scale` from its thumbnail `t`: the middle square of it filling the
/// list's `px` square, as a built-in's picture fills it.
pub fn picture_icon(t: &Canvas, px: i32, scale: i32) -> Canvas {
    let (w, h) = t.device_size();
    let side = w.min(h);
    let from = RectF {
        left: f64::from((w - side) / 2),
        top: f64::from((h - side) / 2),
        right: f64::from((w - side) / 2 + side),
        bottom: f64::from((h - side) / 2 + side),
    };
    let n = (px * scale.max(1)) as u32;
    let mut icon = Canvas::with_scale(px as u32, px as u32, scale);
    icon.pixels =
        Canvas::resample_area_from(w, h, from, n, n, |x, y| t.pixels[(y * w + x) as usize]).pixels;
    icon
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row {
    /// No picture of its own: the target shows what every desktop and monitor does.
    Shared,
    /// No picture: the desktop colour alone.
    None,
    /// The heading over the pictures that come with Reprise and the system.
    Supplied,
    Builtin(Builtin),
    /// The heading over the person's own pictures.
    Own,
    /// A picture by its place in the paths listed.
    Picture(usize),
}

pub fn selected(form: &Form) -> Option<usize> {
    match form.item(WALLPAPER).map(|i| &i.control) {
        Some(Control::ListBox { list, .. }) => list.selected,
        _ => None,
    }
}

/// Under Span, the layout box of every monitor spanning the picture shown for a target, and the
/// parts of it the monitor draws: the one monitor Use for picks, else every one spanning.
#[derive(Clone, Debug, PartialEq)]
pub struct Spread {
    pub whole: Rect,
    pub parts: Vec<Rect>,
}

/// The monitors placing the picture `s` shows for `target` with Span (their own, or the one for
/// all); None unless two or more do and `target` is all of them or one of them.
pub fn spread(s: &Settings, target: &Target, monitors: &[Monitor]) -> Option<Spread> {
    let own = |name: &str| {
        (s.output_wallpapers.iter())
            .find(|o| o.name == name)
            .filter(|o| !is_shared(s, &o.wallpaper))
            .map(|o| expand(&o.wallpaper))
    };
    let position = |name: &str| {
        (s.output_wallpapers.iter())
            .find(|o| o.name == name && !o.position.is_empty())
            .map_or(&s.wallpaper_position, |o| &o.position)
    };
    let shown = match target {
        Target::Monitor(name) => own(name),
        _ => None,
    };
    let spanning: Vec<&Monitor> = (monitors.iter())
        .filter(|m| !m.rect.is_empty() && own(&m.name) == shown)
        .filter(|m| Position::parse(position(&m.name)) == Some(Position::Span))
        .collect();
    let [first, rest @ ..] = spanning.as_slice() else {
        return None;
    };
    if rest.is_empty() {
        return None;
    }
    let whole = rest.iter().fold(first.rect, |a, m| a.union(&m.rect));
    let parts = match target {
        Target::Monitor(name) => vec![spanning.iter().find(|m| m.name == *name)?.rect],
        _ => spanning.iter().map(|m| m.rect).collect(),
    };
    Some(Spread { whole, parts })
}

/// `img` spanned over `sp`'s box as its parts show it, each part in its place on a `w` x `h`
/// screen of `bg`: one part covers the screen, several fit in it together.
fn spread_screen(img: &Canvas, w: u32, h: u32, sp: &Spread, bg: Color) -> Canvas {
    let mut out = Canvas::new(w, h);
    out.fill_rect(out.bounds(), bg);
    let Some(frame) = sp.parts.iter().copied().reduce(|a, b| a.union(&b)) else {
        return out;
    };
    let (fw, fh) = (
        f64::from(frame.width.max(1)),
        f64::from(frame.height.max(1)),
    );
    let (kx, ky) = (f64::from(w) / fw, f64::from(h) / fh);
    let k = if sp.parts.len() == 1 {
        kx.max(ky)
    } else {
        kx.min(ky)
    };
    let (ox, oy) = ((f64::from(w) - fw * k) / 2.0, (f64::from(h) - fh * k) / 2.0);
    let at = |v: i32, from: i32, o: f64| (o + f64::from(v - from) * k).round() as i32;
    for p in &sp.parts {
        let (x0, x1) = (at(p.x, frame.x, ox), at(p.right(), frame.x, ox));
        let (y0, y1) = (at(p.y, frame.y, oy), at(p.bottom(), frame.y, oy));
        if x1 > x0 && y1 > y0 {
            let part = spanned(img, (x1 - x0) as u32, (y1 - y0) as u32, sp.whole, *p, bg);
            out.blit_over(x0, y0, &part);
        }
    }
    out
}

/// What the monitor shows for `s` with `want` the file it shows
/// ([`monitor_file`]). With none, or while its decode is still running,
/// or when it did not decode, that is the desktop colour alone (but see
/// [`show`]). Once
/// `picture` is `want`'s decode (the same file, however the config
/// spells it), the picture is composed over the colour the way the
/// desktop places it, under Span over `spread`.
pub fn screen(
    s: &Settings,
    want: &str,
    picture: Option<&Picture>,
    spread: Option<&Spread>,
) -> Screen {
    let bg = crate::appearancepage::theme(s).colors.background;
    let (_, _, w, h) = MONITOR_SCREEN;
    match picture {
        Some(Picture {
            path,
            canvas: Some(c),
            source_w,
        }) if expand(want).is_some_and(|want| expand(path) == Some(want)) => {
            let position = match builtin(want) {
                Some(_) => Position::Stretch,
                None => Position::parse(&s.wallpaper_position).unwrap_or_default(),
            };
            let scale = w as f32 / SCREEN_W * *source_w as f32 / c.width.max(1) as f32;
            Screen::Picture(match spread.filter(|_| position == Position::Span) {
                Some(sp) => spread_screen(c, w as u32, h as u32, sp, bg),
                None => compose(c, w as u32, h as u32, position, bg, scale),
            })
        }
        _ => Screen::Color(bg),
    }
}

/// The file to decode for the monitor next: the pending wallpaper `want`
/// (as the config spells it), unless it is none, a decode is `busy`, or
/// the picture last decoded, `shown` (spelled as it was then), is that
/// file already.
pub fn next_decode(want: &str, shown: Option<&str>, busy: bool) -> Option<PathBuf> {
    let file = expand(want)?;
    let on = shown.and_then(expand).is_some_and(|p| p == file);
    (!on && !busy).then_some(file)
}

/// Put [`screen`] on the monitor, except that while a slideshow folder is
/// listed or a picture decoded (`pending`) a picture already shown stays,
/// so a pick goes from one picture straight to the next.
pub fn show(
    form: &mut Form,
    s: &Settings,
    want: &str,
    picture: Option<&Picture>,
    spread: Option<&Spread>,
    pending: bool,
) {
    let want = screen(s, want, picture, spread);
    if let Some(Control::Monitor(on)) = form.item_mut(MONITOR).map(|i| &mut i.control)
        && *on != want
        && !(pending && matches!(on, Screen::Picture(_)))
    {
        *on = want;
    }
}

/// Grey the water style while water is off and the stirring note unless the style is a fluid,
/// and show on the Color button the desktop colour `s` gives while `[colors] background` is
/// unset. The rows that follow what Use for picks follow too while it picks all or a desktop;
/// [`follow_use_for`] fills it and follows a monitor.
pub fn follow(form: &mut Form, s: &Settings) {
    let picked = form.combo_selected(USE_FOR).unwrap_or(0);
    match picked.checked_sub(1) {
        None => follow_target(form, s, &Target::All),
        Some(n) if n < desktop_rows(s) => follow_target(form, s, &Target::Desktop(n)),
        Some(_) => {}
    }
    form.set_enabled(WATER_STYLE, s.wallpaper_water != "off");
    let fluid = reprisekit::water::Water::parse(&s.wallpaper_water).is_some_and(|w| w.is_fluid());
    form.set_enabled(WATER_NOTE, fluid);
    if s.background.is_empty()
        && let Some(Control::Color(b)) = form.item_mut("background").map(|i| &mut i.control)
    {
        b.color = crate::appearancepage::theme(s).colors.background;
    }
}

/// Fill the Use for combo from `s` and `monitors` (the row picked stays picked while listed), then
/// follow what it picks.
pub fn follow_use_for(form: &mut Form, s: &Settings, monitors: &[Monitor]) {
    let rows = use_for_rows(s, monitors);
    if let Some(Control::Combo(c)) = form.item_mut(USE_FOR).map(|i| &mut i.control)
        && !c.items.iter().map(|i| &i.text).eq(rows.iter())
    {
        let was = c.items.get(c.selected).map(|i| i.text.clone());
        let at = was.and_then(|w| rows.iter().position(|r| *r == w));
        let firsts = rows.len() - monitors.len();
        c.items = (rows.iter().enumerate())
            .map(|(i, r)| ListItem {
                keep: i.checked_sub(firsts).map_or(0, |m| monitors[m].keep),
                ..ListItem::new(r.as_str())
            })
            .collect();
        c.rows = rows.len();
        c.selected = at.unwrap_or(0);
    }
    form.set_enabled(USE_FOR_LABEL, rows.len() > 1);
    form.set_enabled(USE_FOR, rows.len() > 1);
    let t = target(form, s, monitors);
    follow_target(form, s, &t);
}

/// Show `t`'s mode (only all monitors take a slideshow), position and slideshow controls, greying
/// the position without a picture file, Span for one monitor, and the controls without a slideshow.
fn follow_target(form: &mut Form, s: &Settings, t: &Target) {
    form.set_enabled(MODE, *t == Target::All);
    let shown = preview(s, t);
    let s = &*view(s, t);
    let show = slideshow(s);
    form.set_combo(MODE, show as usize);
    let has = (!s.wallpaper.is_empty() && builtin(&s.wallpaper).is_none()) || slideshow(&shown);
    form.set_enabled("position_label", has);
    form.set_enabled(POSITION, has);
    if let Some(Control::Combo(c)) = form.item_mut(POSITION).map(|i| &mut i.control) {
        for (item, (value, _)) in c.items.iter_mut().zip(POSITIONS) {
            item.greyed = *value == "span" && matches!(t, Target::Monitor(_));
        }
    }
    if let Some(i) = POSITIONS
        .iter()
        .position(|(v, _)| *v == s.wallpaper_position)
    {
        form.set_combo(POSITION, i);
    }
    for id in SLIDE_CONTROLS {
        form.set_enabled(id, show);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Desktop icons group's extensions row on Show and on Hide. The rows above are left out:
    /// the Home check box reads the user's name.
    #[test]
    fn the_desktop_icons_group_pins_its_pixels_in_every_look() {
        reprisekit::pins::fonts();
        use reprisekit::controls::form;
        use reprisekit::interface::Interface;
        use reprisekit::pins::fnv;
        let row = Rect::new(X, 330, 191, 52);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::theme::Theme {
                access_keys: true,
                ..reprisekit::interfaces::theme_for(i)
            };
            let text = reprisekit::text::TextRenderer::load(&theme.fonts);
            let mut hashes = [0; 2];
            for (k, hide) in [false, true].into_iter().enumerate() {
                let mut f = page(Area::MIN);
                let s = Settings {
                    hide_extensions: hide,
                    ..Settings::default()
                };
                follow(&mut f, &s);
                follow_use_for(&mut f, &s, &[]);
                crate::pages::write_form(&mut f, &s);
                let mut c = Canvas::new(row.right() as u32, row.bottom() as u32);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                form::draw(
                    &mut c,
                    &text,
                    &theme.paint(),
                    &f,
                    false,
                    theme.fonts.size_px,
                );
                hashes[k] = fnv(&c.copy_rect(row));
            }
            assert_ne!(
                hashes[0], hashes[1],
                "{i:?}: the combo shows Show, then Hide"
            );
            let states = ["Show", "Hide"];
            got.extend(
                states
                    .into_iter()
                    .zip(hashes)
                    .map(|(state, h)| (format!("{i:?} {state}"), h)),
            );
        }
        let file = reprisekit::crate_dir!().join("tests/pins/desktop_icons_group.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn a_desktop_shows_its_own_picture_else_the_one_for_all() {
        let mut s = Settings {
            desktops: 3,
            wallpaper: "~/w/a.jpg".into(),
            slideshow: "~/Slides".into(),
            wallpaper_desktops: vec!["".into(), "reprise:tarn/dusk".into()],
            desktop_names: vec!["Work".into()],
            ..Settings::default()
        };
        assert_eq!(view(&s, &Target::All).slideshow, "~/Slides");
        assert_eq!(
            view(&s, &Target::Desktop(0)).wallpaper,
            "",
            "under a slideshow a desktop has no picture of its own"
        );
        assert_eq!(
            view(&s, &Target::Desktop(0)).slideshow,
            "",
            "a desktop picks one picture"
        );
        assert_eq!(
            preview(&s, &Target::Desktop(0)).slideshow,
            "~/Slides",
            "the monitor shows the slideshow"
        );
        assert_eq!(view(&s, &Target::Desktop(1)).wallpaper, "reprise:tarn/dusk");
        assert_eq!(preview(&s, &Target::Desktop(1)).slideshow, "");
        s.slideshow.clear();
        assert_eq!(view(&s, &Target::Desktop(2)).wallpaper, "~/w/a.jpg");
        s.slideshow = "~/Slides".into();
        assert_eq!(
            use_for_rows(&s, &[]),
            [
                all_desktops(),
                "Work".into(),
                "Desktop 2".into(),
                "Desktop 3".into()
            ]
        );
        set_for_desktop(&mut s, 2, "/p/c.png".into());
        assert_eq!(s.wallpaper_desktops, ["", "reprise:tarn/dusk", "/p/c.png"]);
        set_for_desktop(&mut s, 2, String::new());
        assert_eq!(
            s.wallpaper_desktops,
            ["", "reprise:tarn/dusk"],
            "no picture of its own drops it"
        );
        s.slideshow.clear();
        set_for_desktop(&mut s, 1, "~/w/a.jpg".into());
        assert!(
            s.wallpaper_desktops.is_empty(),
            "the picture for all drops it"
        );
        s.desktops = 1;
        assert_eq!(use_for_rows(&s, &[]), [all_desktops()]);
    }

    #[test]
    fn a_pictures_row_icon_is_the_middle_square_of_its_thumbnail() {
        let (r, g, b) = (0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF);
        let mut t = Canvas::new(4, 2);
        t.pixels = vec![r, g, g, b, r, g, g, b];
        let icon = picture_icon(&t, 2, 1);
        assert_eq!((icon.width, icon.height, icon.scale()), (2, 2, 1));
        assert_eq!(icon.pixels, [g; 4]);
        let icon = picture_icon(&t, 1, 2);
        assert_eq!((icon.width, icon.height, icon.scale()), (1, 1, 2));
        assert_eq!(icon.pixels, [g; 4]);
    }

    #[test]
    fn use_for_grows_with_the_column_up_to_the_widest_combo() {
        let width = |a: Area| page(a).item(USE_FOR).expect("Use for").rect.width;
        let at_min = width(Area::MIN);
        let wider = Area {
            w: Area::MIN.w + 100,
            ..Area::MIN
        };
        assert_eq!(width(wider), at_min + 100);
        let widest = Area {
            w: Area::W_MAX,
            ..Area::MIN
        };
        assert_eq!(width(widest), crate::pages::COMBO_MAX);
    }

    #[test]
    fn span_is_greyed_while_use_for_picks_one_monitor() {
        let monitors = ["DP-1", "HDMI-A-1"].map(|n| Monitor {
            name: n.into(),
            label: n.into(),
            ..Monitor::default()
        });
        let s = Settings {
            desktops: 1,
            wallpaper: "~/w/a.jpg".into(),
            wallpaper_position: "span".into(),
            ..Settings::default()
        };
        let span = POSITIONS.iter().position(|(v, _)| *v == "span").unwrap();
        let greyed = |f: &Form| match f.item(POSITION).map(|i| &i.control) {
            Some(Control::Combo(c)) => c.items[span].greyed,
            _ => panic!("the Position combo"),
        };
        let mut f = page(Area::MIN);
        follow_use_for(&mut f, &s, &monitors);
        assert_eq!(f.combo_selected(POSITION), Some(span));
        assert!(!greyed(&f), "for all monitors");
        f.set_combo(USE_FOR, 2);
        follow_use_for(&mut f, &s, &monitors);
        assert!(greyed(&f), "for HDMI-A-1 alone");
        assert_eq!(f.combo_selected(POSITION), Some(span), "taken from all");
    }

    /// Three 1920x1080 monitors side by side, the third off.
    fn three_monitors() -> Vec<Monitor> {
        ["DP-1", "DP-2", "DP-3"]
            .into_iter()
            .enumerate()
            .map(|(i, n)| Monitor {
                name: n.into(),
                label: n.into(),
                keep: n.len(),
                rect: match i {
                    2 => Rect::default(),
                    _ => Rect::new(1920 * i as i32, 0, 1920, 1080),
                },
            })
            .collect()
    }

    #[test]
    fn spread_takes_the_monitors_spanning_the_picture_shown() {
        let monitors = three_monitors();
        let mut s = Settings {
            wallpaper: "/w/a.png".into(),
            wallpaper_position: "span".into(),
            ..Settings::default()
        };
        let (l, r) = (monitors[0].rect, monitors[1].rect);
        let both = l.union(&r);
        let one = |name: &str| Target::Monitor(name.into());
        assert_eq!(
            spread(&s, &Target::All, &monitors),
            Some(Spread {
                whole: both,
                parts: vec![l, r]
            }),
            "every monitor on, the one off left out"
        );
        assert_eq!(
            spread(&s, &one("DP-2"), &monitors),
            Some(Spread {
                whole: both,
                parts: vec![r]
            })
        );
        assert_eq!(spread(&s, &one("DP-3"), &monitors), None, "DP-3 is off");
        s.output_wallpapers = vec![crate::model::OutputWallpaper {
            name: "DP-2".into(),
            wallpaper: "/w/b.png".into(),
            position: String::new(),
        }];
        assert_eq!(
            spread(&s, &Target::All, &monitors),
            None,
            "DP-1 spans alone: Fill"
        );
        assert_eq!(spread(&s, &one("DP-2"), &monitors), None);
        s.output_wallpapers[0].wallpaper = "/w/a.png".into();
        assert_eq!(
            spread(&s, &Target::All, &monitors).map(|sp| sp.parts),
            Some(vec![l, r]),
            "the shared picture as its own spans with the rest"
        );
        s.output_wallpapers[0].wallpaper = String::new();
        s.output_wallpapers[0].position = "fill".into();
        assert_eq!(spread(&s, &one("DP-2"), &monitors), None, "DP-2 fills");
        s.wallpaper_position = "fill".into();
        assert_eq!(spread(&s, &Target::All, &monitors), None);
    }

    #[test]
    fn a_spanned_picture_shows_each_monitor_its_part_and_all_of_them_together() {
        let monitors = three_monitors();
        let s = Settings {
            wallpaper: "/w/a.png".into(),
            wallpaper_position: "span".into(),
            background: "#0000FF".into(),
            ..Settings::default()
        };
        // The shape of the two monitors' box: red left, green right.
        let mut pic = Canvas::new(64, 18);
        pic.fill_rect(pic.bounds(), Color::rgb(0, 255, 0));
        pic.fill_rect(Rect::new(0, 0, 32, 18), Color::rgb(255, 0, 0));
        let pic = Picture {
            path: "/w/a.png".into(),
            canvas: Some(pic),
            source_w: 64,
        };
        let (red, green, blue) = (0xFFFF_0000, 0xFF00_FF00, 0xFF00_00FF);
        let shown = |t: &Target| {
            let sp = spread(&s, t, &monitors);
            match screen(&s, "/w/a.png", Some(&pic), sp.as_ref()) {
                Screen::Picture(c) => c,
                other => panic!("a picture, not {other:?}"),
            }
        };
        let dp1 = shown(&Target::Monitor("DP-1".into()));
        assert!(
            dp1.pixels.iter().all(|&p| p == red),
            "DP-1 shows the left half"
        );
        let dp2 = shown(&Target::Monitor("DP-2".into()));
        assert!(
            dp2.pixels.iter().all(|&p| p == green),
            "DP-2 shows the right half"
        );
        // 3840x1080 fit into 152x112 is 152x42, rows 35 to 76, on the colour.
        let all = shown(&Target::All);
        let (_, _, w, _) = MONITOR_SCREEN;
        assert_eq!(all.get(0, 34), blue, "the colour above the box");
        assert_eq!(all.get(0, 35), red);
        assert_eq!(all.get(w - 1, 76), green);
        assert_eq!(all.get(w - 1, 77), blue, "and below it");
        assert_eq!(all.get(75, 56), red, "the seam in the middle");
        assert_eq!(all.get(76, 56), green);
    }

    #[test]
    fn a_monitor_shows_its_own_picture_and_position_else_the_ones_for_all() {
        let monitors = vec![
            Monitor {
                name: "DP-1".into(),
                label: "1. DP-1".into(),
                ..Monitor::default()
            },
            Monitor {
                name: "HDMI-A-1".into(),
                label: "2. Dell U2412M on HDMI-A-1".into(),
                ..Monitor::default()
            },
        ];
        let mut s = Settings {
            desktops: 2,
            wallpaper: "~/w/a.jpg".into(),
            wallpaper_position: "fill".into(),
            slideshow: "~/Slides".into(),
            ..Settings::default()
        };
        assert_eq!(
            use_for_rows(&s, &monitors),
            [
                everywhere(),
                "Desktop 1".into(),
                "Desktop 2".into(),
                "1. DP-1".into(),
                "2. Dell U2412M on HDMI-A-1".into()
            ]
        );
        let mut f = page(Area::MIN);
        follow_use_for(&mut f, &s, &monitors);
        f.set_combo(USE_FOR, 4);
        let hdmi = Target::Monitor("HDMI-A-1".into());
        assert_eq!(target(&f, &s, &monitors), hdmi);
        f.set_combo(USE_FOR, 2);
        assert_eq!(target(&f, &s, &monitors), Target::Desktop(1));
        assert_eq!(view(&s, &hdmi).wallpaper, "");
        assert_eq!(view(&s, &hdmi).slideshow, "", "a monitor picks one picture");
        assert_eq!(preview(&s, &hdmi).slideshow, "~/Slides");
        set_for_monitor(
            &mut s,
            "HDMI-A-1",
            OwnKey::Wallpaper,
            "reprise:tarn/dusk".into(),
        );
        set_for_monitor(&mut s, "HDMI-A-1", OwnKey::Position, "center".into());
        set_for_monitor(&mut s, "DP-1", OwnKey::Position, "fill".into());
        assert_eq!(
            s.output_wallpapers,
            [crate::model::OutputWallpaper {
                name: "HDMI-A-1".into(),
                wallpaper: "reprise:tarn/dusk".into(),
                position: "center".into(),
            }],
            "the position for all is no position of its own"
        );
        assert_eq!(view(&s, &hdmi).wallpaper, "reprise:tarn/dusk");
        assert_eq!(view(&s, &hdmi).wallpaper_position, "center");
        assert_eq!(
            view(&s, &Target::Monitor("DP-1".into())).wallpaper_position,
            "fill"
        );
        set_for_monitor(
            &mut s,
            "HDMI-A-1",
            OwnKey::Wallpaper,
            PLAIN_WALLPAPER.into(),
        );
        assert_eq!(picked(&s, &hdmi), "none");
        let shown = preview(&s, &hdmi);
        assert_eq!(
            (&*shown.wallpaper, &*shown.slideshow),
            ("", ""),
            "the desktop colour alone, whatever the others show"
        );
        set_for_monitor(&mut s, "HDMI-A-1", OwnKey::Wallpaper, String::new());
        assert_eq!(
            s.output_wallpapers[0].wallpaper, "",
            "the shared row drops it"
        );
        clear_for_monitors(&mut s, &["HDMI-A-1".into()], OwnKey::Position);
        assert!(
            s.output_wallpapers.is_empty(),
            "an entry left with neither goes"
        );
        let one = Settings {
            desktops: 1,
            ..Settings::default()
        };
        assert_eq!(use_for_rows(&one, &monitors[..0]), [all_desktops()]);
        assert_eq!(
            use_for_rows(&one, &monitors),
            [
                all_monitors(),
                "1. DP-1".into(),
                "2. Dell U2412M on HDMI-A-1".into()
            ]
        );
    }

    #[test]
    fn a_monitor_lists_the_shared_picture_and_none_above_the_builtins() {
        let mut f = page(Area::MIN);
        let hdmi = Target::Monitor("HDMI-A-1".into());
        for (target, picked, want) in [
            (Target::All, "", Row::None),
            (Target::Desktop(0), "", Row::Shared),
            (hdmi.clone(), "", Row::Shared),
            (hdmi.clone(), PLAIN_WALLPAPER, Row::None),
            (
                hdmi,
                "reprise:tarn/dusk",
                Row::Builtin(builtin("reprise:tarn/dusk").unwrap()),
            ),
        ] {
            let listed = fill(&mut f, &target, &[], picked, None, &[]);
            let at = selected(&f).unwrap();
            assert_eq!(listed.row(at), Some(want), "{target:?} {picked:?}");
        }
    }

    #[test]
    fn all_monitors_keeps_a_disconnected_monitors_own_picture() {
        let mut s = Settings {
            output_wallpapers: ["DP-1", "DP-2"]
                .map(|n| crate::model::OutputWallpaper {
                    name: n.into(),
                    wallpaper: "/w/own.png".into(),
                    position: "tile".into(),
                })
                .to_vec(),
            ..Settings::default()
        };
        clear_for_monitors(&mut s, &["DP-1".into()], OwnKey::Wallpaper);
        let names: Vec<(&str, &str, &str)> = (s.output_wallpapers.iter())
            .map(|o| (o.name.as_str(), o.wallpaper.as_str(), o.position.as_str()))
            .collect();
        assert_eq!(
            names,
            [("DP-1", "", "tile"), ("DP-2", "/w/own.png", "tile")]
        );
    }

    #[test]
    fn a_monitor_picked_greys_the_mode_and_shows_its_position() {
        let monitors = vec![
            Monitor {
                name: "DP-1".into(),
                label: "1. DP-1".into(),
                ..Monitor::default()
            },
            Monitor {
                name: "DP-2".into(),
                label: "2. DP-2".into(),
                ..Monitor::default()
            },
        ];
        let s = Settings {
            wallpaper: "/w/a.jpg".into(),
            wallpaper_position: "fill".into(),
            output_wallpapers: vec![crate::model::OutputWallpaper {
                name: "DP-2".into(),
                wallpaper: String::new(),
                position: "tile".into(),
            }],
            desktops: 1,
            ..Settings::default()
        };
        let mut f = page(Area::MIN);
        follow_use_for(&mut f, &s, &monitors);
        f.set_combo(USE_FOR, 2);
        follow_use_for(&mut f, &s, &monitors);
        let combo = |f: &Form, id: &str| match &f.item(id).unwrap().control {
            Control::Combo(c) => (c.enabled, c.selected),
            _ => panic!("{id} is a combo"),
        };
        assert!(!combo(&f, MODE).0, "a monitor shows one picture");
        assert_eq!(combo(&f, POSITION), (true, 3), "DP-2 tiles");
        follow_use_for(&mut f, &s, &monitors[..1]);
        assert_eq!(
            f.combo_selected(USE_FOR),
            Some(0),
            "a monitor unplugged is no longer picked"
        );
        assert_eq!(combo(&f, POSITION), (true, 0));
    }

    /// The Use for row with all desktops picked, with a desktop picked, and greyed with one desktop.
    #[test]
    fn the_use_for_row_pins_its_pixels_in_every_look() {
        reprisekit::pins::fonts();
        use reprisekit::controls::form;
        use reprisekit::interface::Interface;
        use reprisekit::pins::fnv;
        let row = Rect::new(RX, 270, rw(Area::MIN), 25);
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::theme::Theme {
                access_keys: true,
                ..reprisekit::interfaces::theme_for(i)
            };
            let text = reprisekit::text::TextRenderer::load(&theme.fonts);
            let mut hashes = [0; 3];
            for (k, (desktops, pick)) in [(4, 0), (4, 2), (1, 0)].into_iter().enumerate() {
                let mut f = page(Area::MIN);
                let s = Settings {
                    desktops,
                    ..Settings::default()
                };
                follow(&mut f, &s);
                follow_use_for(&mut f, &s, &[]);
                f.set_combo(USE_FOR, pick);
                let mut c = Canvas::new(row.right() as u32, row.bottom() as u32);
                c.fill_rect(c.bounds(), theme.colors.button_face);
                form::draw(
                    &mut c,
                    &text,
                    &theme.paint(),
                    &f,
                    false,
                    theme.fonts.size_px,
                );
                hashes[k] = fnv(&c.copy_rect(row));
            }
            assert!(
                hashes[0] != hashes[1] && hashes[0] != hashes[2],
                "{i:?}: a desktop's name and the greyed row differ from all desktops"
            );
            let states = ["all", "Desktop 2", "greyed"];
            got.extend(
                states
                    .into_iter()
                    .zip(hashes)
                    .map(|(state, h)| (format!("{i:?} {state}"), h)),
            );
        }
        let file = reprisekit::crate_dir!().join("tests/pins/use_for_row.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn the_use_for_row_sits_between_the_colour_and_the_widgets() {
        let f = page(Area::MIN);
        let combo = f.item(USE_FOR).unwrap().rect;
        let colour = f.item("background").unwrap().rect;
        let widgets = f.item("widgets_group").unwrap().rect;
        assert_eq!(combo, Rect::new(RX + 48, 272, rw(Area::MIN) - 48, 21));
        assert!(combo.y > colour.bottom() && combo.bottom() < widgets.y);
        assert!(combo.right() <= Area::MIN.right());
    }

    #[test]
    fn the_list_names_each_picture_and_picks_the_pending_one() {
        let mut f = page(Area::MIN);
        let paths = [
            PathBuf::from("/w/Blue Hills.jpg"),
            PathBuf::from("/p/tile.PNG"),
        ];
        let built = fill(&mut f, &Target::All, &paths, "/p/tile.PNG", None, &[]);
        let n = builtins().len();
        assert_eq!(built.builtins(), builtins());
        match &f.item(WALLPAPER).unwrap().control {
            Control::ListBox { list, icons } => {
                assert_eq!(list.items[0], "(None)");
                assert_eq!(list.items[1], "Supplied pictures");
                assert_eq!(list.items[n + 2..], ["Your pictures", "Blue Hills", "tile"]);
                assert_eq!(list.selected, Some(n + 4));
                assert_eq!(icons.len(), n + 5);
            }
            _ => panic!("the wallpaper list is a list box"),
        }
        assert_eq!(
            selected(&f).and_then(|i| built.row(i)),
            Some(Row::Picture(1))
        );
        fill(&mut f, &Target::All, &paths, "", None, &[]);
        assert_eq!(selected(&f), Some(0), "no wallpaper is (None)");
    }

    #[test]
    fn supplied_pictures_come_before_the_persons_own_each_under_a_heading() {
        let paths = [
            "/home/u/Pictures/Beach.jpg",
            "/usr/share/backgrounds/Dunes.jpg",
            "/home/u/Pictures/2019/Oak.jpg",
            "/usr/share/wallpapers/Zen/contents/images/zen.png",
        ]
        .map(PathBuf::from);
        let n = builtins().len();
        let (mut list, _, listed) = rows(&Target::All, &paths, "", None, &[]);
        assert_eq!(
            list.items[n + 2..],
            ["Dunes", "zen", "Your pictures", "Beach", "Oak"]
        );
        assert_eq!(listed.row(n + 2), Some(Row::Picture(1)));
        assert_eq!(listed.row(n + 5), Some(Row::Picture(0)));
        let headings: Vec<usize> = (0..list.items.len())
            .filter(|&i| list.is_heading(i))
            .collect();
        assert_eq!(headings, [1, n + 4]);
        list.select(n + 3, LIST_ROWS);
        list.step(1, LIST_ROWS);
        assert_eq!(list.selected, Some(n + 5), "Down steps over a heading");
        list.step(-1, LIST_ROWS);
        assert_eq!(list.selected, Some(n + 3));

        let (list, _, _) = rows(&Target::All, &paths[1..2], "", None, &[]);
        assert_eq!(
            list.items.last().unwrap(),
            "Dunes",
            "no heading over nothing"
        );
    }

    #[test]
    fn every_picture_row_shares_the_one_picture_icon() {
        let picture = Rc::new(Canvas::new(16, 16));
        let icons = (None, Some(picture.clone()));
        let paths: Vec<PathBuf> = (0..50).map(|i| format!("/p/{i}.png").into()).collect();
        let (_, row_icons, built) = rows(&Target::All, &paths, "", Some(&icons), &[]);
        let own = (0..).find(|&i| built.row(i) == Some(Row::Own)).unwrap();
        let pictures = &row_icons[own + 1..];
        assert_eq!(pictures.len(), paths.len());
        for icon in pictures {
            assert!(
                Rc::ptr_eq(icon.as_ref().unwrap(), &picture),
                "each row holds the one icon"
            );
        }
        assert_eq!(Rc::strong_count(&picture), 2 + paths.len());
    }

    #[test]
    fn pictures_sharing_a_name_show_their_extensions_or_folders_and_every_picture_tips_its_path() {
        let mut f = page(Area::MIN);
        let paths = [
            "/p/conv.jxl",
            "/p/conv.png",
            "/w/a/default.png",
            "/x/b/default.png",
            "/w/dunes.jpg",
        ]
        .map(PathBuf::from);
        fill(&mut f, &Target::All, &paths, "", None, &[]);
        let n = builtins().len();
        match &f.item(WALLPAPER).unwrap().control {
            Control::ListBox { list, .. } => {
                assert_eq!(
                    list.items[n + 3..],
                    [
                        "conv.jxl",
                        "conv.png",
                        "default.png",
                        "default.png",
                        "dunes"
                    ]
                );
                assert_eq!(list.detail[n + 3..], ["", "", "a", "b", ""]);
                assert_eq!(list.tips.len(), n + 8);
                assert!(list.tips[..n + 3].iter().all(String::is_empty));
                assert_eq!(list.tips[n + 3..], paths.map(|p| p.display().to_string()));
            }
            _ => panic!("the wallpaper list is a list box"),
        }
    }

    #[test]
    fn the_list_opens_with_the_builtins_and_picks_the_pending_one() {
        let mut f = page(Area::MIN);
        let thumbs: Vec<(Builtin, Rc<Canvas>)> = builtins()
            .into_iter()
            .map(|b| (b, Rc::new(Canvas::new(16, 16))))
            .collect();
        let built = fill(
            &mut f,
            &Target::All,
            &[PathBuf::from("/w/a.jpg")],
            "reprise:tarn/dusk",
            None,
            &thumbs,
        );
        let Control::ListBox { list, icons } = &f.item(WALLPAPER).unwrap().control else {
            panic!("the wallpaper list is a list box");
        };
        let at = list.selected.unwrap();
        assert_eq!(list.items[at], "Tarn (dusk)");
        assert_eq!(list.detail[at], "Reprise", "a built-in says whose it is");
        assert!(icons[at].is_some(), "a built-in row shows its thumbnail");
        assert_eq!(
            built.row(at),
            Some(Row::Builtin(builtin("reprise:tarn/dusk").unwrap()))
        );
        assert!(list.items.contains(&"Flow (glass color)".to_string()));
        assert!(list.items.contains(&"Terraces (frost)".to_string()));
        assert_eq!(builtins().len(), 42 + 4);
        // The glass-coloured row is picked for its own spelling.
        let built = fill(
            &mut f,
            &Target::All,
            &[],
            "reprise:caustic/glass",
            None,
            &[],
        );
        assert_eq!(
            selected(&f).and_then(|i| built.row(i)),
            Some(Row::Builtin(builtin("reprise:caustic/glass").unwrap()))
        );
    }

    #[test]
    fn a_grey_or_hue_builtin_the_config_names_gets_its_own_row_before_the_pictures() {
        let mut f = page(Area::MIN);
        let paths = [PathBuf::from("/w/a.jpg")];
        let n = builtins().len();
        for uri in ["reprise:flow/grey", "reprise:caustic/hue-30-dark"] {
            let b = builtin(uri).unwrap();
            let thumbs = [(b, Rc::new(Canvas::new(16, 16)))];
            let built = fill(&mut f, &Target::All, &paths, uri, None, &thumbs);
            assert_eq!(
                built.builtins().len(),
                n + 1,
                "{uri} is listed once, after the built-ins"
            );
            let Control::ListBox { list, icons } = &f.item(WALLPAPER).unwrap().control else {
                panic!("the wallpaper list is a list box");
            };
            assert_eq!(list.selected, Some(n + 2), "{uri} is picked, not (None)");
            assert_eq!(list.items[n + 2], builtin_label(b));
            assert_eq!(list.items[n + 4], "a");
            assert!(icons[n + 2].is_some(), "{uri} shows its thumbnail");
            assert_eq!(built.row(n + 2), Some(Row::Builtin(b)));
            assert_eq!(built.row(n + 4), Some(Row::Picture(0)));
            set_thumbs(&mut f, &built, &[]);
            let Control::ListBox { icons, .. } = &f.item(WALLPAPER).unwrap().control else {
                panic!("the wallpaper list is a list box");
            };
            assert!(icons[n + 2].is_none(), "thumbnails are matched by built-in");
        }
        assert_eq!(
            fill(
                &mut f,
                &Target::All,
                &paths,
                "reprise:flow/ember",
                None,
                &[]
            )
            .builtins(),
            builtins()
        );
    }

    #[test]
    fn a_builtin_on_the_monitor_is_its_glass_coloured_spelling_and_fills_it() {
        let mut s = Settings {
            wallpaper: "reprise:flow/glass".into(),
            mode: "dark".into(),
            ..Settings::default()
        };
        assert_eq!(monitor_file(&s, &[], None), "reprise:flow/night");
        s.wallpaper = "reprise:ridges/dusk".into();
        assert_eq!(monitor_file(&s, &[], None), "reprise:ridges/dusk");
        let mut f = page(Area::MIN);
        follow(&mut f, &s);
        follow_use_for(&mut f, &s, &[]);
        match &f.item(POSITION).unwrap().control {
            Control::Combo(c) => assert!(!c.enabled),
            _ => panic!("the position is a combo"),
        }
    }

    #[test]
    fn a_slideshow_lists_the_folders_and_shows_the_first_picture_of_its_own() {
        let pics = [
            PathBuf::from("/w/b/dunes.jpg"),
            PathBuf::from("/w/a/hills.jpg"),
            PathBuf::from("/w/a/lake.jpg"),
        ];
        let found = folders(&pics, Some(PathBuf::from("/x/Mine")));
        assert_eq!(
            found,
            ["/w/a", "/w/b", "/x/Mine"].map(PathBuf::from).to_vec(),
            "each folder once, by name"
        );
        let mut f = page(Area::MIN);
        fill_folders(&mut f, &found, "/w/b", None);
        match &f.item(WALLPAPER).unwrap().control {
            Control::ListBox { list, .. } => {
                assert_eq!(list.items, ["a", "b", "Mine"]);
                assert_eq!(list.selected, Some(1));
            }
            _ => panic!("the wallpaper list is a list box"),
        }
        let s = Settings {
            wallpaper: "/w/b/dunes.jpg".into(),
            slideshow: "/w/a".into(),
            ..Settings::default()
        };
        let listed = [
            PathBuf::from("/w/a/hills.jpg"),
            PathBuf::from("/w/a/lake.jpg"),
        ];
        assert_eq!(monitor_file(&s, &listed, None), "/w/a/hills.jpg");
        let one = Settings {
            slideshow: String::new(),
            ..s
        };
        assert_eq!(monitor_file(&one, &listed, None), "/w/b/dunes.jpg");
    }

    #[test]
    fn a_slideshow_shows_the_first_picture_of_its_own_folder_listing() {
        let s = Settings {
            slideshow: "/far/Trips".into(),
            ..Settings::default()
        };
        assert_eq!(
            monitor_file(&s, &[], None),
            "",
            "the desktop colour until listed"
        );
        let other = [PathBuf::from("/w/a/hills.jpg")];
        assert_eq!(
            monitor_file(&s, &other, None),
            "",
            "another folder's listing"
        );
        let listed = [
            PathBuf::from("/far/Trips/coast.jpg"),
            PathBuf::from("/far/Trips/hut.png"),
        ];
        assert_eq!(monitor_file(&s, &listed, None), "/far/Trips/coast.jpg");
    }

    #[test]
    fn the_applied_slideshow_shows_the_picture_the_desktop_shows_now() {
        let applied = Settings {
            slideshow: "/far/Trips".into(),
            ..Settings::default()
        };
        let now = Path::new("/far/Trips/hut.png");
        let listed = [
            PathBuf::from("/far/Trips/coast.jpg"),
            PathBuf::from("/far/Trips/hut.png"),
        ];
        let live = live_slide(&applied, &applied, Some(now));
        assert_eq!(live, Some(now));
        assert_eq!(monitor_file(&applied, &listed, live), "/far/Trips/hut.png");
        assert_eq!(live_slide(&applied, &applied, None), None);
        assert_eq!(
            live_slide(&Settings::default(), &applied, Some(now)),
            None,
            "no slideshow applied"
        );

        let picked = Settings {
            slideshow: "/far/Walks".into(),
            ..Settings::default()
        };
        assert_eq!(
            live_slide(&applied, &picked, Some(now)),
            None,
            "a folder not yet applied"
        );
        let walks = [PathBuf::from("/far/Walks/moor.jpg")];
        assert_eq!(
            monitor_file(&picked, &walks, Some(now)),
            "/far/Walks/moor.jpg",
            "a picture outside the folder is not its slide"
        );

        let own = Settings {
            wallpaper_desktops: vec!["/w/b/dunes.jpg".into()],
            ..applied.clone()
        };
        let desktop = preview(&own, &Target::Desktop(0));
        assert_eq!(monitor_file(&desktop, &listed, live), "/w/b/dunes.jpg");

        let own = Settings {
            output_wallpapers: vec![crate::model::OutputWallpaper {
                name: "HDMI-A-1".into(),
                wallpaper: "/w/b/dunes.jpg".into(),
                position: String::new(),
            }],
            ..applied.clone()
        };
        let hdmi = preview(&own, &Target::Monitor("HDMI-A-1".into()));
        assert_eq!(monitor_file(&hdmi, &listed, live), "/w/b/dunes.jpg");
        let dp = preview(&own, &Target::Monitor("DP-1".into()));
        assert_eq!(
            monitor_file(&dp, &listed, live),
            "/far/Trips/hut.png",
            "a monitor without a picture of its own"
        );
    }

    #[test]
    fn a_slideshow_starts_on_the_folder_picked_before_else_the_wallpapers() {
        let dir = std::env::temp_dir().join(format!("reprise-slide-start-{}", std::process::id()));
        let (trips, walls) = (dir.join("Trips"), dir.join("Walls"));
        std::fs::create_dir_all(&trips).unwrap();
        std::fs::create_dir_all(&walls).unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let wall = s(&walls.join("dunes.jpg"));
        assert_eq!(slideshow_start(&s(&trips), &wall), Some(s(&trips)));
        assert_eq!(slideshow_start("", &wall), Some(s(&walls)));
        assert_eq!(
            slideshow_start(&s(&dir.join("gone")), &wall),
            Some(s(&walls)),
            "a folder since removed is skipped"
        );
        assert_eq!(slideshow_start("", "reprise:flow/night"), None);
        assert_eq!(slideshow_start("", ""), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_slideshow_controls_follow_the_mode() {
        let mut f = page(Area::MIN);
        let mut s = Settings::default();
        follow(&mut f, &s);
        follow_use_for(&mut f, &s, &[]);
        assert_eq!(f.combo_selected(MODE), Some(0));
        let on = |f: &Form, id: &str| match &f.item(id).unwrap().control {
            Control::Check { enabled, .. } => *enabled,
            Control::Combo(c) => c.enabled,
            _ => true,
        };
        assert!(!on(&f, INTERVAL) && !on(&f, "slideshow_shuffle"));
        s.slideshow = "~/Pictures".into();
        follow(&mut f, &s);
        follow_use_for(&mut f, &s, &[]);
        assert_eq!(f.combo_selected(MODE), Some(1));
        assert!(on(&f, INTERVAL) && on(&f, "slideshow_shuffle"));
    }

    #[test]
    fn only_a_pending_wallpaper_not_on_the_monitor_is_decoded() {
        assert_eq!(
            next_decode("/w/b.png", Some("/w/a.png"), true),
            None,
            "one decode at a time"
        );
        assert_eq!(
            next_decode("/w/b.png", Some("/w/a.png"), false),
            Some(PathBuf::from("/w/b.png"))
        );
        assert_eq!(
            next_decode("/w/b.png", None, false),
            Some(PathBuf::from("/w/b.png"))
        );
        assert_eq!(
            next_decode("", None, false),
            None,
            "no wallpaper, nothing to decode"
        );
        if let Some(home) = std::env::var_os("HOME") {
            let want = Path::new(&home).join("w/a.png");
            assert_eq!(
                next_decode(&want.to_string_lossy(), Some("~/w/a.png"), false),
                None,
                "the monitor shows the file however the config spells it"
            );
        }
    }
}
