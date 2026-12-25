//! Reprise Blue: its colour schemes ([`Variant`]), the painters that draw every part from them, and
//! the style they make.

mod bar;
mod capbutton;
mod controls;
mod copyflight;
mod frame;
pub mod logon;
pub mod menus;
pub mod overview;
mod peak;
mod pie;
pub mod powerpanel;
pub mod scheme;
mod start;
pub mod startpanel;
mod taskbadge;
mod taskbutton;
mod taskprogress;
mod trayarrow;
pub mod trayart;

use std::sync::{Arc, Mutex};

use crate::metrics::{ControlMetrics, FileDlgMetrics, StartMenuMetrics};
use crate::raster::Insets;
use crate::raster::Rect;
use crate::style::{Part, PartImage, Shadow, SoftShadow, State, Style, TextSpec, TrackMarks};
use crate::taskbar::{ClockBox, LabelledButton, StartMenuDock, TaskbarShape, TrayArrow};
use crate::theme::{Color, Metrics};
use reprisexdg::mutex::lock;

/// Env var carrying Blue's colour scheme to clients, spelled as [`Variant::as_str`], beside
/// [`crate::interface::ENV`].
pub const ENV: &str = "REPRISE_BLUE_VARIANT";

reprisexdg::names! {
    /// Every variant draws the same parts at the same sizes; only pixels and system colours differ.
    /// `v as usize` indexes `ALL`, the order a scheme list shows.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub enum Variant {
        #[default]
        Blue = "Blue",
        Olive = "Olive Green",
        Silver = "Silver",
        Slate = "Slate",
        Sapphire = "Sapphire",
        Obsidian = "Obsidian",
        Ember = "Ember",
        Cobalt = "Cobalt",
        Carbon = "Carbon",
        Steel = "Steel",
    }
}

impl Variant {
    pub fn as_str(self) -> &'static str {
        match self {
            Variant::Blue => "blue",
            Variant::Olive => "olive",
            Variant::Silver => "silver",
            Variant::Slate => "slate",
            Variant::Sapphire => "sapphire",
            Variant::Obsidian => "obsidian",
            Variant::Ember => "ember",
            Variant::Cobalt => "cobalt",
            Variant::Carbon => "carbon",
            Variant::Steel => "steel",
        }
    }

    pub fn parse(s: &str) -> Option<Variant> {
        Variant::ALL.into_iter().find(|v| v.as_str() == s)
    }

    /// The variant an [`ENV`] value names; unset or unknown is navy.
    pub fn from_env_value(v: Option<&str>) -> Variant {
        v.and_then(Variant::parse).unwrap_or_default()
    }
}

/// A Blue scheme as drawn: `variant`'s light scheme, or its dark twin when `dark`.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Tone {
    pub variant: Variant,
    pub dark: bool,
}

impl Tone {
    /// The light schemes, then the dark twins, each in [`Variant::ALL`] order.
    pub const ALL: [Tone; 2 * Variant::ALL.len()] = {
        let mut all = [Tone::new(Variant::Blue, false); 2 * Variant::ALL.len()];
        let mut i = 0;
        while i < all.len() {
            all[i] = Tone::new(Variant::ALL[i % Variant::ALL.len()], i >= Variant::ALL.len());
            i += 1;
        }
        all
    };

    pub const fn new(variant: Variant, dark: bool) -> Tone {
        Tone { variant, dark }
    }

    /// Navy light when `look` is not Blue.
    pub fn of(look: &crate::paint::Look) -> Tone {
        look.style()
            .filter(|st| st.name == NAME)
            .map_or_else(Tone::default, |st| Tone::ALL[st.key as usize])
    }

    /// Into [`Tone::ALL`], and the [`Style::key`] of its style.
    fn index(self) -> usize {
        self.variant as usize + usize::from(self.dark) * Variant::ALL.len()
    }
}

impl From<Variant> for Tone {
    fn from(variant: Variant) -> Tone {
        Tone::new(variant, false)
    }
}

impl std::fmt::Debug for Tone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.variant)?;
        if self.dark {
            f.write_str(" dark")?;
        }
        Ok(())
    }
}

pub fn style() -> Arc<Style> {
    style_for(Variant::Blue)
}

pub fn style_in(v: Variant, dark: bool) -> Arc<Style> {
    style_for(Tone::new(v, dark))
}

/// Built on first use and shared; another scale builds it again ([`Style::at_scale`]).
pub fn style_for(t: impl Into<Tone>) -> Arc<Style> {
    let t = t.into();
    lock(&STYLES[t.index()])
        .get_or_insert_with(|| Arc::new(build(t, 1).with_rescale(move |n| build(t, n))))
        .clone()
}

static STYLES: [Mutex<Option<Arc<Style>>>; Tone::ALL.len()] =
    [const { Mutex::new(None) }; Tone::ALL.len()];

/// What still holds a style keeps it.
pub(crate) fn forget() {
    for style in &STYLES {
        lock(style).take();
    }
    trayart::SET.forget();
}

/// `side` is in design px.
fn sided_buttons(v: Tone, scale: i32, side: i32) -> Vec<(Part, PartImage)> {
    let mut parts: Vec<(Part, PartImage)> = [
        (Part::MinButton, capbutton::Glyph::Minimize),
        (Part::MaxButton, capbutton::Glyph::Maximize),
        (Part::RestoreButton, capbutton::Glyph::Restore),
        (Part::CloseButton, capbutton::Glyph::Close),
    ]
    .into_iter()
    .map(|(part, g)| (part, capbutton::caption_button_sized(v.scheme(), g, scale, side)))
    .collect();
    parts.extend(controls::help_sized(v, scale, side));
    parts
}

/// How far a selected desktop label's edge darkens the highlight: the default wallpaper runs
/// through the highlight's own blue, where an unedged box would vanish.
pub(crate) const DESKTOP_LABEL_EDGE: u8 = 112;

const NAME: &str = "Blue";

/// Parts painted from geometry are painted at `scale` and marked with it; other parts are
/// design-size art the draw magnifies.
fn build(v: Tone, scale: i32) -> Style {
    debug_assert!(scale >= 1, "a style for scale {scale}");
    let inks = v.scheme().inks;
    let style = Style::new(
        NAME,
        v.scheme().system.clone(),
        metrics(v),
        caption_text(v),
        start_text(v),
        v.scheme().inks.bar_text,
        taskbar_shape(),
    )
    .with_key(v.index() as u64)
    .with_controls(controls(v))
    .with_copy_flight(copyflight::paint)
    .with_pie(pie::palette(v))
    .with_peak(peak::painter(v))
    .with_task_progress(taskprogress::painter(v))
    .with_task_badge(std::sync::Arc::new(taskbadge::paint))
    .with_flat_menus()
    .with_hung_veil(frame::HUNG_VEIL)
    .with_desktop_label_edge(DESKTOP_LABEL_EDGE)
    .with_workspace([inks.workspace; 2])
    .with_painted_group(&[Part::MenuFrame, Part::MenuItem], move || menus::parts(v.scheme(), scale))
    .with_text_color(Part::MenuItem, State::Hot, v.scheme().system.hilight_text)
    .with_track_marks(TrackMarks { ink: inks.track_tick, ..TrackMarks::LOW })
    .with_text_color(Part::PushButton, State::Disabled, inks.greyed_label)
    .with_text_color(Part::CheckBox, State::Disabled, inks.greyed_label)
    .with_text_color(Part::Radio, State::Disabled, inks.greyed_label)
    .with_text_color(Part::EditBorder, State::Disabled, v.scheme().system.gray_text)
    .with_text_color(Part::GroupBox, State::Normal, inks.group_label)
    .with_text_color(Part::CalendarBand, State::Normal, inks.calendar_letters)
    .with_text_color(Part::CalendarBand, State::Disabled, inks.calendar_letters)
    .with_text_color(Part::TaskButton, State::Normal, inks.task_normal)
    .with_text_color(Part::TaskButton, State::Hot, inks.task_normal)
    .with_text_color(Part::TaskButton, State::Checked, scheme::LIT_INK)
    .with_text_color(Part::TaskButton, State::CheckedHot, scheme::LIT_INK)
    .with_text_color(Part::TaskButton, State::Pressed, scheme::LIT_INK)
    .with_text_color(Part::TaskButton, State::Attention, scheme::LIT_INK)
    .with_painted(Part::Caption, move || frame::caption(v.scheme(), scale))
    .with_painted(Part::MaxCaption, move || frame::max_caption(v.scheme(), scale))
    .with_painted(Part::FrameLeft, move || frame::frame_left(v.scheme(), scale))
    .with_painted(Part::FrameRight, move || frame::frame_right(v.scheme(), scale))
    .with_painted(Part::FrameBottom, move || frame::frame_bottom(v.scheme(), scale));
    let style = [
        (Part::MinButton, capbutton::Glyph::Minimize),
        (Part::MaxButton, capbutton::Glyph::Maximize),
        (Part::RestoreButton, capbutton::Glyph::Restore),
        (Part::CloseButton, capbutton::Glyph::Close),
    ]
    .into_iter()
    .fold(style, |st, (part, glyph)| {
        st.with_painted(part, move || capbutton::caption_button(v.scheme(), glyph, scale))
    })
    .with_button_side(move |side| sided_buttons(v, scale, side))
    .with_choice_side(move |side| controls::choices(v, side, scale))
    .with_task_marks(move |g| controls::taskpane::grown_marks(v, scale, g))
    .with_bar_close(move |w, h| controls::bar_close_sized(v, scale, w, h))
    .with_painted(Part::Taskbar, move || bar::taskbar(v.scheme(), scale))
    .with_painted(Part::StartButton, move || start::start_button(v.scheme(), scale))
    .with_start_pill(
        v.scheme().metrics.start_width() - crate::style::taskbar::START_LABEL_X,
        move |w, h| start::start_button_sized(v.scheme(), scale, w, h),
    )
    .with_painted(Part::TaskButton, move || taskbutton::task_button(v, scale))
    .with_painted(Part::TaskStack, move || taskbutton::stacks(v, scale))
    .with_painted(Part::TrayArea, move || bar::tray_area(v.scheme(), scale));
    let style = controls::toolbar::inks(v)
        .into_iter()
        .fold(style, |st, (part, state, ink)| st.with_text_color(part, state, ink));
    let style =
        controls::eager(v).into_iter().fold(style, |st, (part, img)| st.with_part(part, img));
    let style = controls::GROUPS.into_iter().fold(style, |st, (parts, paint)| {
        debug_assert!(
            !parts.iter().any(|&p| st.has_parts(&[p])),
            "blue control parts {parts:?} collide with a part already in the style"
        );
        st.with_painted_group(parts, move || paint(v, scale))
    });
    let style = controls::inks(v)
        .into_iter()
        .fold(style, |st, (part, state, ink)| st.with_text_color(part, state, ink));
    let tabs = caption_tabs(&style.caption_text);
    style
        .with_caption_tabs(tabs)
        .with_tray_arrow(move |g| trayarrow::art(&trayarrow::recipe(v), scale, g))
}

/// `title` is the ink of the band's titles: white washes under a light one, black under a dark one.
fn caption_tabs(title: &crate::style::TextSpec) -> crate::style::CaptionTabLook {
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    let black = Color::rgb(0, 0, 0);
    let c = title.color;
    let light = u32::from(c.r) + u32::from(c.g) + u32::from(c.b) > 3 * 0x80;
    let (wash, a) =
        if light { (white, [0x40, 0x24, 0x30, 0x48]) } else { (black, [0x18, 0x10, 0x14, 0x20]) };
    crate::style::CaptionTabLook {
        radius: 3,
        selected: (wash, a[0]),
        outline: (white, if light { 0x80 } else { 0x60 }),
        hot: (wash, a[1]),
        rest: (wash, 0),
        ghost: (wash, a[2]),
        close: 14,
        close_hot: (wash, a[3]),
        close_held: (black, 0x30),
        other_ink: (title.inactive, title.inactive),
    }
}

fn metrics(v: Tone) -> Metrics {
    Metrics {
        frame_width: 4,
        dialog_frame_width: 3,
        caption_height: 26,
        caption_button_width: 21,
        caption_button_height: 21,
        caption_button_right_margin: 2,
        caption_button_gap: 2,
        taskbar_height: 30,
        start_button_width: v.scheme().metrics.start_width(),
        task_button_max_width: 160,
        resize_border: 4,
        ..Metrics::default()
    }
}

fn controls(v: Tone) -> ControlMetrics {
    ControlMetrics {
        radio: 13,
        radio_x: -1,
        radio_label: 15,
        check: 13,
        check_label: 16,
        check_wrap: 16,
        check_wrap_dy: -1,
        scroll: 17,
        thumb_min: 10,
        combo_drop: 15,
        combo_gap: 3,
        combo_row: 13,
        list_row: 17,
        buddy_spin: 15,
        buddy_spin_inside: true,
        vtrack_thumb: 22,
        list_header: 20,
        header_arrow_end: 2,
        header_arrow_over: false,
        item_box: false,
        status_bar: 23,
        flyout_border: 2,
        clock_face: 0,
        task: controls::task_metrics(v),
        bar: controls::bar_metrics(),
        rebar: controls::rebar_metrics(v),
        toolbar: controls::toolbar_metrics(),
        menubar: controls::menubar_metrics(),
        address: controls::address_metrics(),
        places: controls::places_metrics(),
        file_dlg: FileDlgMetrics { dy: -1 },
        start_menu: start_menu_metrics(),
        text: crate::theme::TextUnits::ONE,
    }
}

fn start_menu_metrics() -> StartMenuMetrics {
    StartMenuMetrics {
        root: Insets::new(1, 2, 1, 1),
        sub: Insets::new(1, 1, 1, 1),
        separator_x: 2,
        lit_arrow_menu_text: true,
    }
}

fn caption_text(v: Tone) -> TextSpec {
    let s = v.scheme();
    TextSpec {
        family: vec!["Trebuchet MS".into(), "DejaVu Sans".into()],
        size_px: s.metrics.title_px.unsigned_abs(),
        family_sizes: Vec::new(),
        bold: true,
        italic: false,
        antialias: true,
        full_hinting: true,
        color: s.inks.title,
        inactive: s.inks.title_inactive,
        shadow: Some(Shadow { color: s.inks.title_shadow, dx: 1, dy: 1, soft: None }),
        ink_gamma: 1.0,
    }
}

/// Either family inks "start" 37 px wide. The pill never goes inactive, so `inactive` is the same
/// ink.
fn start_text(v: Tone) -> TextSpec {
    TextSpec {
        family: vec!["Franklin Gothic Medium".into(), "Trebuchet MS".into(), "DejaVu Sans".into()],
        size_px: 16,
        family_sizes: vec![("Franklin Gothic Medium".into(), 19)],
        bold: true,
        italic: true,
        antialias: true,
        full_hinting: true,
        color: scheme::LIT_INK,
        inactive: scheme::LIT_INK,
        shadow: Some(Shadow {
            color: v.scheme().inks.start_shadow,
            dx: 1,
            dy: 1,
            soft: Some(SoftShadow { size: 4, gain: (3, 2) }),
        }),
        ink_gamma: 0.5,
    }
}

/// The tray arrow's middle column lies on the well's left edge. The clock's `min_width` has room
/// for any 12-hour time.
fn taskbar_shape() -> TaskbarShape {
    TaskbarShape {
        start: Rect::new(0, 0, 0, 30),
        button_top: 3,
        button_bottom: 2,
        start_gap: 7,
        well_full_height: true,
        well_lead: 11,
        tray_gap: 2,
        tray_low: true,
        side_tray_inset: 0,
        tray_arrow: Some(TrayArrow {
            size: (19, 19),
            gap: 1,
            well_lead: -9,
            side_size: (Some(19), 19),
            side_gap: 2,
            side_lead: -8,
            side_inset: 3,
        }),
        clock: ClockBox { pad: 2, min_width: 48, right: 12 },
        start_icon: 18,
        task_icon: crate::icon::ICON_SIZE,
        icon_button: None,
        stack_room: 0,
        show_desktop_width: None,
        orb: false,
        orb_rise: None,
        two_line_clock: None,
        line_growth: 0,
        icon_grow: 0,
        text: crate::theme::TextUnits::ONE,
        start_menu: StartMenuDock::Into(4),
        labelled: LabelledButton::CLASSIC,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::Part;

    /// Its faces may be alike in some schemes.
    const BY_SCHEME: [Part; 5] = [
        Part::PushButton,
        Part::ScrollThumbV,
        Part::ScrollThumbH,
        Part::ScrollGripV,
        Part::ScrollGripH,
    ];

    fn alike(part: Part, a: State, b: State) -> bool {
        use Part::*;
        BY_SCHEME.contains(&part)
            || match (a, b) {
                (State::Normal, State::Disabled) => matches!(
                    part,
                    CalendarBand
                        | CloseButton
                        | GroupBox
                        | MinButton
                        | ProgressBar
                        | ProgressChunk
                        | RestoreButton
                        | ScrollTrackH
                        | ScrollTrackV
                        | TrackbarThumbV
                        | TrackbarTrack
                        | TrackbarTrackV
                ),
                (State::Hot, State::Pressed) => matches!(part, TaskCollapse | TaskCollapseMark),
                (State::Checked, State::Pressed) => part == TaskButton,
                _ => false,
            }
    }

    fn square(part: Part) -> bool {
        use Part::*;
        matches!(
            part,
            CheckBox
                | ExplorerBarHeader
                | FrameBottom
                | FrameLeft
                | FrameRight
                | HeaderFiller
                | HeaderItem
                | MaxCaption
                | MenuFrame
                | MenuItem
                | PlacesBar
                | Rebar
                | RebarBand
                | ScrollArrowDown
                | ScrollArrowLeft
                | ScrollArrowRight
                | ScrollArrowUp
                | ScrollThumbH
                | ScrollThumbV
                | ScrollTrackH
                | ScrollTrackV
                | StatusBar
                | TaskGroupBody
                | TaskPane
                | Taskbar
                | TrackbarTrack
                | TrackbarTrackV
                | TrayArea
        )
    }

    #[test]
    fn every_part_is_drawn_afresh_at_scale_2_with_states_apart_and_round_corners() {
        use crate::look::styled::fixture::{Exceptions, broken_rules};
        use Part::*;
        let mut broken = Vec::new();
        for t in Tone::ALL {
            let flat = t.scheme().metrics.radii.task_group_header == 0.0;
            let square =
                |p| square(p) || flat && matches!(p, TaskGroupHeader | TaskCollapse | TaskExpand);
            let but = Exceptions {
                magnified: &[CalendarBand, EditBorder, ListBorder],
                square: &square,
                cut: &[
                    ProgressChunk,
                    ScrollGripH,
                    ScrollGripV,
                    SizeBox,
                    StatusPane,
                    ToolbarSeparator,
                ],
                twins: &alike,
            };
            let st = style_for(t);
            broken.extend(broken_rules(&st, &but).into_iter().map(|e| format!("{t:?} {e}")));
            for part in st.part_keys() {
                let img = st.part(part).unwrap();
                let own_size = matches!(
                    part,
                    MinButton
                        | MaxButton
                        | RestoreButton
                        | CloseButton
                        | HelpButton
                        | HeaderSortArrow
                        | Radio
                        | SizeBox
                        | TrackbarThumb
                );
                let hollow = matches!(part, EditBorder | GroupBox | ListBorder);
                if (img.true_size, img.border_only) != (own_size, hollow) {
                    broken.push(format!("{t:?} {part:?} is stretched another way"));
                }
            }
        }
        assert!(broken.is_empty(), "{broken:#?}");
    }

    #[test]
    fn no_curve_is_edged_darker_than_the_darkest_solid_pixel_of_its_frame() {
        let light =
            |p: u32| -> u32 { [16, 8, 0].iter().map(|s| (p >> s & 0xFF) * 255 / (p >> 24)).sum() };
        for t in Tone::ALL {
            let st = style_for(t).at_scale(2);
            // Both cast a shadow.
            let shadowed = [Part::StatusPane, Part::TaskCollapseMark];
            for part in st.part_keys().filter(|p| !shadowed.contains(p)) {
                for (state, c) in st.part(part).unwrap().frames() {
                    let solid = c.pixels.iter().filter(|p| *p >> 24 == 0xFF);
                    let Some(floor) = solid.map(|&p| light(p)).min() else { continue };
                    for &p in c.pixels.iter().filter(|p| (0x20..0xFF).contains(&(*p >> 24))) {
                        // Rounding a faint pixel's channels moves its colour.
                        assert!(light(p) + 12 >= floor, "{t:?} {part:?} {state:?}: {p:08X}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_variant_round_trips_through_its_value() {
        for v in Variant::ALL {
            assert_eq!(Variant::parse(v.as_str()), Some(v));
        }
        assert_eq!(Variant::parse("olive"), Some(Variant::Olive));
        assert_eq!(Variant::parse("ember"), Some(Variant::Ember));
        assert_eq!(Variant::parse("green"), None);
        assert_eq!(Variant::from_env_value(Some("green")), Variant::Blue);
        assert_eq!(Variant::from_env_value(None), Variant::Blue);
    }

    #[test]
    fn every_variant_has_every_navy_part_under_its_own_key() {
        let navy = style();
        let looks: std::collections::HashSet<_> =
            Tone::ALL.map(|v| (style_for(v).name, style_for(v).key)).into();
        assert_eq!(looks.len(), Tone::ALL.len(), "one distinct look each");
        for v in Variant::ALL {
            let s = style_for(v);
            assert!(Arc::ptr_eq(&s, &style_for(v)), "{v:?} is built once");
            for part in navy.part_keys() {
                assert!(s.part(part).is_some(), "{v:?} has {part:?}");
            }
        }
        assert!(Arc::ptr_eq(&navy, &style_for(Variant::Blue)));
    }

    #[test]
    fn blue_frame_is_four_px_with_a_thirty_px_top() {
        let m = &style().metrics;
        assert_eq!((m.frame_width, m.frame_width + m.caption_height), (4, 30));
        assert_eq!(
            (m.caption_button_width, m.caption_button_height, m.caption_button_gap),
            (21, 21, 2)
        );
        assert_eq!(m.taskbar_height, 30);
    }

    #[test]
    fn the_start_label_asks_for_franklin_gothic_medium_then_trebuchet_ms() {
        let spec = start_text(Variant::Blue.into());
        assert_eq!(
            spec.family[..2],
            ["Franklin Gothic Medium", "Trebuchet MS"],
            "Franklin Gothic Medium first, Trebuchet MS as its fallback"
        );
        assert!(spec.bold && spec.italic, "the label asks for bold italic");
    }

    #[test]
    fn a_programs_work_area_is_the_shadow_grey_in_light_and_below_the_window_in_dark() {
        use crate::look::widgets::draw_workspace;
        use crate::raster::{Canvas, Rect};
        for v in Variant::ALL {
            for dark in [false, true] {
                let theme = crate::interfaces::blue_theme_in(v, dark);
                let mut c = Canvas::new(8, 8);
                draw_workspace(&mut c, &theme.paint(), Rect::new(0, 0, 8, 8));
                let got = c.get(4, 4);
                let cs = &theme.colors;
                if dark {
                    let lum = |argb: u32| {
                        crate::theme::Color::rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8)
                            .luminance()
                    };
                    assert!(
                        lum(got) <= cs.window.luminance(),
                        "{v:?} dark: the work area {got:08X} lies at or below the window {:?}",
                        cs.window
                    );
                } else {
                    assert_eq!(got, cs.button_shadow.argb(), "{v:?} light: the shadow grey");
                }
            }
        }
    }
}
