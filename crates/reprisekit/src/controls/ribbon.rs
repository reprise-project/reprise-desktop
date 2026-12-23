//! A ribbon: a quick access row and a row of tabs led by the application button, and under them
//! the current tab's commands in labelled groups. A tab's groups that do not fit fold, rightmost
//! first, into one button each that opens the group in a drawer under it. Minimized, only the two
//! rows show and a tab opens all its groups in a drawer, which may run past the window; a double
//! click on a tab, or the host's Ctrl+F1, minimizes and restores it. A ribbon too narrow for any
//! tab's groups even folded lays out as minimized, whichever tab is current.
//!
//! Alt or F10 shows key tips over the application button, the quick access row and the tabs; a
//! tab's tip turns to it and shows its commands' tips, a folded group's tip opens its drawer with
//! its commands' tips. Esc steps back a level. Arrows, Tab and Shift+Tab walk the buttons; Enter,
//! Space or Down presses one. Menus and drawers show on the host's popups ([`Hosted`]), or over
//! the window when no host shows them.

mod access;
mod draw;
mod keys;
mod layout;
#[cfg(test)]
mod tests;

pub use access::access;
pub use draw::draw;
pub use keys::Key;
pub use layout::{GroupLayout, Layout, Slot, layout};

use crate::controls::hosted::{Anchor, Hosted, Spot};
use crate::controls::menu::{MenuAction, MenuCtx, MenuItem, MenuTree, PopupMenu, level_shadow};
use crate::pointer::{Click, DoubleClick};
use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::{Color, Theme};

/// What a command shows beside or over its label.
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    None,
    /// A picture at the draw's device scale: 32 logical px for a large command, else 16.
    Picture(Canvas),
    /// A coverage mask like [`Icon::Picture`], inked with the label's colour.
    Mask(Canvas),
    /// A framed swatch of the colour.
    Swatch(Color),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// A column of its own: the icon over the label.
    Large,
    /// A row of a three-row column: the icon beside the label.
    Small,
    /// A row of a three-row column: the icon alone, the label read and shown in no tip.
    Bare,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Button,
    /// Latched down while on.
    Toggle(bool),
    /// A check box and its label.
    Check(bool),
    /// Opens a menu of these rows.
    Menu(Vec<MenuItem>),
    /// The button runs the command; its arrow part opens a menu of these rows.
    Split(Vec<MenuItem>),
    /// Swatches in rows of `cols`, each a colour and its name.
    Swatches {
        colors: Vec<(Color, String)>,
        cols: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    /// The host's id for what the command does.
    pub id: u32,
    pub label: String,
    pub icon: Icon,
    pub size: Size,
    pub kind: Kind,
    pub enabled: bool,
    /// A split command's button part takes presses; its arrow follows `enabled`.
    pub main: bool,
    /// Drawn latched down, as a [`Kind::Toggle`] that is on.
    pub latched: bool,
    /// The letters that press it while key tips show; none leaves it without a tip.
    pub tip: String,
}

impl Command {
    pub fn new(id: u32, label: impl Into<String>, kind: Kind) -> Command {
        Command {
            id,
            label: label.into(),
            icon: Icon::None,
            size: Size::Small,
            kind,
            enabled: true,
            main: true,
            latched: false,
            tip: String::new(),
        }
    }

    pub fn main_enabled(self, main: bool) -> Command {
        Command { main, ..self }
    }

    pub fn latched(self, latched: bool) -> Command {
        Command { latched, ..self }
    }

    /// Whether `piece` takes presses: a greyed command's none, a split command's button part
    /// only while [`Command::main`].
    pub(crate) fn live(&self, piece: Piece) -> bool {
        self.enabled && (piece != Piece::Main || !matches!(self.kind, Kind::Split(_)) || self.main)
    }

    pub fn icon(self, icon: Icon) -> Command {
        Command { icon, ..self }
    }

    pub fn size(self, size: Size) -> Command {
        Command { size, ..self }
    }

    pub fn enabled(self, enabled: bool) -> Command {
        Command { enabled, ..self }
    }

    pub fn tip(self, tip: impl Into<String>) -> Command {
        Command {
            tip: tip.into(),
            ..self
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub label: String,
    /// The folded group's button shows it.
    pub icon: Icon,
    /// The folded group's key tip.
    pub tip: String,
    pub commands: Vec<Command>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub label: String,
    pub tip: String,
    pub groups: Vec<Group>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Piece {
    Main,
    /// A split command's arrow.
    Drop,
    Swatch(usize),
}

/// What a press, a key or the pointer lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    App,
    Quick(usize),
    Tab(usize),
    /// A folded group's button on the current tab.
    Group(usize),
    Command {
        group: usize,
        command: usize,
        piece: Piece,
    },
}

impl Target {
    fn command(group: usize, command: usize) -> Target {
        Target::Command {
            group,
            command,
            piece: Piece::Main,
        }
    }

    fn piece(self) -> Piece {
        match self {
            Target::Command { piece, .. } => piece,
            _ => Piece::Main,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tips {
    #[default]
    Off,
    /// The application button's, the quick access row's and the tabs'.
    Top,
    /// The current tab's commands' and folded groups'.
    Tab,
    /// The open drawer's commands'.
    Drawer,
}

/// What an input asks of the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Not the ribbon's.
    None,
    Redraw,
    /// The ribbon minimized or came back: the window lays out again.
    Relaid,
    /// The command with this id: a button, a toggle, a check box or a split command's button.
    Run(u32),
    /// Row `row` of the menu of the command with this id.
    Pick(u32, usize),
    /// Row `row` of the application menu.
    App(usize),
    /// Swatch `index` of the swatches with this id; `secondary` from the right button.
    Swatch {
        id: u32,
        index: usize,
        secondary: bool,
    },
}

/// A tab's groups shown below the tab row of a minimized ribbon, or one folded group below its
/// button. `groups` are laid out from `rect`'s corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawer {
    /// The folded group, or `None` for the whole current tab.
    pub group: Option<usize>,
    pub rect: Rect,
    pub anchor: Anchor,
    pub groups: Vec<(usize, GroupLayout)>,
}

impl Drawer {
    /// `g`'s layout in the owner's coordinates.
    pub fn group_at(&self, g: usize) -> Option<GroupLayout> {
        let (_, l) = self.groups.iter().find(|(i, _)| *i == g)?;
        Some(l.moved(self.rect.x, self.rect.y))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Opened {
    from: Target,
    /// A key opened it, so Escape gives `from` the focus; a menu a press opened gives the
    /// keyboard back to the window.
    by_key: bool,
    tree: MenuTree,
    chain: PopupMenu,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ribbon {
    pub app_label: String,
    pub app_tip: String,
    pub app_menu: Vec<MenuItem>,
    pub quick: Vec<Command>,
    pub tabs: Vec<Tab>,
    pub current: usize,
    pub minimized: bool,
    pub hot: Option<Target>,
    /// Held under the pointer, or whose menu or drawer is open.
    pub pressed: Option<Target>,
    /// Where the keyboard is while the ribbon has it.
    pub focus: Option<Target>,
    pub tips: Tips,
    /// The letters typed toward a key tip so far.
    pub typed: String,
    pub drawer: Option<Drawer>,
    menu: Option<Opened>,
    /// A host shows the menu and drawer on popups: [`draw`] leaves them out.
    hosted: bool,
    tab_clicks: DoubleClick<usize>,
}

impl Ribbon {
    pub fn new(app_label: impl Into<String>, app_menu: Vec<MenuItem>, tabs: Vec<Tab>) -> Ribbon {
        Ribbon {
            app_label: app_label.into(),
            app_tip: String::new(),
            app_menu,
            quick: Vec::new(),
            tabs,
            current: 0,
            minimized: false,
            hot: None,
            pressed: None,
            focus: None,
            tips: Tips::Off,
            typed: String::new(),
            drawer: None,
            menu: None,
            hosted: false,
            tab_clicks: DoubleClick::default(),
        }
    }

    /// Takes the host's commands as they now are (labels, icons, states), keeping what is open,
    /// lit and picked.
    pub fn refresh(&mut self, quick: Vec<Command>, tabs: Vec<Tab>, app_menu: Vec<MenuItem>) {
        self.quick = quick;
        self.tabs = tabs;
        self.app_menu = app_menu;
        self.current = self.current.min(self.tabs.len().saturating_sub(1));
    }

    /// Something the ribbon holds the keyboard or the pointer for: key tips, a focus, a menu or
    /// a drawer.
    pub fn active(&self) -> bool {
        self.tips != Tips::Off
            || self.focus.is_some()
            || self.menu.is_some()
            || self.drawer.is_some()
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// The open menu's rows, for a test or a reader.
    pub fn menu_rows(&self) -> Option<&[MenuItem]> {
        self.menu.as_ref().map(|m| m.tree.items())
    }

    pub fn group_count(&self) -> usize {
        self.tabs.get(self.current).map_or(0, |t| t.groups.len())
    }

    pub fn command(&self, group: usize, command: usize) -> Option<&Command> {
        self.tabs
            .get(self.current)?
            .groups
            .get(group)?
            .commands
            .get(command)
    }

    fn target_command(&self, t: Target) -> Option<&Command> {
        match t {
            Target::Quick(i) => self.quick.get(i),
            Target::Command { group, command, .. } => self.command(group, command),
            _ => None,
        }
    }

    /// Minimizes or restores it; a drawer and a menu close. Nothing changes while `l` has no
    /// room for the panel.
    pub fn toggle_minimized(&mut self, l: &Layout) -> Action {
        if !l.fits {
            return Action::None;
        }
        self.minimized = !self.minimized;
        self.drawer = None;
        self.menu = None;
        self.pressed = None;
        self.tips = Tips::Off;
        self.focus = None;
        Action::Relaid
    }

    /// Everything open closes, the tips hide and the keyboard leaves.
    pub fn close(&mut self) {
        self.menu = None;
        self.drawer = None;
        self.pressed = None;
        self.tips = Tips::Off;
        self.typed.clear();
        self.focus = None;
    }

    /// The pointer moved to (`x`, `y`): true when what is lit changed.
    pub fn motion(&mut self, l: &Layout, x: i32, y: i32, cx: &MenuCtx) -> bool {
        if let Some(m) = &mut self.menu
            && m.chain.contains(x, y)
        {
            return m.chain.motion(&m.tree, x, y, cx);
        }
        let hot = self.hit(l, x, y);
        std::mem::replace(&mut self.hot, hot) != hot
    }

    pub fn leave(&mut self) -> bool {
        self.hot.take().is_some()
    }

    /// The part under (`x`, `y`): the drawer's first, then the ribbon's. A greyed command (or
    /// split button part) is no part.
    pub fn hit(&self, l: &Layout, x: i32, y: i32) -> Option<Target> {
        if let Some(d) = &self.drawer
            && d.rect.contains(x, y)
        {
            let (dx, dy) = (x - d.rect.x, y - d.rect.y);
            return d
                .groups
                .iter()
                .find_map(|(g, gl)| self.hit_group(*g, gl, dx, dy));
        }
        layout::hit(self, l, x, y)
    }

    fn hit_group(&self, g: usize, gl: &GroupLayout, x: i32, y: i32) -> Option<Target> {
        if gl.folded {
            return gl.bounds.contains(x, y).then_some(Target::Group(g));
        }
        let group = self.tabs.get(self.current)?.groups.get(g)?;
        for (i, (slot, cmd)) in gl.slots.iter().zip(&group.commands).enumerate() {
            let at = |piece| Target::Command {
                group: g,
                command: i,
                piece,
            };
            let piece = if let Some(k) = slot.swatches.iter().position(|r| r.contains(x, y)) {
                Piece::Swatch(k)
            } else if slot.drop.is_some_and(|r| r.contains(x, y)) {
                Piece::Drop
            } else if slot.main.contains(x, y) && slot.swatches.is_empty() {
                Piece::Main
            } else {
                continue;
            };
            return cmd.live(piece).then(|| at(piece));
        }
        None
    }

    /// A press at (`x`, `y`), from the right button when `secondary`. Menus and drawers open on
    /// the press; buttons run on their release.
    pub fn press(
        &mut self,
        l: &Layout,
        x: i32,
        y: i32,
        secondary: bool,
        click: Click,
        cx: &MenuCtx,
    ) -> Action {
        self.tips = Tips::Off;
        self.typed.clear();
        self.focus = None;
        if let Some(m) = &mut self.menu {
            if m.chain.contains(x, y) {
                if secondary {
                    return Action::Redraw;
                }
                let act = m.chain.click(&m.tree, x, y, cx);
                return self.menu_acted(act);
            }
            let from = m.from;
            self.menu = None;
            self.pressed = None;
            let t = self.hit(l, x, y);
            if t.is_none() || t == Some(from) {
                if t.is_none() && self.drawer.as_ref().is_some_and(|d| !d.rect.contains(x, y)) {
                    self.drawer = None;
                }
                return Action::Redraw;
            }
        }
        let Some(t) = self.hit(l, x, y) else {
            if self.drawer.take().is_some() {
                self.pressed = None;
                return Action::Redraw;
            }
            return Action::None;
        };
        let in_drawer = self.drawer.as_ref().is_some_and(|d| d.rect.contains(x, y));
        if !in_drawer && !matches!(t, Target::Tab(_) | Target::Group(_)) {
            self.drawer = None;
        }
        if secondary {
            return match t {
                Target::Command {
                    group,
                    command,
                    piece: Piece::Swatch(index),
                } => self.swatch(group, command, index, true),
                _ => Action::Redraw,
            };
        }
        if let Target::Tab(i) = t
            && l.fits
            && self.tab_clicks.press(i, click)
        {
            self.current = i;
            return self.toggle_minimized(l);
        }
        self.activate(l, t, false, cx)
    }

    /// Ends a press at (`x`, `y`): the held button runs when the pointer is still on it.
    pub fn release(&mut self, l: &Layout, x: i32, y: i32) -> Action {
        let Some(held) = self.pressed else {
            return Action::None;
        };
        let opened =
            self.menu.is_some() || matches!(held, Target::Group(_) | Target::Tab(_) | Target::App);
        if opened {
            return Action::None;
        }
        self.pressed = None;
        if self.hit(l, x, y) != Some(held) {
            return Action::Redraw;
        }
        self.run(held)
    }

    /// `t` runs: a command's id goes to the host and the drawer it was in closes.
    fn run(&mut self, t: Target) -> Action {
        let Some(cmd) = self.target_command(t) else {
            return Action::Redraw;
        };
        let id = cmd.id;
        self.drawer = None;
        self.pressed = None;
        self.tips = Tips::Off;
        Action::Run(id)
    }

    fn swatch(&mut self, group: usize, command: usize, index: usize, secondary: bool) -> Action {
        let Some(cmd) = self.command(group, command) else {
            return Action::None;
        };
        let id = cmd.id;
        self.drawer = None;
        self.pressed = None;
        self.tips = Tips::Off;
        Action::Swatch {
            id,
            index,
            secondary,
        }
    }

    /// Presses `t` from the pointer, or from a key when `by_key`: a tab turns, a folded group or
    /// a minimized tab opens its drawer, a menu opens, a swatch picks; a button is held, or from
    /// a key, runs.
    fn activate(&mut self, l: &Layout, t: Target, by_key: bool, cx: &MenuCtx) -> Action {
        match t {
            Target::App => {
                let rows = self.app_menu.clone();
                self.open_menu(t, rows, l.app, by_key, cx);
                Action::Redraw
            }
            Target::Tab(i) => {
                let again = self.current == i && self.drawer.is_some();
                self.current = i;
                self.drawer = None;
                self.pressed = None;
                if l.panel.is_none() && !again {
                    self.open_drawer(l, None, cx);
                }
                Action::Redraw
            }
            Target::Group(g) => {
                let again = self.drawer.as_ref().is_some_and(|d| d.group == Some(g));
                self.drawer = None;
                self.pressed = None;
                if !again {
                    self.open_drawer(l, Some(g), cx);
                }
                Action::Redraw
            }
            Target::Command {
                group,
                command,
                piece: Piece::Swatch(index),
            } => self.swatch(group, command, index, false),
            Target::Quick(_) | Target::Command { .. } => {
                let Some(cmd) = self.target_command(t) else {
                    return Action::None;
                };
                if !cmd.live(t.piece()) {
                    return Action::None;
                }
                let drop = match (&cmd.kind, t) {
                    (Kind::Menu(rows), _) => Some(rows.clone()),
                    (
                        Kind::Split(rows),
                        Target::Command {
                            piece: Piece::Drop, ..
                        },
                    ) => Some(rows.clone()),
                    _ => None,
                };
                if let Some(rows) = drop {
                    let at = self.target_rect(l, t).unwrap_or_default();
                    self.open_menu(t, rows, at, by_key, cx);
                    return Action::Redraw;
                }
                if by_key {
                    return self.run(t);
                }
                self.pressed = Some(t);
                Action::Redraw
            }
        }
    }

    /// `t`'s rect in the owner's coordinates: in the drawer while one is open.
    pub fn target_rect(&self, l: &Layout, t: Target) -> Option<Rect> {
        let in_group = |gl: &GroupLayout, command: usize, piece: Piece| {
            let slot = gl.slots.get(command)?;
            match piece {
                Piece::Main => Some(slot.main),
                Piece::Drop => slot.drop,
                Piece::Swatch(k) => slot.swatches.get(k).copied(),
            }
        };
        match t {
            Target::App => Some(l.app),
            Target::Quick(i) => l.quick.get(i).copied(),
            Target::Tab(i) => l.tabs.get(i).copied(),
            Target::Group(g) => l.groups.get(g).map(|gl| gl.bounds),
            Target::Command {
                group,
                command,
                piece,
            } => {
                let drawn = self.drawer.as_ref().and_then(|d| d.group_at(group));
                match drawn {
                    Some(gl) => in_group(&gl, command, piece),
                    None => in_group(l.groups.get(group)?, command, piece),
                }
            }
        }
    }

    fn open_menu(
        &mut self,
        from: Target,
        rows: Vec<MenuItem>,
        under: Rect,
        by_key: bool,
        cx: &MenuCtx,
    ) {
        let tree = MenuTree::flat(rows);
        let mut chain = PopupMenu::open(&tree, (under.x, under.bottom()), cx, by_key);
        let anchor = match &self.drawer {
            Some(d) => Rect::new(
                under.x - d.rect.x,
                under.y - d.rect.y,
                under.width,
                under.height,
            ),
            None => under,
        };
        chain.set_anchor(Anchor::Below(anchor));
        if self.hosted {
            chain.host();
        }
        self.pressed = Some(from);
        self.menu = Some(Opened {
            from,
            by_key,
            tree,
            chain,
        });
    }

    fn open_drawer(&mut self, l: &Layout, group: Option<usize>, cx: &MenuCtx) {
        let Some(tab) = self.tabs.get(self.current) else {
            return;
        };
        let cm = cx.theme.controls();
        let (text, px) = (cx.text, cx.px);
        let d = match group {
            Some(g) => {
                let Some(b) = l.groups.get(g).map(|gl| gl.bounds) else {
                    return;
                };
                let (gl, size) = layout::drawer_group(&tab.groups[g], text, px, &cm);
                Drawer {
                    group,
                    rect: Rect::new(b.x, b.bottom() + 1, size.0, size.1),
                    anchor: Anchor::Below(b),
                    groups: vec![(g, gl)],
                }
            }
            None => {
                let row = l.tab_row;
                let (groups, w) = layout::unfolded(tab, text, px, &cm);
                let h = layout::panel_h(&cm);
                Drawer {
                    group,
                    rect: Rect::new(row.x, row.bottom(), w.max(row.width), h),
                    anchor: Anchor::Below(row),
                    groups: groups.into_iter().enumerate().collect(),
                }
            }
        };
        self.pressed = group.map(Target::Group).or(Some(Target::Tab(self.current)));
        self.drawer = Some(d);
    }

    fn menu_acted(&mut self, act: MenuAction) -> Action {
        match act {
            MenuAction::Chosen(path) => {
                let Some(m) = self.menu.take() else {
                    return Action::Redraw;
                };
                let row = path.first().copied().unwrap_or(0);
                self.pressed = None;
                self.drawer = None;
                self.tips = Tips::Off;
                match m.from {
                    Target::App => Action::App(row),
                    from => self
                        .target_command(from)
                        .map_or(Action::Redraw, |c| Action::Pick(c.id, row)),
                }
            }
            MenuAction::Close => {
                self.menu = None;
                self.pressed = self.drawer.as_ref().map(drawer_target(self.current));
                Action::Redraw
            }
            MenuAction::Redraw => Action::Redraw,
            MenuAction::None => Action::None,
        }
    }
}

fn drawer_target(current: usize) -> impl Fn(&Drawer) -> Target {
    move |d| d.group.map_or(Target::Tab(current), Target::Group)
}

/// The drawer, then the menu, as levels of the host's popups.
impl Hosted for Ribbon {
    fn spots(&self) -> Vec<Spot> {
        let mut spots: Vec<Spot> = (self.drawer.iter())
            .map(|d| Spot {
                rect: d.rect,
                anchor: d.anchor,
            })
            .collect();
        spots.extend(self.menu.iter().flat_map(|m| m.chain.spots()));
        spots
    }

    fn place(&mut self, level: usize, origin: (i32, i32)) {
        let level = match &mut self.drawer {
            Some(d) if level == 0 => {
                (d.rect.x, d.rect.y) = origin;
                return;
            }
            Some(_) => level - 1,
            None => level,
        };
        if let Some(m) = &mut self.menu {
            m.chain.place(level, origin);
        }
    }

    fn shadow(&self, theme: &Theme) -> i32 {
        level_shadow(theme)
    }

    fn draw_level(
        &self,
        level: usize,
        c: &mut Canvas,
        by: (i32, i32),
        theme: &Theme,
        text: &TextRenderer,
    ) {
        let level = match &self.drawer {
            Some(d) if level == 0 => {
                let p = theme.paint();
                draw::draw_drawer(c, text, &p, self, d, by, theme.fonts.size_px);
                return;
            }
            Some(_) => level - 1,
            None => level,
        };
        if let Some(m) = &self.menu {
            m.chain.draw_level(level, by, c, theme, text, true);
        }
    }

    fn host(&mut self) {
        self.hosted = true;
        if let Some(m) = &mut self.menu {
            m.chain.host();
        }
    }

    fn dismiss(&mut self) {
        self.menu = None;
        self.drawer = None;
        self.pressed = None;
        self.tips = Tips::Off;
        self.typed.clear();
    }

    fn due(&self) -> Option<std::time::Instant> {
        self.menu.as_ref().and_then(|m| m.chain.due())
    }

    fn settle(&mut self, now: std::time::Instant) -> bool {
        self.menu.as_mut().is_some_and(|m| m.chain.settle(now))
    }
}
