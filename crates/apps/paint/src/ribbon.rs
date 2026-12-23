//! The ribbon a look with ribbon art shows in place of the menu bar, the tool box and the colour
//! box. Its commands are Paint's own: a menu row's command runs that row, greyed and ticked as the
//! row is; a tool's picks the tool; Size and Fill list the tool box's options for the current
//! tool; Color 1 and Color 2 pick which colour a swatch sets.

use super::*;
use crate::doc::TOOLS;
use crate::menu::{row, title};
use crate::view::{self, Options, options_of};
use reprisekit::art::cmdglyph::{self, CmdGlyph};
use reprisekit::controls::menu::{MenuCtx, MenuItem};
use reprisekit::controls::ribbon::{self, Action, Command, Group, Icon, Kind, Ribbon, Size, Tab};
use reprisekit::style::Part;
use reprisekit::text::split_mnemonic;

/// Command ids: a menu row's is `ROW + title * 100 + row`, a tool's `TOOL` + its place in
/// [`TOOLS`]; the rest are the ribbon's own.
const ROW: u32 = 1000;
const TOOL: u32 = 2000;
const COLOR_1: u32 = 3001;
const COLOR_2: u32 = 3002;
const WELLS: u32 = 3003;
const SIZE: u32 = 3004;
const SHAPE_FILL: u32 = 3005;
const SELECT: u32 = 3006;
const EFFECTS: u32 = 3007;

const WELL_COLS: usize = 10;

/// The Effects menu's rows, Image menu rows each.
const EFFECT_ROWS: [usize; 7] = [
    row::INVERT,
    row::GRAYSCALE,
    row::SEPIA,
    row::BRIGHTNESS,
    row::BLUR,
    row::SHARPEN,
    row::HUE,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectRow {
    Rect,
    Free,
    All,
    Clear,
    Transparent,
}

const SELECT_ROWS: [Option<SelectRow>; 7] = [
    Some(SelectRow::Rect),
    Some(SelectRow::Free),
    None,
    Some(SelectRow::All),
    Some(SelectRow::Clear),
    None,
    Some(SelectRow::Transparent),
];

/// The theme icons the ribbon shows: its key, the names tried in turn, and its size.
const THEMED: [(&str, &[&str], i32); 11] = [
    ("save", &["document-save"], 16),
    ("undo", &["edit-undo"], 16),
    ("redo", &["edit-redo"], 16),
    ("crop", &["transform-crop", "image-crop"], 16),
    ("resize", &["transform-scale", "zoom-fit-best"], 16),
    ("rotate", &["object-rotate-right"], 16),
    ("zoom-in", &["zoom-in"], 32),
    ("zoom-out", &["zoom-out"], 32),
    ("actual", &["zoom-original"], 32),
    ("fit", &["zoom-fit-best"], 32),
    ("colors", &["preferences-desktop-color", "color-select"], 32),
];

fn row_id(t: usize, r: usize) -> u32 {
    ROW + (t * 100 + r) as u32
}

/// Whether `theme`'s look draws the ribbon.
pub(crate) fn shown(theme: &Theme) -> bool {
    (theme.look.style()).is_some_and(|st| st.has_parts(&[Part::RibbonBar]))
}

/// What [`Paint::sync_ribbon`] last built the ribbon from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RibbonInputs {
    scale: i32,
    icons: usize,
    tool: Tool,
    opts: crate::doc::Options,
    magnify: i32,
    colors: (u32, u32, bool),
    wells: Vec<reprisekit::theme::Color>,
    rows: Vec<(bool, bool)>,
    /// The File menu's recent files, whose rows the app menu copies.
    recent: Vec<std::path::PathBuf>,
}

fn plain(label: &str) -> String {
    split_mnemonic(label).0
}

/// The ribbon's pictures: the theme icons at the icon cache's scale, asked for again while
/// missing, and the clipboard glyphs at the scale last drawn.
#[derive(Default)]
pub(crate) struct Icons {
    scale: i32,
    got: Vec<Option<Canvas>>,
    clip: Option<(i32, Vec<Canvas>)>,
}

const CLIP: [(CmdGlyph, i32); 3] = [
    (CmdGlyph::Paste, 32),
    (CmdGlyph::Cut, 16),
    (CmdGlyph::Copy, 16),
];

impl Icons {
    pub(crate) fn load(&mut self, icons: &mut reprisekit::icontheme::IconCache) {
        let scale = icons.scale();
        if self.scale != scale || self.got.len() != THEMED.len() {
            self.scale = scale;
            self.got = vec![None; THEMED.len()];
        }
        for (slot, (_, names, px)) in self.got.iter_mut().zip(THEMED) {
            if slot.is_none() {
                *slot = (icons.rank(names).into_iter()).find_map(|n| icons.get(n, px));
            }
        }
    }

    fn clips(&mut self, s: i32) -> Vec<Canvas> {
        if self.clip.as_ref().is_none_or(|(at, _)| *at != s) {
            let drawn = (CLIP.iter()).map(|&(g, px)| cmdglyph::canvas(g, px, s));
            self.clip = Some((s, drawn.collect()));
        }
        self.clip
            .as_ref()
            .map(|(_, c)| c.clone())
            .unwrap_or_default()
    }

    fn loaded(&self) -> usize {
        self.got.iter().filter(|g| g.is_some()).count()
    }

    fn get(&self, key: &str) -> Option<Canvas> {
        let i = THEMED.iter().position(|(k, ..)| *k == key)?;
        self.got.get(i).cloned().flatten()
    }
}

impl Paint {
    fn live(&self, t: usize, r: usize) -> bool {
        matches!(self.bar.menus[t][r], MenuItem::Entry { enabled: true, .. })
    }

    fn ticked(&self, t: usize, r: usize) -> bool {
        matches!(self.bar.menus[t][r], MenuItem::Entry { checked: true, .. })
    }

    /// Menu row (`t`, `r`)'s command, greyed as the row is.
    fn row_cmd(&self, t: usize, r: usize, label: String, kind: Kind, tip: String) -> Command {
        Command::new(row_id(t, r), label, kind)
            .enabled(self.live(t, r))
            .tip(tip)
    }

    /// A themed icon's command: large with its picture, or small and bare of it when the theme
    /// has none.
    fn themed(&self, cmd: Command, key: &str) -> Command {
        match self.ribbon_icons.get(key) {
            Some(pic) => cmd.icon(Icon::Picture(pic)),
            None => cmd.size(Size::Small),
        }
    }

    fn tool_cmd(&self, t: Tool, glyphs: &[Canvas], tip: String) -> Command {
        let i = TOOLS.iter().position(|&x| x == t).unwrap_or(0);
        Command::new(
            TOOL + i as u32,
            view::tool_name(t),
            Kind::Toggle(self.tool == t),
        )
        .size(Size::Bare)
        .icon(Icon::Mask(glyphs[i].clone()))
        .tip(tip)
    }

    /// The current tool's option names for the Size or Fill menu, the picked one checked.
    fn option_rows(&self, ctx: &Ctx, which: fn(&Options) -> bool) -> Vec<MenuItem> {
        if !which(&options_of(self.tool)) {
            return Vec::new();
        }
        let (choices, picked, _) = self.choices(1, ctx);
        (choices.into_iter().enumerate())
            .map(|(i, c)| {
                MenuItem::entry(c.name)
                    .radio(true)
                    .checked(picked == Some(i))
                    .keyless(true)
            })
            .collect()
    }

    fn app_menu(&self) -> (Vec<MenuItem>, Vec<Option<(usize, usize)>>) {
        let file = &self.bar.menus[title::FILE];
        let mut rows: Vec<Option<(usize, usize)>> = (0..self.menu_files.exit_row())
            .map(|r| matches!(file[r], MenuItem::Entry { .. }).then_some((title::FILE, r)))
            .collect();
        rows.extend([
            Some((title::IMAGE, row::ATTRIBUTES)),
            Some((title::HELP, row::ABOUT)),
            None,
            Some((title::FILE, self.menu_files.exit_row())),
        ]);
        let items = (rows.iter())
            .map(|at| at.map_or(MenuItem::Separator, |(t, r)| self.bar.menus[t][r].clone()))
            .collect();
        (items, rows)
    }

    /// What the ribbon's commands are built from, at scale `s`.
    fn ribbon_inputs(&self, s: i32) -> RibbonInputs {
        RibbonInputs {
            scale: s,
            icons: self.ribbon_icons.loaded(),
            tool: self.tool,
            opts: self.doc.opts,
            magnify: self.magnify,
            colors: (self.doc.primary, self.doc.secondary, self.slot2),
            wells: self.wells.clone(),
            rows: (self.bar.menus.iter().flat_map(|t| t.items()))
                .map(|m| match m {
                    MenuItem::Entry {
                        enabled, checked, ..
                    } => (*enabled, *checked),
                    _ => (false, false),
                })
                .collect(),
            recent: self.menu_files.files().to_vec(),
        }
    }

    /// The ribbon's commands as Paint now stands, at scale `s` or the last drawn one; rebuilt
    /// only when what they show changed.
    pub(crate) fn sync_ribbon(&mut self, ctx: &Ctx, s: Option<i32>) {
        let s = s
            .or(self.ribbon_seen.as_ref().map(|k| k.scale))
            .unwrap_or(1)
            .max(1);
        let inputs = self.ribbon_inputs(s);
        if self.ribbon_seen.as_ref() == Some(&inputs) {
            return;
        }
        self.ribbon_seen = Some(inputs);
        self.build_ribbon(ctx, s);
    }

    fn build_ribbon(&mut self, ctx: &Ctx, s: i32) {
        let glyphs = self.glyphs.tools(s);
        let clips = self.ribbon_icons.clips(s);
        let dev = |g: CmdGlyph| {
            let i = CLIP.iter().position(|(x, _)| *x == g).unwrap_or(0);
            Icon::Picture(clips[i].clone())
        };
        let tool = |t, tip| self.tool_cmd(t, &glyphs, tip);
        let quick = vec![
            self.row_cmd(
                title::FILE,
                row::SAVE,
                tr!("ribbon-save"),
                Kind::Button,
                tr!("tip-save"),
            ),
            self.row_cmd(
                title::EDIT,
                row::UNDO,
                tr!("ribbon-undo"),
                Kind::Button,
                tr!("tip-undo"),
            ),
            self.row_cmd(
                title::EDIT,
                row::REDO,
                tr!("ribbon-redo"),
                Kind::Button,
                tr!("tip-redo"),
            ),
        ]
        .into_iter()
        .zip(["save", "undo", "redo"])
        .map(|(c, key)| match self.ribbon_icons.get(key) {
            Some(pic) => c.icon(Icon::Picture(pic)),
            None => c,
        })
        .collect();
        let paste_from = vec![self.bar.menus[title::EDIT][row::PASTE_FROM].clone()];
        let copy_to = vec![self.bar.menus[title::EDIT][row::COPY_TO].clone()];
        let clipboard = vec![
            Command::new(
                row_id(title::EDIT, row::PASTE),
                plain(&tr!("menu-paste")),
                Kind::Split(paste_from),
            )
            .size(Size::Large)
            .icon(dev(CmdGlyph::Paste))
            .main_enabled(self.live(title::EDIT, row::PASTE))
            .tip(tr!("tip-paste")),
            self.row_cmd(
                title::EDIT,
                row::CUT,
                plain(&tr!("menu-cut")),
                Kind::Button,
                tr!("tip-cut"),
            )
            .icon(dev(CmdGlyph::Cut)),
            self.row_cmd(
                title::EDIT,
                row::COPY,
                plain(&tr!("menu-copy")),
                Kind::Split(copy_to),
                tr!("tip-copy"),
            )
            .icon(dev(CmdGlyph::Copy)),
        ];
        let select_rows = SELECT_ROWS
            .iter()
            .map(|r| match r {
                None => MenuItem::Separator,
                Some(SelectRow::Rect) => MenuItem::entry(view::tool_name(Tool::Select))
                    .radio(true)
                    .checked(self.tool == Tool::Select),
                Some(SelectRow::Free) => MenuItem::entry(view::tool_name(Tool::FreeSelect))
                    .radio(true)
                    .checked(self.tool == Tool::FreeSelect),
                Some(SelectRow::All) => self.bar.menus[title::EDIT][row::SELECT_ALL].clone(),
                Some(SelectRow::Clear) => self.bar.menus[title::EDIT][row::CLEAR_SELECTION].clone(),
                Some(SelectRow::Transparent) => {
                    MenuItem::entry(tr!("ribbon-transparent")).checked(!self.doc.opts.opaque)
                }
            })
            .collect();
        let select_at = TOOLS.iter().position(|&t| t == Tool::Select).unwrap_or(0);
        let effects = (EFFECT_ROWS.iter())
            .map(|&r| self.bar.menus[title::IMAGE][r].clone())
            .collect();
        let image = vec![
            Command::new(SELECT, tr!("ribbon-select"), Kind::Menu(select_rows))
                .icon(Icon::Mask(glyphs[select_at].clone()))
                .latched(self.tool.selects())
                .tip(tr!("tip-select")),
            self.row_cmd(
                title::IMAGE,
                row::CROP,
                tr!("ribbon-crop"),
                Kind::Button,
                tr!("tip-crop"),
            ),
            self.row_cmd(
                title::IMAGE,
                row::STRETCH,
                tr!("ribbon-resize"),
                Kind::Button,
                tr!("tip-resize"),
            ),
            self.row_cmd(
                title::IMAGE,
                row::FLIP,
                tr!("ribbon-rotate"),
                Kind::Button,
                tr!("tip-rotate"),
            ),
            Command::new(EFFECTS, tr!("ribbon-effects"), Kind::Menu(effects))
                .tip(tr!("tip-effects")),
            self.row_cmd(
                title::IMAGE,
                row::CLEAR_IMAGE,
                tr!("ribbon-clear"),
                Kind::Button,
                tr!("tip-clear"),
            ),
        ]
        .into_iter()
        .zip([
            None,
            Some("crop"),
            Some("resize"),
            Some("rotate"),
            None,
            None,
        ])
        .map(
            |(c, key)| match key.and_then(|k| self.ribbon_icons.get(k)) {
                Some(pic) => c.icon(Icon::Picture(pic)),
                None => c,
            },
        )
        .collect();
        let tools = vec![
            tool(Tool::Pencil, tr!("tip-pencil")),
            tool(Tool::Fill, tr!("tip-fill")),
            tool(Tool::Text, tr!("tip-text")),
            tool(Tool::Eraser, tr!("tip-eraser")),
            tool(Tool::Picker, tr!("tip-picker")),
            tool(Tool::Magnifier, tr!("tip-magnifier")),
        ];
        let brushes = vec![
            tool(Tool::Brush, tr!("tip-brush")),
            tool(Tool::Airbrush, tr!("tip-airbrush")),
        ];
        let fills = self.option_rows(ctx, |o| matches!(o, Options::Fills));
        let mut shapes = vec![
            tool(Tool::Line, tr!("tip-line")),
            tool(Tool::Curve, tr!("tip-curve")),
            tool(Tool::Rect, tr!("tip-rect")),
            tool(Tool::Polygon, tr!("tip-polygon")),
            tool(Tool::Ellipse, tr!("tip-ellipse")),
            tool(Tool::RoundRect, tr!("tip-round-rect")),
        ];
        let live = !fills.is_empty();
        shapes.push(
            Command::new(SHAPE_FILL, tr!("ribbon-shape-fill"), Kind::Menu(fills))
                .enabled(live)
                .tip(tr!("tip-shape-fill")),
        );
        let sizes = self.option_rows(ctx, |o| {
            matches!(
                o,
                Options::Eraser | Options::Zoom | Options::Tips | Options::Spray | Options::Widths
            )
        });
        let live = !sizes.is_empty();
        let size = vec![
            Command::new(SIZE, tr!("ribbon-size"), Kind::Menu(sizes))
                .enabled(live)
                .tip(tr!("tip-size")),
        ];
        let pal = self.palette(ctx);
        let colors = vec![
            Command::new(COLOR_1, tr!("ribbon-color-1"), Kind::Toggle(!self.slot2))
                .size(Size::Large)
                .icon(Icon::Swatch(pal.primary))
                .tip(tr!("tip-color-1")),
            Command::new(COLOR_2, tr!("ribbon-color-2"), Kind::Toggle(self.slot2))
                .size(Size::Large)
                .icon(Icon::Swatch(pal.secondary))
                .tip(tr!("tip-color-2")),
            Command::new(
                WELLS,
                tr!("ribbon-colors"),
                Kind::Swatches {
                    colors: pal.swatches.clone(),
                    cols: WELL_COLS,
                },
            ),
            self.themed(
                self.row_cmd(
                    title::COLORS,
                    row::EDIT_COLORS,
                    tr!("ribbon-edit-colors"),
                    Kind::Button,
                    tr!("tip-edit-colors"),
                )
                .size(Size::Large),
                "colors",
            ),
        ];
        let group = |label: String, tip: String, icon: Icon, commands: Vec<Command>| Group {
            label,
            icon,
            tip,
            commands,
        };
        let mask = |t: Tool| {
            let i = TOOLS.iter().position(|&x| x == t).unwrap_or(0);
            Icon::Mask(glyphs[i].clone())
        };
        let home = Tab {
            label: tr!("ribbon-home"),
            tip: tr!("tip-home"),
            groups: vec![
                group(
                    tr!("ribbon-clipboard"),
                    tr!("tip-group-clipboard"),
                    dev(CmdGlyph::Paste),
                    clipboard,
                ),
                group(
                    tr!("ribbon-image"),
                    tr!("tip-group-image"),
                    mask(Tool::Select),
                    image,
                ),
                group(
                    tr!("ribbon-tools"),
                    tr!("tip-group-tools"),
                    mask(Tool::Pencil),
                    tools,
                ),
                group(
                    tr!("ribbon-brushes"),
                    tr!("tip-group-brushes"),
                    mask(Tool::Brush),
                    brushes,
                ),
                group(
                    tr!("ribbon-shapes"),
                    tr!("tip-group-shapes"),
                    mask(Tool::Rect),
                    shapes,
                ),
                group(
                    tr!("ribbon-size"),
                    tr!("tip-group-size"),
                    mask(Tool::Line),
                    size,
                ),
                group(
                    tr!("ribbon-colors"),
                    tr!("tip-group-colors"),
                    Icon::Swatch(pal.primary),
                    colors,
                ),
            ],
        };
        let zoom = vec![
            self.row_cmd(
                title::VIEW,
                row::ZOOM_IN,
                tr!("ribbon-zoom-in"),
                Kind::Button,
                tr!("tip-zoom-in"),
            ),
            self.row_cmd(
                title::VIEW,
                row::ZOOM_OUT,
                tr!("ribbon-zoom-out"),
                Kind::Button,
                tr!("tip-zoom-out"),
            ),
            self.row_cmd(
                title::VIEW,
                row::ACTUAL_SIZE,
                tr!("ribbon-actual-size"),
                Kind::Button,
                tr!("tip-actual-size"),
            ),
            self.row_cmd(
                title::VIEW,
                row::FIT,
                tr!("ribbon-fit"),
                Kind::Button,
                tr!("tip-fit"),
            ),
        ]
        .into_iter()
        .zip(["zoom-in", "zoom-out", "actual", "fit"])
        .map(|(c, key)| self.themed(c.size(Size::Large), key))
        .collect();
        let check = |t: usize, r: usize, label: String, tip: String| {
            self.row_cmd(t, r, label, Kind::Check(self.ticked(t, r)), tip)
        };
        let show = vec![
            check(
                title::VIEW,
                row::STATUS_BAR,
                tr!("ribbon-status-bar"),
                tr!("tip-status-bar"),
            ),
            check(
                title::VIEW,
                row::GRID,
                tr!("ribbon-gridlines"),
                tr!("tip-gridlines"),
            ),
            check(
                title::VIEW,
                row::TEXT_TOOLBAR,
                tr!("ribbon-text-toolbar"),
                tr!("tip-text-toolbar"),
            ),
        ];
        let view_tab = Tab {
            label: tr!("ribbon-view"),
            tip: tr!("tip-view"),
            groups: vec![
                group(
                    tr!("ribbon-zoom"),
                    tr!("tip-group-zoom"),
                    mask(Tool::Magnifier),
                    zoom,
                ),
                group(
                    tr!("ribbon-show-hide"),
                    tr!("tip-group-show-hide"),
                    mask(Tool::Select),
                    show,
                ),
            ],
        };
        let (app, _) = self.app_menu();
        self.ribbon.app_label = tr!("ribbon-app");
        self.ribbon.app_tip = tr!("tip-app");
        self.ribbon.refresh(quick, vec![home, view_tab], app);
    }

    pub(crate) fn ribbon_layout(&self, r: Rect, ctx: &Ctx) -> ribbon::Layout {
        let cm = ctx.theme.controls();
        ribbon::layout(&self.ribbon, r, &ctx.text, ctx.theme.fonts.size_px, &cm)
    }

    pub(crate) fn ribbon_act(&mut self, a: Action, ctx: &Ctx) -> Reply {
        match a {
            Action::None => Reply::none(),
            Action::Redraw => Reply::redraw(),
            Action::Relaid => {
                self.hold_scroll(ctx);
                Reply::redraw()
            }
            Action::Run(id) => self.ribbon_run(id, ctx),
            Action::Pick(id, r) => self.ribbon_pick(id, r, ctx),
            Action::App(r) => match self.app_menu().1.get(r).copied().flatten() {
                Some((t, r)) => self.command(t, r, ctx),
                None => Reply::redraw(),
            },
            Action::Swatch {
                index, secondary, ..
            } => {
                let Some(c) = self.wells.get(index).map(|c| c.argb()) else {
                    return Reply::none();
                };
                if secondary || self.slot2 {
                    self.doc.secondary = c;
                } else {
                    self.doc.primary = c;
                }
                Reply::redraw()
            }
        }
    }

    fn ribbon_run(&mut self, id: u32, ctx: &Ctx) -> Reply {
        match id {
            COLOR_1 | COLOR_2 => {
                self.slot2 = id == COLOR_2;
                Reply::redraw()
            }
            TOOL.. if id < TOOL + TOOLS.len() as u32 => {
                self.pick_tool(TOOLS[(id - TOOL) as usize]);
                Reply::redraw()
            }
            _ if id == row_id(title::COLORS, row::EDIT_COLORS) => {
                self.commit_text();
                self.open_colors(self.slot2, None);
                Reply::redraw_all()
            }
            ROW.. if id < TOOL => {
                let n = (id - ROW) as usize;
                self.command(n / 100, n % 100, ctx)
            }
            _ => Reply::none(),
        }
    }

    fn ribbon_pick(&mut self, id: u32, r: usize, ctx: &Ctx) -> Reply {
        match id {
            SIZE | SHAPE_FILL => {
                self.pick_option(r, ctx);
                Reply::redraw()
            }
            EFFECTS => match EFFECT_ROWS.get(r) {
                Some(&er) => self.command(title::IMAGE, er, ctx),
                None => Reply::none(),
            },
            SELECT => match SELECT_ROWS.get(r).copied().flatten() {
                Some(SelectRow::Rect) => {
                    self.pick_tool(Tool::Select);
                    Reply::redraw()
                }
                Some(SelectRow::Free) => {
                    self.pick_tool(Tool::FreeSelect);
                    Reply::redraw()
                }
                Some(SelectRow::All) => self.command(title::EDIT, row::SELECT_ALL, ctx),
                Some(SelectRow::Clear) => self.command(title::EDIT, row::CLEAR_SELECTION, ctx),
                Some(SelectRow::Transparent) => {
                    self.doc.opts.opaque = !self.doc.opts.opaque;
                    Reply::redraw()
                }
                None => Reply::none(),
            },
            _ if id == row_id(title::EDIT, row::PASTE) => {
                self.command(title::EDIT, row::PASTE_FROM, ctx)
            }
            _ if id == row_id(title::EDIT, row::COPY) => {
                self.command(title::EDIT, row::COPY_TO, ctx)
            }
            _ => Reply::none(),
        }
    }

    /// The pointer while the ribbon shows: a reply when the ribbon took it, and whether its
    /// highlight moved when it did not.
    pub(crate) fn ribbon_pointer(&mut self, p: PointerInput, ctx: &Ctx) -> (Option<Reply>, bool) {
        let Some(r) = self.lay(ctx).ribbon else {
            return (None, false);
        };
        let grabbed = self.held.is_some()
            || self.sizing.is_some()
            || self.hscroll.holding()
            || self.vscroll.holding()
            || self.zoom_thumb == reprisekit::pointer::Interaction::Pressed;
        if grabbed {
            return (None, false);
        }
        let rl = self.ribbon_layout(r, ctx);
        let cx = Paint::menu_ctx(ctx);
        let over = |x: i32, y: i32, rb: &Ribbon| r.contains(x, y) || rb.hit(&rl, x, y).is_some();
        match p {
            PointerInput::Press {
                x, y, button, time, ..
            } if button == BTN_LEFT || button == BTN_RIGHT => {
                let mine = over(x, y, &self.ribbon);
                let click = ctx.theme.metrics.click(x, y, time);
                let in_drawer =
                    (self.ribbon.drawer.as_ref()).is_some_and(|d| d.rect.contains(x, y));
                let a = self
                    .ribbon
                    .press(&rl, x, y, button == BTN_RIGHT, click, &cx);
                if a == Action::None && !mine {
                    let second = self.drawer_clicks.press(button, click);
                    self.drawer_clicks.reset();
                    return (second.then(Reply::none), false);
                }
                if in_drawer {
                    self.drawer_clicks.press(button, click);
                } else {
                    self.drawer_clicks.reset();
                }
                let reply = self.ribbon_act(a, ctx).and(Reply::redraw());
                if let Action::Swatch {
                    index, secondary, ..
                } = a
                    && self.well_clicks.press((index, button), click)
                {
                    self.commit_text();
                    self.open_colors(secondary || self.slot2, Some(index));
                    return (Some(Reply::redraw_all()), false);
                }
                (Some(reply), false)
            }
            PointerInput::Release { x, y, .. } if self.ribbon.pressed.is_some() => {
                let a = self.ribbon.release(&rl, x, y);
                (Some(self.ribbon_act(a, ctx).and(Reply::redraw())), false)
            }
            PointerInput::Motion { x, y } => {
                let lit = self.ribbon.motion(&rl, x, y, &cx);
                if over(x, y, &self.ribbon) || self.ribbon.menu_open() {
                    let reply = if lit { Reply::redraw() } else { Reply::none() };
                    return (Some(reply), false);
                }
                (None, lit)
            }
            PointerInput::Leave => (None, self.ribbon.leave()),
            _ => (None, false),
        }
    }

    pub(crate) fn menu_ctx<'a>(ctx: &'a Ctx) -> MenuCtx<'a> {
        MenuCtx {
            text: &ctx.text,
            theme: &ctx.theme,
            px: ctx.theme.fonts.size_px,
            within: ctx.menu_within(),
        }
    }

    /// A key while the ribbon shows: F10, Ctrl+F1 and Alt+letter reach it always, the rest but the
    /// window's Ctrl shortcuts while it holds the keyboard. `None` leaves the key to the window.
    pub(crate) fn ribbon_key(&mut self, k: &KeyInput, ctx: &Ctx) -> Option<Reply> {
        let l = self.lay(ctx);
        let rl = self.ribbon_layout(l.ribbon?, ctx);
        let cx = Paint::menu_ctx(ctx);
        if k.sym == keysym::F10 && !k.mods.ctrl {
            let a = self.ribbon.alt();
            return Some(self.ribbon_act(a, ctx));
        }
        if k.sym == keysym::F1 && k.mods.ctrl {
            let a = self.ribbon.toggle_minimized(&rl);
            return Some(self.ribbon_act(a, ctx));
        }
        let key = ribbon::Key::from_keysym(k.sym, k.utf8.as_deref(), k.mods.shift);
        if k.mods.alt && !self.ribbon.active() {
            let Some(ribbon::Key::Char(c)) = key.filter(|_| !k.mods.ctrl) else {
                return None;
            };
            self.ribbon.alt();
            let a = self.ribbon.key(&rl, ribbon::Key::Char(c), &cx);
            return Some(self.ribbon_act(a, ctx));
        }
        if !self.ribbon.active() {
            return None;
        }
        // An open menu keeps a shortcut from the window; a focus or key tips give way to it.
        if k.mods.ctrl && !self.ribbon.menu_open() {
            self.ribbon.close();
            return Some(self.key(k.clone(), ctx).and(Reply::redraw()));
        }
        let a = match key {
            Some(key) => self.ribbon.key(&rl, key, &cx),
            None => Action::None,
        };
        Some(match a {
            Action::None => Reply::redraw(),
            a => self.ribbon_act(a, ctx),
        })
    }
}

use repriseapp::{BTN_LEFT, BTN_RIGHT, KeyInput, PointerInput};
use reprisekit::textedit::keysym;
