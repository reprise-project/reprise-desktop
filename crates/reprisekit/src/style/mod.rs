use crate::mutex::lock;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

pub mod frame;
pub(crate) mod startbloom;
pub mod taskbar;
pub(crate) mod trayarrow;

mod looks;
mod part;
mod spot;
mod text;

pub use looks::{
    BalloonLook, BalloonShadow, CaptionTabLook, DropList, DropShadow, FlyoutLook, GlassSpec,
    GroupLabel, MenuLook, NotifyInks, NotifyLook, PANE_AT, PageInks, PaneLook, PaneText, PanelSpec,
    SQUIRCLE_ROUND, SelectionBox, SheetShape, SheetSpec, TrackMarks, Well,
};
pub use part::{CHECK_STATES, Check, Layout, Part, PartImage, State};
pub use spot::{
    GlowingPair, SpotFit, SpotFrames, SpotLayer, SpotLight, TaskGlow, TaskSpot, glow_chroma,
};
pub use text::{CaptionTitle, GlowMask, Shadow, SoftShadow, TextSpec, TitleGlow};

use crate::metrics::ControlMetrics;

use crate::raster::{Canvas, Insets, Rect, nine_source};
use crate::taskbar::TaskbarShape;
use crate::theme::{Color, ColorScheme, Metrics, TextUnits};

#[derive(Clone)]
pub struct Style {
    pub name: &'static str,
    /// Tells apart styles that share a name but were built from different settings; 0 when the
    /// name alone says which style it is. [`crate::paint::Look`] compares both.
    pub key: u64,
    pub colors: ColorScheme,
    pub metrics: Metrics,
    pub caption_text: TextSpec,
    pub start_text: TextSpec,
    pub bar_text: Color,
    pub taskbar: TaskbarShape,
    pub glass: Option<GlassSpec>,
    pub caption_title: CaptionTitle,
    /// A maximized frame's title ink, focused then not, and the glow under it, where they
    /// differ from [`Style::caption_text`]'s and [`Style::caption_title`]'s.
    pub max_title: Option<([Color; 2], Option<TitleGlow>)>,
    /// The halo under labels a client draws over its frame's glass ([`Part::ClientGlass`]).
    pub label_glow: Option<TitleGlow>,
    /// The halo under the white text of a panel that must read over any backdrop
    /// ([`Part::InkPanel`]).
    pub panel_halo: Option<TitleGlow>,
    pub task_glow: Option<TaskGlow>,
    pub(crate) task_progress: Option<crate::taskbar::ProgressPainter>,
    pub(crate) task_badge: Option<crate::taskbar::BadgePainter>,
    task_spot: Option<Spot>,
    pub task_nudge: bool,
    pub greyed_field_frame: bool,
    pub combo_edit_border: bool,
    /// The wash over a hung window's client area.
    pub hung_veil: crate::frame::Veil,
    parts: HashMap<Part, Art>,
    pub controls: ControlMetrics,
    text_colors: HashMap<(Part, State), Ink>,
    pub group_label: GroupLabel,
    pub smooth_progress: bool,
    pub track_marks: TrackMarks,
    /// The help frames hold the ? box and the close box joined, the ? box at the left as wide as
    /// the frame lays it out.
    pub joined_help: bool,
    /// A scroll arrow held at its end of travel draws Hot, not Pressed.
    pub held_arrow_hot_at_end: bool,
    pub flat_menus: bool,
    pub buttons_over_caption: bool,
    /// Whether the caption title is centred across the frame, moved left
    /// as far as it must to end before the first caption button but never
    /// left of [`CaptionTitle::text_x`]. Unset, it starts at `text_x`.
    pub centred_title: bool,
    pub page: Option<PageInks>,
    /// The UI font px the look's one-line rows are drawn for at 100% text.
    pub text_px: u32,
    pub pane_inks: crate::startpanel::search::PaneInks,
    pub drop_list: Option<DropList>,
    pub balloon: Option<BalloonLook>,
    pub notify: Option<NotifyLook>,
    pub menu: Option<MenuLook>,
    /// The Start panel's popups (Shut down options, a program's context menu, Recent Items), when
    /// they differ from [`Style::menu`].
    pub start_popup: Option<MenuLook>,
    pub selection_box: Option<SelectionBox>,
    /// How far a selected desktop label's 1 px edge darkens the highlight toward black
    /// ([`Color::toward`](crate::theme::Color::toward)); None fills the label edge to edge.
    pub desktop_label_edge: Option<u8>,
    /// A dialog's content in the window colour over its button band, which a 1 px rule of this
    /// colour tops; None keeps the dialog one face.
    pub dialog_band: Option<Color>,
    /// Dimmed text (a list row's detail) on a selected item box; None keeps `gray_text`.
    pub dimmed_on_selection: Option<Color>,
    /// A program's work area round its document (a picture editor's canvas surround), top and
    /// foot of a gradient; None fills it with the scheme's button shadow.
    pub workspace: Option<[Color; 2]>,
    pub flyout: Option<FlyoutLook>,
    pub caption_tabs: Option<CaptionTabLook>,
    /// The shell window's navigation and details panes and the view's group headings; None
    /// draws them in the scheme's colours.
    pub panes: Option<PaneLook>,
    pub(crate) tray_arrow: Option<Arc<trayarrow::TrayArrowArt>>,
    tray_arrow_paint: Option<ArrowPaint>,
    pub(crate) start_bloom: Option<Arc<startbloom::StartBloom>>,
    pub(crate) clock_face: Option<ClockPainter>,
    pub(crate) copy_flight: Option<crate::copyart::FlightPainter>,
    /// The capacity pie's colours; None draws Classic's.
    pub(crate) pie: Option<crate::pieart::Palette>,
    /// The copy dialog drawn as a page with a throughput graph instead of the flight.
    pub copy_graph: Option<crate::copyart::GraphLook>,
    /// The performance graphs and meters; None draws Classic's.
    pub(crate) perf: Option<crate::perfart::PerfLook>,
    /// The inside of a peak meter; None draws Classic's.
    pub(crate) peak: Option<crate::perfart::PeakPainter>,
    pub(crate) client_glass_edges: Option<ClientGlassEdges>,
    pub chrome_colors: Option<ColorScheme>,
    /// Drawn in a High Contrast scheme (`colors`): art painted at its size, outside the parts,
    /// recolours itself to match.
    pub(crate) high_contrast: bool,
    rescale: Option<Rescale>,
    /// The scale [`Style::at_scale`] built this style at; 1 for the style `rescale` came with.
    built_at: i32,
    rescaled: Rescaled,
    button_side: Option<ButtonSide>,
    sided: Rescaled,
    choice_side: Option<ButtonSide>,
    choices: Rescaled,
    start_pill: Option<StartPill>,
    task_marks: Option<TaskMarks>,
    bar_close: Option<SizedPaint>,
}

/// Art [`Style::warm`] found unpainted at one scale; [`Warm::paint`] paints it, on any thread.
pub struct Warm {
    style: Arc<Style>,
    scale: i32,
    parts: Vec<Part>,
    spot: bool,
    start_icon: Option<Arc<Canvas>>,
    /// The orb's blooms round `start_icon`, by state and strength.
    blooms: Vec<(State, u8)>,
    /// Caption button sides to build ([`Style::at_button_side`]).
    sides: Vec<i32>,
}

impl Warm {
    pub fn paint(&self) {
        for &part in &self.parts {
            self.style.part(part);
        }
        if self.spot {
            self.style.task_spot();
        }
        let icon = self.start_icon.as_deref();
        for &(state, strength) in &self.blooms {
            taskbar::orb_bloom(&self.style, self.scale, icon, state, strength);
        }
        for &side in &self.sides {
            self.style.at_button_side(side);
        }
    }
}

#[derive(Default)]
struct Rescaled(Mutex<Vec<(i32, Arc<Style>)>>);

impl Clone for Rescaled {
    fn clone(&self) -> Self {
        Rescaled::default()
    }
}

type Rescale = Arc<dyn Fn(i32) -> Style + Send + Sync>;

/// Paints a look's caption and ? buttons, or its check box and radio button, `side` design px
/// square at the style's scale.
type ButtonSide = Arc<dyn Fn(i32) -> Vec<(Part, PartImage)> + Send + Sync>;
/// Redraws a part's art ([`Style::with_parts_mapped`]).
pub(crate) type MapPart = Arc<dyn Fn(Part, PartImage) -> PartImage + Send + Sync>;
/// Paints the task pane's [`Part::TaskCollapseMark`] and [`Part::TaskExpandMark`] at a factor of
/// their design size, at the style's scale ([`Style::with_task_marks`]).
type TaskMarks = Arc<dyn Fn(f64) -> Vec<(Part, PartImage)> + Send + Sync>;

/// Paints a part `width` x `height` design px at the style's scale.
type SizedPaint = Arc<dyn Fn(i32, i32) -> PartImage + Send + Sync>;

/// Paints the tray arrow's frames so many design px larger than at 100% text, at the style's scale
/// ([`Style::with_tray_arrow`]).
type ArrowPaint = Arc<dyn Fn(i32) -> trayarrow::TrayArrowArt + Send + Sync>;

/// A labelled Start button drawn afresh at any size ([`Style::with_start_pill`]).
#[derive(Clone)]
struct StartPill {
    /// The room from the label's left to the button's end at 100% text, design px: it grows by
    /// the text size, so the button keeps room for any face's label.
    label: i32,
    paint: SizedPaint,
}

/// Draws a look's client glass edges ([`crate::glass::frame::client_glass_edges`]): canvas,
/// band, client height, state, scale.
pub(crate) type ClientGlassEdges = Arc<dyn Fn(&mut Canvas, Rect, i32, State, i32) + Send + Sync>;

/// Paints an analog clock at `time` (hour 0..23, minute, second), its second hand only with
/// `seconds`, `side` design px square, at scale `d`.
pub(crate) type ClockPainter =
    fn(time: (u32, u32, u32), seconds: bool, side: i32, d: i32) -> Canvas;

/// A part's art, painted the first time it is asked for; clones share it.
pub(crate) type Art = Arc<LazyLock<PartImage, Box<dyn FnOnce() -> PartImage + Send>>>;
type Ink = Arc<LazyLock<Color, Box<dyn FnOnce() -> Color + Send>>>;

/// The lit task buttons' art, painted the first time it is asked for; clones share it.
type Spot = Arc<LazyLock<TaskSpot, Box<dyn FnOnce() -> TaskSpot + Send>>>;

impl Style {
    pub fn new(
        name: &'static str,
        colors: ColorScheme,
        metrics: Metrics,
        caption_text: TextSpec,
        start_text: TextSpec,
        bar_text: Color,
        taskbar: TaskbarShape,
    ) -> Style {
        Style {
            name,
            key: 0,
            colors,
            metrics,
            caption_text,
            start_text,
            bar_text,
            taskbar,
            glass: None,
            caption_title: CaptionTitle::CENTRED,
            max_title: None,
            label_glow: None,
            panel_halo: None,
            task_glow: None,
            task_progress: None,
            task_badge: None,
            task_spot: None,
            task_nudge: true,
            greyed_field_frame: false,
            combo_edit_border: false,
            hung_veil: crate::frame::Veil::HALF_WHITE,
            parts: HashMap::new(),
            controls: ControlMetrics::CLASSIC,
            text_colors: HashMap::new(),
            group_label: GroupLabel::LINE,
            smooth_progress: false,
            track_marks: TrackMarks::LOW,
            joined_help: false,
            held_arrow_hot_at_end: false,
            flat_menus: false,
            buttons_over_caption: false,
            centred_title: false,
            page: None,
            text_px: crate::theme::FontConfig::default().size_px,
            pane_inks: crate::startpanel::search::PaneInks::LIGHT,
            drop_list: None,
            menu: None,
            start_popup: None,
            selection_box: None,
            desktop_label_edge: None,
            dialog_band: None,
            dimmed_on_selection: None,
            workspace: None,
            caption_tabs: None,
            panes: None,
            tray_arrow: None,
            tray_arrow_paint: None,
            start_bloom: None,
            clock_face: None,
            copy_flight: None,
            pie: None,
            copy_graph: None,
            perf: None,
            peak: None,
            client_glass_edges: None,
            chrome_colors: None,
            high_contrast: false,
            balloon: None,
            notify: None,
            flyout: None,
            rescale: None,
            built_at: 1,
            rescaled: Rescaled::default(),
            button_side: None,
            start_pill: None,
            task_marks: None,
            bar_close: None,
            sided: Rescaled::default(),
            choice_side: None,
            choices: Rescaled::default(),
        }
    }

    pub fn with_key(mut self, key: u64) -> Style {
        self.key = key;
        self
    }

    pub fn with_rescale(mut self, build: impl Fn(i32) -> Style + Send + Sync + 'static) -> Style {
        self.rescale = Some(Arc::new(build));
        self
    }

    /// Caption buttons (and the ? box) that `paint` draws at any side, for a caption grown with the
    /// text size ([`Style::at_button_side`]).
    pub(crate) fn with_button_side(
        mut self,
        paint: impl Fn(i32) -> Vec<(Part, PartImage)> + Send + Sync + 'static,
    ) -> Style {
        self.button_side = Some(Arc::new(paint));
        self
    }

    /// A check box and radio button that `paint` draws at any side, for boxes grown with the text
    /// size ([`Style::at_choice_side`]).
    pub(crate) fn with_choice_side(
        mut self,
        paint: impl Fn(i32) -> Vec<(Part, PartImage)> + Send + Sync + 'static,
    ) -> Style {
        self.choice_side = Some(Arc::new(paint));
        self
    }

    /// This style with its check box and radio button `side` design px square, built once per
    /// side and painted at first use; `None` when they already are or the style draws them at one
    /// size only.
    pub fn at_choice_side(&self, side: i32) -> Option<Arc<Style>> {
        let paint = self.choice_side.clone()?;
        let own = self.part(Part::CheckBox)?;
        if own.frame(State::Normal).height / own.scale == side {
            return None;
        }
        let mut kept = lock(&self.choices.0);
        if let Some((_, st)) = kept.iter().find(|(k, _)| *k == side) {
            return Some(st.clone());
        }
        let st = Arc::new(
            self.clone()
                .with_painted_group(&[Part::CheckBox, Part::Radio], move || paint(side)),
        );
        kept.push((side, st.clone()));
        Some(st)
    }

    /// A Start button that `paint` draws at any width and height, for a bar grown with the text
    /// size ([`Style::with_text_size`]); `label` is the room its label has at 100% text.
    pub(crate) fn with_start_pill(
        mut self,
        label: i32,
        paint: impl Fn(i32, i32) -> PartImage + Send + Sync + 'static,
    ) -> Style {
        self.start_pill = Some(StartPill {
            label,
            paint: Arc::new(paint),
        });
        self
    }

    /// The task pane's fold marks drawn afresh at a factor of their size: a text size that grows
    /// the icons grows them alike ([`Style::with_text_size`]).
    pub(crate) fn with_task_marks(
        mut self,
        paint: impl Fn(f64) -> Vec<(Part, PartImage)> + Send + Sync + 'static,
    ) -> Style {
        self.task_marks = Some(Arc::new(paint));
        self
    }

    /// The Explorer bar's Close box drawn afresh at the size a text size grows it to
    /// ([`Style::with_text_size`]).
    pub(crate) fn with_bar_close(
        mut self,
        paint: impl Fn(i32, i32) -> PartImage + Send + Sync + 'static,
    ) -> Style {
        self.bar_close = Some(Arc::new(paint));
        self
    }

    /// This style with its caption buttons `side` design px square, built once per side; `None`
    /// when they already are or the style draws them at one size only.
    pub fn at_button_side(&self, side: i32) -> Option<Arc<Style>> {
        let paint = self.button_side.as_ref()?;
        let close = self.part(Part::CloseButton)?;
        if close.frame(State::Normal).height / close.scale == side {
            return None;
        }
        let mut kept = lock(&self.sided.0);
        if let Some((_, st)) = kept.iter().find(|(k, _)| *k == side) {
            return Some(st.clone());
        }
        let st = Arc::new(
            paint(side)
                .into_iter()
                .fold(self.clone(), |st, (part, img)| {
                    st.with_painted(part, move || img)
                }),
        );
        kept.push((side, st.clone()));
        Some(st)
    }

    /// Whether [`Style::at_button_side`] would build `side` now: a side other than the metrics'
    /// own, not built yet. Reads no art, so the host may ask on its loop.
    fn builds_side(&self, side: i32) -> bool {
        self.button_side.is_some() && side != crate::frame::button_side(&self.metrics) && {
            let kept = lock(&self.sided.0);
            !kept.iter().any(|(k, _)| *k == side)
        }
    }

    /// This style built at scale `n`. A style already built at a scale above 1 builds again at
    /// another, as a small control grown with the text asks for ([`crate::look::Paint::small`]).
    pub fn at_scale(self: &Arc<Style>, n: i32) -> Arc<Style> {
        self.rebuilt_at(n).unwrap_or_else(|| self.clone())
    }

    /// [`Style::at_scale`] where it builds anew: None when this style already draws at `n`.
    pub fn rebuilt_at(&self, n: i32) -> Option<Arc<Style>> {
        let build = self
            .rescale
            .as_ref()
            .filter(|_| n > 1 && n != self.built_at)?;
        let mut kept = lock(&self.rescaled.0);
        if let Some((_, st)) = kept.iter().find(|(k, _)| *k == n) {
            return Some(st.clone());
        }
        let st = Arc::new(Style {
            built_at: n,
            rescale: Some(build.clone()),
            ..build(n)
        });
        kept.push((n, st.clone()));
        Some(st)
    }

    /// The art a first draw at scale `n` would paint: the parts, lit task buttons and orb blooms
    /// drawn at a scale this style keeps and not yet at `n`, the blooms round `start_icon` (the
    /// orb's logo at `n`, device px; None for the mark). None when there is nothing to paint.
    pub fn warm(self: &Arc<Style>, n: i32, start_icon: Option<Arc<Canvas>>) -> Option<Warm> {
        let at_n = self.at_scale(n);
        if Arc::ptr_eq(&at_n, self) {
            return None;
        }
        let kept: Vec<Arc<Style>> = {
            let kept = lock(&self.rescaled.0);
            kept.iter().map(|(_, st)| st.clone()).collect()
        };
        let drawn = |part: &Part| {
            let at = |st: &Style| {
                st.parts
                    .get(part)
                    .is_some_and(|a| LazyLock::get(a).is_some())
            };
            at(self) || kept.iter().any(|st| at(st))
        };
        let parts: Vec<Part> = (at_n.parts.iter())
            .filter(|(part, art)| LazyLock::get(art).is_none() && drawn(part))
            .map(|(part, _)| *part)
            .collect();
        let spot_drawn = |st: &Style| {
            st.task_spot
                .as_deref()
                .is_some_and(|s| LazyLock::get(s).is_some())
        };
        let spot = !spot_drawn(&at_n) && (spot_drawn(self) || kept.iter().any(|st| spot_drawn(st)));
        let mut blooms: Vec<(State, u8)> = Vec::new();
        for st in std::iter::once(self).chain(&kept) {
            for b in (st.start_bloom.as_ref()).map_or(Vec::new(), |b| b.states()) {
                if !blooms.contains(&b) {
                    blooms.push(b);
                }
            }
        }
        let icon = start_icon.as_deref();
        blooms.retain(|&(st, strength)| !taskbar::keeps_orb_bloom(&at_n, n, icon, st, strength));
        (!parts.is_empty() || spot || !blooms.is_empty()).then_some(Warm {
            style: at_n,
            scale: n,
            parts,
            spot,
            start_icon,
            blooms,
            sides: Vec::new(),
        })
    }

    /// The art of `parts` a first draw at scale `n` would paint: those this style draws at `n`
    /// and has not painted there yet. None when there is nothing to paint.
    pub fn warm_parts(self: &Arc<Style>, n: i32, parts: &[Part]) -> Option<Warm> {
        let at_n = self.at_scale(n);
        let parts: Vec<Part> = (parts.iter().copied())
            .filter(|part| (at_n.parts.get(part)).is_some_and(|a| LazyLock::get(a).is_none()))
            .collect();
        (!parts.is_empty()).then_some(Warm {
            style: at_n,
            scale: n,
            parts,
            spot: false,
            start_icon: None,
            blooms: Vec::new(),
            sides: Vec::new(),
        })
    }

    /// The caption buttons a first frame at scale `n` would build at `sides`
    /// ([`crate::frame::caption_button_sides`]): those this style grows and has not built there
    /// yet. None when there is nothing to build.
    pub fn warm_button_sides(self: &Arc<Style>, n: i32, sides: &[i32]) -> Option<Warm> {
        let at_n = self.at_scale(n);
        let sides: Vec<i32> = (sides.iter().copied())
            .filter(|&side| at_n.builds_side(side))
            .collect();
        (!sides.is_empty()).then_some(Warm {
            style: at_n,
            scale: n,
            parts: Vec::new(),
            spot: false,
            start_icon: None,
            blooms: Vec::new(),
            sides,
        })
    }

    /// Drops the styles [`Style::at_scale`] kept for the scales `keep` turns down.
    pub fn keep_scales(&self, keep: impl Fn(i32) -> bool) {
        let mut kept = lock(&self.rescaled.0);
        kept.retain(|(n, _)| keep(*n));
    }

    /// This style with its text at `pct` percent, which grows a layout by `text`, and the bar's
    /// lines `grow` px taller: the caption text grows, and a Start pill ([`Style::with_start_pill`]) is drawn again `grow` px taller
    /// and as much wider as its label's room grows, its label grown alike.
    pub fn with_text_size(self: &Arc<Style>, pct: u32, grow: i32, text: TextUnits) -> Arc<Style> {
        if pct == 100 {
            return self.clone();
        }
        let mut st = Style::clone(self).grown_text(pct, grow, text);
        st.rescale = self
            .rescale
            .clone()
            .map(|build| -> Rescale { Arc::new(move |n| build(n).grown_text(pct, grow, text)) });
        Arc::new(st)
    }

    fn grown_text(mut self, pct: u32, grow: i32, text: TextUnits) -> Style {
        self.caption_text = self.caption_text.with_text_size(pct);
        let icon = crate::icon::ICON_SIZE;
        let side = (crate::theme::text_px(icon as u32, pct) as i32).min(icon + grow.max(0));
        if side > icon {
            if let Some(marks) = self.task_marks.clone() {
                let g = f64::from(side) / f64::from(icon);
                self = self.with_painted_group(
                    &[Part::TaskCollapseMark, Part::TaskExpandMark],
                    move || marks(g),
                );
            }
            if let (Some(art), Some(paint)) = (&mut self.tray_arrow, &self.tray_arrow_paint) {
                *art = Arc::new(paint(side - icon));
            }
        }
        if let Some(paint) = self.bar_close.clone() {
            let bar = self.controls.grown(text).bar;
            self = self.with_painted(Part::ExplorerBarClose, move || {
                paint(bar.close_w, bar.close_h)
            });
        }
        let Some(pill) = self.start_pill.clone() else {
            return self;
        };
        self.start_text = self.start_text.with_text_size(pct);
        let label = (pill.label * pct as i32 + 50) / 100;
        let w = self.metrics.start_button_width + label - pill.label;
        let h = self.taskbar.start.height + grow;
        self.metrics.start_button_width = w;
        self.with_painted(Part::StartButton, move || (pill.paint)(w, h))
    }

    pub fn with_glass(mut self, g: GlassSpec) -> Style {
        self.glass = Some(g);
        self
    }

    pub fn with_caption_title(mut self, t: CaptionTitle) -> Style {
        self.caption_title = t;
        self
    }

    pub fn with_max_title_from(mut self, t: Option<([Color; 2], Option<TitleGlow>)>) -> Style {
        self.max_title = t;
        self
    }

    pub fn with_text_px(mut self, px: u32) -> Style {
        self.text_px = px;
        self
    }

    pub fn with_label_glow(mut self, g: TitleGlow) -> Style {
        self.label_glow = Some(g);
        self
    }

    pub fn with_panel_halo(mut self, g: TitleGlow) -> Style {
        self.panel_halo = Some(g);
        self
    }

    pub(crate) fn with_task_progress(mut self, paint: crate::taskbar::ProgressPainter) -> Style {
        self.task_progress = Some(paint);
        self
    }

    pub(crate) fn with_task_badge(mut self, paint: crate::taskbar::BadgePainter) -> Style {
        self.task_badge = Some(paint);
        self
    }

    pub fn with_task_glow(mut self, g: Option<TaskGlow>) -> Style {
        self.task_glow = g;
        self
    }

    pub fn with_task_spot(mut self, t: Option<TaskSpot>) -> Style {
        self.task_spot = None;
        match t {
            Some(t) => self.with_painted_task_spot(move || t),
            None => self,
        }
    }

    /// The lit task buttons drawn by `paint`, which runs the first time they are asked for.
    pub fn with_painted_task_spot(
        mut self,
        paint: impl FnOnce() -> TaskSpot + Send + 'static,
    ) -> Style {
        self.task_spot = Some(Arc::new(LazyLock::new(Box::new(paint))));
        self
    }

    pub fn task_spot(&self) -> Option<&TaskSpot> {
        self.task_spot.as_deref().map(LazyLock::force)
    }

    pub fn without_task_nudge(mut self) -> Style {
        self.task_nudge = false;
        self
    }

    pub fn with_greyed_field_frame(mut self) -> Style {
        self.greyed_field_frame = true;
        self
    }

    pub fn with_combo_edit_border(mut self) -> Style {
        self.combo_edit_border = true;
        self
    }

    pub fn with_smooth_progress(mut self) -> Style {
        self.smooth_progress = true;
        self
    }

    pub fn with_track_marks(mut self, m: TrackMarks) -> Style {
        self.track_marks = m;
        self
    }

    pub fn with_pane_inks(mut self, inks: crate::startpanel::search::PaneInks) -> Style {
        self.pane_inks = inks;
        self
    }

    pub fn with_page(mut self, inks: PageInks) -> Style {
        self.page = Some(inks);
        self
    }

    pub fn with_drop_list(mut self, d: DropList) -> Style {
        self.drop_list = Some(d);
        self
    }

    pub fn with_menu(mut self, m: MenuLook) -> Style {
        self.menu = Some(m);
        self
    }

    pub fn with_start_popup(mut self, m: MenuLook) -> Style {
        self.start_popup = Some(m);
        self
    }

    pub fn with_caption_tabs(mut self, t: CaptionTabLook) -> Style {
        self.caption_tabs = Some(t);
        self
    }

    pub fn with_panes(mut self, p: PaneLook) -> Style {
        self.panes = Some(p);
        self
    }

    /// The round tray arrow, drawn afresh as much larger as a text size grows the tray icons
    /// ([`Style::with_text_size`]).
    pub(crate) fn with_tray_arrow(
        mut self,
        paint: impl Fn(i32) -> trayarrow::TrayArrowArt + Send + Sync + 'static,
    ) -> Style {
        self.tray_arrow = Some(Arc::new(paint(0)));
        self.tray_arrow_paint = Some(Arc::new(paint));
        self
    }

    pub(crate) fn with_client_glass_edges(mut self, paint: ClientGlassEdges) -> Style {
        self.client_glass_edges = Some(paint);
        self
    }

    pub(crate) fn with_clock_face(mut self, paint: ClockPainter) -> Style {
        self.clock_face = Some(paint);
        self
    }

    pub(crate) fn with_copy_flight(mut self, paint: crate::copyart::FlightPainter) -> Style {
        self.copy_flight = Some(paint);
        self
    }

    pub(crate) fn with_pie(mut self, pal: crate::pieart::Palette) -> Style {
        self.pie = Some(pal);
        self
    }

    pub(crate) fn with_perf(mut self, look: crate::perfart::PerfLook) -> Style {
        self.perf = Some(look);
        self
    }

    pub(crate) fn with_peak(mut self, paint: crate::perfart::PeakPainter) -> Style {
        self.peak = Some(paint);
        self
    }

    pub(crate) fn with_copy_graph(mut self, look: crate::copyart::GraphLook) -> Style {
        self.copy_graph = Some(look);
        self
    }

    pub(crate) fn with_start_bloom(mut self, paint: startbloom::BloomPainter) -> Style {
        self.start_bloom = Some(Arc::new(startbloom::StartBloom::new(paint)));
        self
    }

    pub fn with_selection_box(mut self, b: SelectionBox) -> Style {
        self.selection_box = Some(b);
        self
    }

    pub fn with_dimmed_on_selection(mut self, ink: Color) -> Style {
        self.dimmed_on_selection = Some(ink);
        self
    }

    pub fn with_dialog_band(mut self, rule: Color) -> Style {
        self.dialog_band = Some(rule);
        self
    }

    pub fn with_workspace(mut self, inks: [Color; 2]) -> Style {
        self.workspace = Some(inks);
        self
    }

    pub fn with_desktop_label_edge(mut self, darken: u8) -> Style {
        self.desktop_label_edge = Some(darken);
        self
    }

    pub fn with_balloon(mut self, b: BalloonLook) -> Style {
        self.balloon = Some(b);
        self
    }

    pub fn with_notify(mut self, n: NotifyLook) -> Style {
        self.notify = Some(n);
        self
    }

    pub fn with_flyout(mut self, f: FlyoutLook) -> Style {
        self.flyout = Some(f);
        self
    }

    pub fn with_joined_help(mut self) -> Style {
        self.joined_help = true;
        self
    }

    pub fn with_held_arrow_hot_at_end(mut self) -> Style {
        self.held_arrow_hot_at_end = true;
        self
    }

    pub fn with_chrome_colors(mut self, cs: ColorScheme) -> Style {
        self.chrome_colors = Some(cs);
        self
    }

    pub fn with_flat_menus(mut self) -> Style {
        self.flat_menus = true;
        self
    }

    pub fn with_hung_veil(mut self, veil: crate::frame::Veil) -> Style {
        self.hung_veil = veil;
        self
    }

    pub fn with_part(self, part: Part, img: PartImage) -> Style {
        self.with_painted(part, move || img)
    }

    /// `part` drawn by `paint`, which runs the first time the part is asked for:
    /// a program draws only a few of the parts its style holds.
    pub fn with_painted(
        mut self,
        part: Part,
        paint: impl FnOnce() -> PartImage + Send + 'static,
    ) -> Style {
        self.parts
            .insert(part, Arc::new(LazyLock::new(Box::new(paint))));
        self
    }

    /// `parts` drawn together by `paint`, which runs the first time any of them is
    /// asked for and must yield each of them.
    pub fn with_painted_group(
        self,
        parts: &[Part],
        paint: impl FnOnce() -> Vec<(Part, PartImage)> + Send + 'static,
    ) -> Style {
        let group = Arc::new(LazyLock::new(move || {
            Mutex::new(paint().into_iter().collect::<HashMap<_, _>>())
        }));
        parts.iter().fold(self, |st, &part| {
            let group = group.clone();
            st.with_painted(part, move || {
                let mut painted = lock(&group);
                painted
                    .remove(&part)
                    .unwrap_or_else(|| panic!("the group's painter yields no {part:?}"))
            })
        })
    }

    /// Every part's art, and the art the style paints afresh at a size (caption buttons, check
    /// boxes, the Start pill, fold marks), passed through `f` as it is painted.
    pub(crate) fn with_parts_mapped(mut self, f: MapPart) -> Style {
        for (part, art) in std::mem::take(&mut self.parts) {
            let f = f.clone();
            self = self.with_painted(part, move || f(part, LazyLock::force(&art).clone()));
        }
        let each = |paint: ButtonSide| -> ButtonSide {
            let f = f.clone();
            Arc::new(move |side| {
                (paint(side).into_iter())
                    .map(|(part, img)| (part, f(part, img)))
                    .collect()
            })
        };
        self.button_side = self.button_side.take().map(each);
        self.choice_side = self.choice_side.take().map(each);
        if let Some(pill) = self.start_pill.take() {
            let (f, paint) = (f.clone(), pill.paint);
            self.start_pill = Some(StartPill {
                label: pill.label,
                paint: Arc::new(move |w, h| f(Part::StartButton, paint(w, h))),
            });
        }
        if let Some(marks) = self.task_marks.take() {
            self.task_marks = Some(Arc::new(move |k| {
                (marks(k).into_iter())
                    .map(|(part, img)| (part, f(part, img)))
                    .collect()
            }));
        }
        self
    }

    pub fn without_part(mut self, part: Part) -> Style {
        self.parts.remove(&part);
        self
    }

    pub fn part(&self, part: Part) -> Option<&PartImage> {
        self.parts.get(&part).map(|art| LazyLock::force(art))
    }

    /// `part`'s art itself, which a cache of pictures drawn from it holds as their key.
    pub(crate) fn part_art(&self, part: Part) -> Option<Art> {
        self.parts.get(&part).cloned()
    }

    /// Every part this style draws, in no particular order.
    pub fn part_keys(&self) -> impl Iterator<Item = Part> + '_ {
        self.parts.keys().copied()
    }

    /// A drawer painting several parts asks for all of them, so a style short
    /// of one falls back whole.
    pub fn has_parts(&self, parts: &[Part]) -> bool {
        parts.iter().all(|p| self.parts.contains_key(p))
    }

    pub fn with_controls(mut self, cm: ControlMetrics) -> Style {
        self.controls = cm;
        self
    }

    pub fn with_group_label(mut self, g: GroupLabel) -> Style {
        self.group_label = g;
        self
    }

    pub fn with_text_color(self, part: Part, state: State, c: Color) -> Style {
        self.with_picked_text_color(part, state, move || c)
    }

    /// The text colour for `part` in `state`, picked by `pick` the first time it is asked for.
    pub fn with_picked_text_color(
        mut self,
        part: Part,
        state: State,
        pick: impl FnOnce() -> Color + Send + 'static,
    ) -> Style {
        self.text_colors
            .insert((part, state), Arc::new(LazyLock::new(Box::new(pick))));
        self
    }

    /// [`Style::with_text_color`] for each (part, state, colour).
    pub fn with_text_colors(self, inks: Vec<(Part, State, Color)>) -> Style {
        inks.into_iter().fold(self, |st, (part, state, c)| {
            st.with_text_color(part, state, c)
        })
    }

    /// Every part and state this style gives a text colour of its own.
    pub(crate) fn text_color_keys(&self) -> Vec<(Part, State)> {
        self.text_colors.keys().copied().collect()
    }

    pub fn text_color(&self, part: Part, state: State) -> Option<Color> {
        self.text_colors
            .get(&(part, state))
            .map(|c| *LazyLock::force(c))
    }

    pub fn draw_check(
        &self,
        c: &mut Canvas,
        r: Rect,
        part: Part,
        check: Check,
        state: State,
        s: i32,
    ) {
        let Some(p) = self.part(part) else { return };
        p.blit(c, p.check_frame(check, state), r, s);
    }

    /// `s` is device pixels per design pixel in `r`: a program on a scaled
    /// canvas passes 1, the compositor on a scale-1 canvas the output's scale.
    pub fn draw(&self, c: &mut Canvas, r: Rect, part: Part, state: State, s: i32) {
        self.draw_nth(c, r, part, state, 0, s);
    }

    pub fn draw_nth(&self, c: &mut Canvas, r: Rect, part: Part, state: State, n: usize, s: i32) {
        let Some(p) = self.part(part) else { return };
        p.blit(c, p.frame_nth(state, n), r, s);
    }

    /// [`Style::draw`] for a control that grew with the text (`grown`) or not: only a grown one
    /// repeats a [`PartImage::two_bands`] part's two bands, else its one sizing band stretches.
    pub fn draw_grown(
        &self,
        c: &mut Canvas,
        r: Rect,
        part: Part,
        state: State,
        s: i32,
        grown: bool,
    ) {
        let Some(p) = self.part(part) else { return };
        p.blit_bands(c, p.frame(state), r, s, grown);
    }

    pub fn draw_mixed(
        &self,
        c: &mut Canvas,
        r: Rect,
        part: Part,
        rest: (State, usize),
        lit: &[(State, usize, f32)],
        s: i32,
    ) {
        let on: Vec<(State, usize, f32)> = lit.iter().copied().filter(|l| l.2 > 0.0).collect();
        match on[..] {
            [] => return self.draw_nth(c, r, part, rest.0, rest.1, s),
            [(st, n, l)] if l >= 1.0 => return self.draw_nth(c, r, part, st, n, s),
            _ => {}
        }
        let local = Rect::new(0, 0, r.width, r.height);
        let under = c.copy_rect(r);
        let frame = |st: State, n: usize| {
            let mut f = under.clone();
            self.draw_nth(&mut f, local, part, st, n, s);
            f
        };
        let mut mixed = frame(rest.0, rest.1);
        let lits: Vec<(Canvas, f32)> = on.iter().map(|&(st, n, l)| (frame(st, n), l)).collect();
        let lits: Vec<(&Canvas, f32)> = lits.iter().map(|(f, l)| (f, *l)).collect();
        mixed.mix_all(&lits, local);
        c.clear_rect(r);
        c.blit_over(r.x, r.y, &mixed);
    }

    pub fn draw_page(&self, c: &mut Canvas, page: Rect, s: i32) -> bool {
        if self.part(Part::TabPane).is_none() {
            return false;
        }
        self.draw(c, page, Part::TabPane, State::Normal, s);
        true
    }

    pub fn content_rect(&self, part: Part, r: Rect, s: i32) -> Rect {
        let m = self
            .part(part)
            .map_or(Insets::ZERO, |p| p.content)
            .scaled(s);
        Rect::new(
            r.x + m.left,
            r.y + m.top,
            (r.width - m.left - m.right).max(0),
            (r.height - m.top - m.bottom).max(0),
        )
    }

    pub fn opaque_at(&self, part: Part, state: State, r: Rect, s: i32, x: i32, y: i32) -> bool {
        let Some(p) = self.part(part) else {
            return false;
        };
        let s = s.max(1);
        let k = p.per_atlas(s);
        p.nines(p.frame(state), r, s, true)
            .into_iter()
            .flatten()
            .find_map(|(from, to, m)| nine_source(from, to, m, p.fill, p.border_only, k, x, y))
            .is_some_and(|(sx, sy)| p.atlas.get(sx, sy) >> 24 != 0)
    }
}

impl std::fmt::Debug for Style {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Style")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
