//! The two-column Start panel as a model: the rows it lists in each mode, the
//! keyboard's walk over them, the pointer's hot spot and its hover delays.
//! [`Shape`] picks the Glass, Onyx or Blue menu.

pub mod access;
pub mod bluelayout;
pub mod layout;
pub mod search;

use crate::raster::Canvas;
use crate::textedit::{EditKey, TextEdit};
use crate::theme::TextUnits;

pub fn all_programs() -> String {
    tr!("startpanel-all-programs")
}
pub fn back() -> String {
    tr!("startpanel-back")
}
pub fn shut_down() -> String {
    tr!("startpanel-shut-down")
}
/// What the Glass panel's power button does and says; its arrow's menu holds the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerButton {
    #[default]
    ShutDown,
    LogOff,
    Lock,
    Restart,
}

impl PowerButton {
    pub const ALL: [PowerButton; 4] = [
        PowerButton::ShutDown,
        PowerButton::LogOff,
        PowerButton::Lock,
        PowerButton::Restart,
    ];

    /// The config's word for it (`startmenu_power`).
    pub fn name(self) -> &'static str {
        match self {
            PowerButton::ShutDown => "shut_down",
            PowerButton::LogOff => "log_off",
            PowerButton::Lock => "lock",
            PowerButton::Restart => "restart",
        }
    }

    pub fn from_name(s: &str) -> Option<PowerButton> {
        PowerButton::ALL.into_iter().find(|b| b.name() == s)
    }

    pub fn label(self) -> String {
        match self {
            PowerButton::ShutDown => shut_down(),
            PowerButton::LogOff => tr!("startpanel-power-log-off"),
            PowerButton::Lock => lock(),
            PowerButton::Restart => tr!("startpanel-power-restart"),
        }
    }
}

pub fn lock() -> String {
    tr!("startpanel-power-lock")
}
pub fn shut_down_options() -> String {
    tr!("startpanel-shut-down-options")
}
/// The Blue footer's Log Off label. It takes no access key, so a typed word starting with its
/// letter reaches the search.
pub fn log_off() -> String {
    tr!("startpanel-log-off")
}
/// The Blue footer's Turn Off Computer label, keyless like [`log_off`].
pub fn turn_off() -> String {
    tr!("startpanel-turn-off")
}
pub fn search_cue() -> String {
    tr!("startpanel-search-cue")
}
pub fn clear() -> String {
    tr!("startpanel-clear")
}
/// The program the user picture opens.
pub fn user_accounts() -> String {
    tr!("startpanel-user-accounts")
}
pub fn no_results() -> String {
    tr!("startpanel-no-results")
}
pub fn see_more() -> String {
    tr!("startpanel-see-more")
}
pub const MAX_RESULTS: usize = 8;
/// A program row's icon and a tree, jump or result row's, design px at 100% text: they grow with
/// [`StartPanel::text`] as their rows do ([`StartPanel::icon_px`]).
pub const PROGRAM_ICON: i32 = 32;
pub const SMALL_ICON: i32 = 16;

/// A pinned or frequent program. `jump` marks a row with a jump list; `new_pin` a newly pinned
/// one, drawn in its own box; `detail` the grey line under a Blue pinned row's name.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramRow {
    pub name: String,
    pub icon: Option<Canvas>,
    pub jump: bool,
    pub new_pin: bool,
    pub detail: Option<String>,
}

/// A row of the right column. `picture` is Glass's 48 px picture for the lit row, or Blue's 24 px
/// icon; `rule_before` draws a rule above the row; `submenu` marks a row with a menu of its own;
/// `context` a row a right-click or the Menu key opens a context menu on.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceRow {
    pub label: String,
    pub picture: Option<Canvas>,
    pub rule_before: bool,
    pub submenu: bool,
    pub context: bool,
}

/// A row of the program tree. The host lists every folder with its apps
/// after it (`depth` 1); the model shows an app at depth 1 only while the
/// folder above it is open. Apps at depth 0 stand at the top level. A
/// folder's `icon` is the theme's 16 px folder.
#[derive(Clone, Debug, PartialEq)]
pub enum TreeRow {
    Folder {
        name: String,
        open: bool,
        icon: Option<Canvas>,
    },
    App {
        name: String,
        icon: Option<Canvas>,
        depth: u8,
    },
}

/// A search result or jump row. `detail` is drawn dimmed after the name (a file's folder, a
/// search provider's description); empty for none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResultRow {
    pub name: String,
    pub icon: Option<Canvas>,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResultGroup {
    pub title: String,
    pub rows: Vec<ResultRow>,
}

/// What the panel shows. `Jump(i)` shows the jump list of program row `i`
/// (an index into [`StartPanel::programs`]); that row is drawn lit for as
/// long as the mode lasts, whatever else is lit.
/// Which Start menu the panel is. Blue has no search, jump lists or tree: it stays in
/// [`Mode::Home`], All Programs and Recent Items open menus, a letter jumps to a row. Onyx is
/// Glass's menu without jump lists, its places kept beside the results in Search mode, and a
/// power button, a lock button and an arrow at the foot of its right column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Glass,
    Onyx,
    Blue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Home,
    Programs,
    Search,
    Jump(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spot {
    Program(usize),
    AllPrograms,
    Tree(usize),
    Result(usize, usize),
    Jump(usize),
    Place(usize),
    Picture,
    Search,
    Clear,
    /// "See more results" under the results in Search mode: the host searches Home for the query.
    SeeMore,
    Shutdown,
    ShutdownArrow,
    /// Onyx's lock button.
    Lock,
    LogOff,
}

/// A key the host routes to the panel. `Left`, `Right`, `Home` and `End`
/// are the bare keys: in Search mode, with the keyboard in the field, they
/// move the caret; elsewhere they walk the rows. Modified edit keys
/// (Shift+Left, Ctrl+Backspace) come as `Char`. `Menu` is the context
/// menu key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Char(EditKey),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Enter,
    Escape,
    Tab,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    QueryChanged,
    ArmHover(Spot),
    Activate(Spot),
    Context(Spot),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StartPanel {
    pub shape: Shape,
    /// The name the Blue menu's band shows.
    pub user: String,
    pub pinned: Vec<ProgramRow>,
    pub frequent: Vec<ProgramRow>,
    pub places: Vec<PlaceRow>,
    pub user_picture: Option<Canvas>,
    pub tree: Vec<TreeRow>,
    pub tree_top: usize,
    pub results: Vec<ResultGroup>,
    /// The jump list's titled sections (Recent, then Tasks). [`Spot::Jump`] counts its rows
    /// through them in order.
    pub jump: Vec<ResultGroup>,
    /// How many of the jump list's first rows are files, which have a menu.
    pub jump_files: usize,
    /// The text size the panel is laid out and drawn at: its layout and the rows' icons grow by it,
    /// glyphs and the user picture keep their size.
    pub text: TextUnits,
    /// The most width and height the panel may stand at its text size, the user picture's
    /// overhang left out; None: no limit. Set through [`StartPanel::fit`].
    pub room: Option<(i32, i32)>,
    /// The Blue bottom band's Log Off and Turn Off Computer label widths at 100% text, design px:
    /// the buttons are sized from them. The host measures them after [`StartPanel::fit`].
    pub foot_labels: [i32; 2],
    /// The Blue menu opened from the keyboard: each row underlines the first letter of its label,
    /// the letter that jumps to it.
    pub keys: bool,
    /// The Glass power button's action and label.
    pub power: PowerButton,
    /// Private so every write goes through `key` or `paste`, which keep
    /// the mode in step with the query.
    edit: TextEdit,
    mode: Mode,
    before_search: Mode,
    focus: Spot,
    hot: Option<Spot>,
    lit: Option<Spot>,
    pictured: Option<usize>,
}

impl Default for StartPanel {
    fn default() -> Self {
        StartPanel::new()
    }
}

#[derive(Clone, Copy)]
enum Step {
    By(i64),
    First,
    Last,
}

impl StartPanel {
    pub fn new() -> Self {
        StartPanel {
            shape: Shape::Glass,
            user: String::new(),
            pinned: Vec::new(),
            frequent: Vec::new(),
            places: Vec::new(),
            user_picture: None,
            tree: Vec::new(),
            tree_top: 0,
            results: Vec::new(),
            jump: Vec::new(),
            jump_files: 0,
            text: TextUnits::default(),
            room: None,
            foot_labels: [0; 2],
            keys: false,
            power: PowerButton::ShutDown,
            edit: TextEdit::new("", false),
            mode: Mode::Home,
            before_search: Mode::Home,
            focus: Spot::Search,
            hot: None,
            lit: None,
            pictured: None,
        }
    }

    /// Lays the panel out for `room` (width, height): `text` steps down, never under 100%, until
    /// the Home panel is no wider than the room and its places column fits the height; program
    /// rows come off until it is no taller.
    pub fn fit(&mut self, text: TextUnits, room: (i32, i32)) {
        self.text = match self.shape {
            Shape::Glass | Shape::Onyx => text
                .fitting(layout::width(self), room.0)
                .fitting(layout::least_height(self), room.1),
            Shape::Blue => text
                .fitting(bluelayout::W, room.0)
                .fitting(bluelayout::least_height(self), room.1),
        };
        self.room = Some(room);
    }

    /// The device px at scale `s` of a row icon `design` px at 100% text ([`TextUnits::icon`]).
    pub fn icon_px(&self, design: i32, s: i32) -> i32 {
        self.text.icon(design) * s
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn query(&self) -> &str {
        self.edit.text()
    }

    pub fn edit(&self) -> &TextEdit {
        &self.edit
    }

    /// The search field's pick by Shift and the keys, once it settles ([`TextEdit::settle_pick`]).
    pub fn settle_pick(&mut self) -> Option<String> {
        self.edit.settle_pick()
    }

    /// The keyboard's stop: `Search` (typing goes into the field) while it
    /// walks the left pane, the results or a jump list; a place, `Shutdown`,
    /// `Lock` or `ShutdownArrow` once it moved there.
    pub fn focus(&self) -> Spot {
        self.focus
    }

    pub fn hot(&self) -> Option<Spot> {
        self.hot
    }

    pub fn lit(&self) -> Option<Spot> {
        self.hot.or_else(|| self.walked())
    }

    /// The place whose picture the picture spot shows in place of the
    /// user picture (Glass only): the last place lit. Lighting any other spot brings
    /// the user picture back; lighting nothing (a rule, a gap, off the
    /// panel) keeps the place's.
    pub fn picture(&self) -> Option<usize> {
        self.pictured
    }

    pub fn walked(&self) -> Option<Spot> {
        self.lit.or_else(|| {
            (self.mode == Mode::Search)
                .then(|| self.first_result())
                .flatten()
        })
    }

    pub fn programs(&self) -> impl Iterator<Item = &ProgramRow> {
        self.pinned.iter().chain(&self.frequent)
    }

    /// Jump row `k`, counting through the sections in order.
    pub fn jump_row(&self, k: usize) -> Option<&ResultRow> {
        self.jump.iter().flat_map(|g| &g.rows).nth(k)
    }

    pub fn jump_len(&self) -> usize {
        self.jump.iter().map(|g| g.rows.len()).sum()
    }

    pub fn program(&self, i: usize) -> Option<&ProgramRow> {
        self.programs().nth(i)
    }

    pub fn tree_rows(&self) -> Vec<usize> {
        let mut open = true;
        let mut rows = Vec::new();
        for (i, r) in self.tree.iter().enumerate() {
            match r {
                TreeRow::Folder { open: o, .. } => {
                    open = *o;
                    rows.push(i);
                }
                TreeRow::App { depth: 0, .. } => {
                    open = true;
                    rows.push(i);
                }
                TreeRow::App { .. } if open => rows.push(i),
                TreeRow::App { .. } => {}
            }
        }
        rows
    }

    pub fn key(&mut self, k: Key) -> Event {
        if self.shape == Shape::Blue {
            return self.blue_key(k);
        }
        let in_field = self.mode == Mode::Search && self.focus == Spot::Search;
        match k {
            Key::Char(ek) => self.edit_key(ek),
            Key::Left if in_field => self.edit_key(EditKey::Left {
                select: false,
                word: false,
            }),
            Key::Right if in_field => self.edit_key(EditKey::Right {
                select: false,
                word: false,
            }),
            Key::Home if in_field => self.edit_key(EditKey::Home { select: false }),
            Key::End if in_field => self.edit_key(EditKey::End { select: false }),
            Key::Up => self.walk(Step::By(-1)),
            Key::Down => self.walk(Step::By(1)),
            Key::Home => self.walk(Step::First),
            Key::End => self.walk(Step::Last),
            Key::Left => self.left(),
            Key::Right => self.right(),
            Key::Tab => self.tab(),
            Key::Enter => self.enter(),
            Key::Escape => self.escape(),
            Key::Menu => match self.lit() {
                Some(s) if self.has_context(s) => Event::Context(s),
                _ => Event::None,
            },
        }
    }

    pub fn paste(&mut self, s: &str) -> Event {
        let before = self.edit.text().to_string();
        let moved = self.edit.paste(s, &[]);
        self.edited(&before, moved)
    }

    /// Text dropped on the search field: its first line, as a paste takes it, becomes the
    /// query.
    pub fn drop_query(&mut self, s: &str) -> Event {
        let mut edit = TextEdit::new("", false);
        if !edit.paste(s, &[]) {
            return Event::None;
        }
        let before = std::mem::replace(&mut self.edit, edit);
        self.edited(before.text(), true)
    }

    pub fn pointer(&mut self, at: Option<Spot>) -> Event {
        if at == self.hot {
            return Event::None;
        }
        self.hot = at;
        self.follow_lit();
        match at {
            Some(s @ Spot::Program(i)) => match self.mode {
                Mode::Jump(j) if j == i => Event::Redraw,
                Mode::Jump(_) => Event::ArmHover(s),
                _ if self.program(i).is_some_and(|r| r.jump) => Event::ArmHover(s),
                _ => Event::Redraw,
            },
            Some(Spot::AllPrograms) if self.mode != Mode::Programs => {
                Event::ArmHover(Spot::AllPrograms)
            }
            Some(Spot::ShutdownArrow) if self.shape == Shape::Glass => {
                Event::ArmHover(Spot::ShutdownArrow)
            }
            Some(s @ Spot::Place(i)) if self.opens_on_hover(i) => Event::ArmHover(s),
            _ => Event::Redraw,
        }
    }

    /// Whether place `i` opens its menu after the hover delay: the Blue and Onyx menus' Recent
    /// Items.
    pub fn opens_on_hover(&self, i: usize) -> bool {
        self.shape != Shape::Glass && self.places.get(i).is_some_and(|p| p.submenu)
    }

    pub fn press(&mut self, at: Spot, button: Button) -> Event {
        match button {
            Button::Left => self.activate(at),
            Button::Right if self.has_context(at) => Event::Context(at),
            Button::Right => Event::None,
        }
    }

    /// A left press on program row `i`'s jump-list arrow ([`layout::hit_arrow`]): its jump list
    /// opens, or stays open.
    pub fn press_arrow(&mut self, i: usize) -> Event {
        if !self.program(i).is_some_and(|r| r.jump) || self.mode == Mode::Jump(i) {
            return Event::None;
        }
        self.set_mode(Mode::Jump(i));
        Event::Redraw
    }

    /// A reader moved the keyboard to `at`, as the arrows or Tab would: a row lights, a place or
    /// Shut down takes the keyboard, the field takes it back. Nothing opens or runs.
    pub fn focus_on(&mut self, at: Spot) -> Event {
        match at {
            Spot::Picture | Spot::Clear => Event::None,
            Spot::Search if self.focus == Spot::Search && self.lit.is_none() => Event::None,
            Spot::Search => {
                self.hot = None;
                self.lit = None;
                self.focus = Spot::Search;
                Event::Redraw
            }
            s if self.lit == Some(s) => Event::None,
            s => {
                if matches!(self.mode, Mode::Jump(_)) && matches!(s, Spot::Program(_)) {
                    self.set_mode(Mode::Home);
                }
                self.light(s);
                Event::Redraw
            }
        }
    }

    /// The hover delay armed for `at` ran out. A row with a jump list
    /// opens it (another row closes an open one), All Programs opens the
    /// tree (Blue: its menu, as Recent Items does), the arrow opens the Shut
    /// down options. A fire for a spot the pointer has left does nothing.
    pub fn hover_fired(&mut self, at: Spot) -> Event {
        if self.hot != Some(at) {
            return Event::None;
        }
        match at {
            Spot::AllPrograms if self.shape == Shape::Blue => Event::Activate(at),
            Spot::Place(i) if self.opens_on_hover(i) => Event::Activate(at),
            Spot::Program(i) => {
                let jump = self.program(i).is_some_and(|r| r.jump);
                match self.mode {
                    m if jump && m != Mode::Jump(i) => {
                        self.set_mode(Mode::Jump(i));
                        Event::Redraw
                    }
                    Mode::Jump(_) if !jump => {
                        self.set_mode(Mode::Home);
                        Event::Redraw
                    }
                    _ => Event::None,
                }
            }
            Spot::AllPrograms if self.mode != Mode::Programs => {
                self.set_mode(Mode::Programs);
                Event::Redraw
            }
            Spot::ShutdownArrow => Event::Activate(Spot::ShutdownArrow),
            _ => Event::None,
        }
    }

    /// Switch modes. The keyboard goes back to the field with nothing lit;
    /// the pointer's row is dropped (the new view may not have it) until
    /// the pointer next moves; entering Programs scrolls the tree to its top.
    pub fn set_mode(&mut self, m: Mode) {
        if m == Mode::Programs && self.mode != Mode::Programs {
            self.tree_top = 0;
        }
        self.mode = m;
        self.focus = Spot::Search;
        self.lit = None;
        self.hot = None;
    }

    pub fn toggle_folder(&mut self, tree_row: usize) {
        let Some(TreeRow::Folder { open, .. }) = self.tree.get_mut(tree_row) else {
            return;
        };
        *open = !*open;
        let shown = self.tree_rows();
        if matches!(self.lit, Some(Spot::Tree(i)) if !shown.contains(&i)) {
            self.lit = Some(Spot::Tree(tree_row));
        }
        if matches!(self.hot, Some(Spot::Tree(i)) if !shown.contains(&i)) {
            self.hot = None;
        }
        self.scroll_tree(0);
    }

    pub fn scroll_tree(&mut self, rows: i64) -> Event {
        let max = self
            .tree_rows()
            .len()
            .saturating_sub(layout::tree_capacity(self));
        let top = (self.tree_top as i64 + rows).clamp(0, max as i64) as usize;
        if top == self.tree_top {
            return Event::None;
        }
        self.tree_top = top;
        // Another row is under the pointer now; its next motion finds it.
        self.hot = None;
        Event::Redraw
    }

    /// Relists the jump list as `rows`, the light going where `follow` maps it, else staying put;
    /// an emptied list goes back to Home, lighting its program row if a jump row was lit.
    pub fn relist_jump(&mut self, rows: Vec<ResultGroup>, follow: impl Fn(usize) -> Option<usize>) {
        self.jump = rows;
        if matches!(self.hot, Some(Spot::Jump(_))) {
            self.hot = None;
        }
        let lit = match self.lit {
            Some(Spot::Jump(k)) => Some(k),
            _ => None,
        };
        let n = self.jump_len();
        match (n, self.mode, lit) {
            (0, Mode::Jump(i), lit) => {
                self.set_mode(Mode::Home);
                if lit.is_some() {
                    self.light(Spot::Program(i));
                }
            }
            (0, _, Some(_)) => self.lit = None,
            (n, _, Some(k)) => {
                self.lit = Some(Spot::Jump(follow(k).unwrap_or(k).min(n - 1)));
            }
            _ => {}
        }
    }

    /// Relists the places as `rows`: the focus, light, hot spot and picture on a place go where
    /// `follow` maps them; a focus it maps nowhere goes back to the search field.
    pub fn relist_places(&mut self, rows: Vec<PlaceRow>, follow: impl Fn(usize) -> Option<usize>) {
        self.places = rows;
        let n = self.places.len();
        let to = |i: usize| follow(i).filter(|&j| j < n);
        if let Some(Spot::Place(i)) = self.hot {
            self.hot = to(i).map(Spot::Place);
        }
        if let Some(Spot::Place(i)) = self.lit {
            self.lit = to(i).map(Spot::Place);
        }
        if let Spot::Place(i) = self.focus {
            self.focus = to(i).map_or(Spot::Search, Spot::Place);
        }
        self.pictured = self.pictured.and_then(to);
    }

    pub fn set_results(&mut self, groups: Vec<ResultGroup>) {
        self.results = groups
            .into_iter()
            .map(|mut g| {
                g.rows.truncate(MAX_RESULTS);
                g
            })
            .collect();
        let gone = |s: Option<Spot>, r: &[ResultGroup]| matches!(s, Some(Spot::Result(g, i)) if r.get(g).is_none_or(|g| i >= g.rows.len()));
        if gone(self.lit, &self.results) {
            self.lit = None;
        }
        if gone(self.hot, &self.results) {
            self.hot = None;
        }
    }

    /// [`StartPanel::set_results`] for the same text: the light goes where `follow` maps its row,
    /// and goes out when that is nowhere or not shown. Among other rows the pointer's waits for its
    /// next motion.
    pub fn relist_results(
        &mut self,
        groups: Vec<ResultGroup>,
        follow: impl Fn(usize, usize) -> Option<(usize, usize)>,
    ) {
        let (lit, old) = (self.lit, std::mem::take(&mut self.results));
        self.set_results(groups);
        let reads = |groups: &[ResultGroup]| -> Vec<Vec<(String, String)>> {
            let row = |r: &ResultRow| (r.name.clone(), r.detail.clone());
            (groups.iter())
                .map(|g| g.rows.iter().map(row).collect())
                .collect()
        };
        if reads(&old) != reads(&self.results) {
            self.hot = None;
        }
        if let Some(Spot::Result(g, i)) = lit {
            self.lit = follow(g, i)
                .map(|(g, i)| Spot::Result(g, i))
                .filter(|to| layout::results_shown(self).any(|s| s == *to));
        }
    }

    fn first_result(&self) -> Option<Spot> {
        self.results
            .iter()
            .position(|g| !g.rows.is_empty())
            .map(|g| Spot::Result(g, 0))
    }

    fn has_context(&self, s: Spot) -> bool {
        match s {
            Spot::Program(_) | Spot::Result(..) => true,
            Spot::Tree(i) => matches!(self.tree.get(i), Some(TreeRow::App { .. })),
            Spot::Place(i) => self.places.get(i).is_some_and(|p| p.context),
            Spot::Jump(k) => k < self.jump_files,
            _ => false,
        }
    }

    fn edit_key(&mut self, ek: EditKey) -> Event {
        let before = self.edit.text().to_string();
        let moved = self.edit.key(ek).changed();
        self.edited(&before, moved)
    }

    fn edited(&mut self, before: &str, moved: bool) -> Event {
        if self.edit.text() == before {
            return if moved { Event::Redraw } else { Event::None };
        }
        self.focus = Spot::Search;
        self.lit = None;
        // Other rows come under a resting pointer; its next motion finds its row.
        self.hot = None;
        let empty = self.edit.text().is_empty();
        if !empty && self.mode != Mode::Search {
            self.before_search = match self.mode {
                Mode::Programs => Mode::Programs,
                _ => Mode::Home,
            };
            self.set_mode(Mode::Search);
        } else if empty && self.mode == Mode::Search {
            self.mode = self.before_search;
        }
        Event::QueryChanged
    }

    fn clear_query(&mut self) -> Event {
        let before = std::mem::replace(&mut self.edit, TextEdit::new("", false));
        self.edited(before.text(), true)
    }

    fn follow_lit(&mut self) {
        if self.shape == Shape::Blue {
            return;
        }
        match self.lit() {
            Some(Spot::Place(i)) => self.pictured = Some(i),
            Some(_) => self.pictured = None,
            None => {}
        }
    }

    fn light(&mut self, s: Spot) {
        self.hot = None;
        self.lit = Some(s);
        self.follow_lit();
        self.focus = match s {
            Spot::Place(_) | Spot::Shutdown | Spot::ShutdownArrow | Spot::Lock | Spot::LogOff => s,
            _ => Spot::Search,
        };
        if let Spot::Tree(i) = s {
            self.scroll_to(i);
        }
    }

    fn scroll_to(&mut self, i: usize) {
        let Some(at) = self.tree_rows().iter().position(|&r| r == i) else {
            return;
        };
        let cap = layout::tree_capacity(self).max(1);
        if at < self.tree_top {
            self.tree_top = at;
        } else if at >= self.tree_top + cap {
            self.tree_top = at + 1 - cap;
        }
    }

    fn left_column(&self) -> Vec<Spot> {
        match self.mode {
            Mode::Search => layout::results_shown(self).chain([Spot::SeeMore]).collect(),
            Mode::Programs => {
                let mut col: Vec<Spot> = self.tree_rows().into_iter().map(Spot::Tree).collect();
                col.push(Spot::AllPrograms);
                col
            }
            Mode::Home | Mode::Jump(_) => {
                let mut col: Vec<Spot> = (0..self.programs_shown()).map(Spot::Program).collect();
                col.push(Spot::AllPrograms);
                col
            }
        }
    }

    fn right_column(&self) -> Vec<Spot> {
        let places = match self.mode {
            Mode::Home | Mode::Programs => true,
            Mode::Search => layout::places_in_search(self),
            Mode::Jump(_) => false,
        };
        let mut col: Vec<Spot> = if places {
            (0..self.places.len()).map(Spot::Place).collect()
        } else {
            Vec::new()
        };
        if self.shape == Shape::Blue {
            col.push(Spot::LogOff);
        }
        col.push(Spot::Shutdown);
        col
    }

    fn programs_shown(&self) -> usize {
        match self.shape {
            Shape::Glass | Shape::Onyx => layout::programs_shown(self),
            Shape::Blue => bluelayout::programs_shown(self),
        }
    }

    fn walk(&mut self, step: Step) -> Event {
        let from = self.lit();
        let col = match from {
            Some(
                Spot::Place(_) | Spot::Shutdown | Spot::ShutdownArrow | Spot::Lock | Spot::LogOff,
            ) => self.right_column(),
            Some(Spot::Jump(_)) => layout::jumps_shown(self).map(Spot::Jump).collect(),
            _ => self.left_column(),
        };
        if col.is_empty() {
            return Event::None;
        }
        let from = from.map(|s| match s {
            Spot::ShutdownArrow | Spot::Lock => Spot::Shutdown,
            s => s,
        });
        let at = from.and_then(|s| col.iter().position(|&c| c == s));
        let last = col.len() - 1;
        let to = match (step, at) {
            (Step::First, _) | (Step::By(1..), None) => 0,
            (Step::Last, _) | (Step::By(..=0), None) => last,
            (Step::By(d), Some(i)) => (i as i64 + d).clamp(0, last as i64) as usize,
        };
        // Walking the programs closes a jump list the pointer opened.
        if matches!(self.mode, Mode::Jump(_)) && matches!(col[to], Spot::Program(_)) {
            self.set_mode(Mode::Home);
        }
        self.light(col[to]);
        Event::Redraw
    }

    fn left(&mut self) -> Event {
        match self.lit() {
            Some(Spot::ShutdownArrow) if self.shape == Shape::Onyx => self.light(Spot::Lock),
            Some(Spot::ShutdownArrow | Spot::Lock) => self.light(Spot::Shutdown),
            Some(Spot::Place(_) | Spot::Shutdown) => match self.left_column().first() {
                Some(&s) => self.light(s),
                None => return Event::None,
            },
            Some(Spot::Jump(_)) => {
                let Mode::Jump(i) = self.mode else {
                    return Event::None;
                };
                self.set_mode(Mode::Home);
                self.light(Spot::Program(i));
            }
            Some(Spot::Tree(i)) => match self.tree.get(i) {
                Some(TreeRow::Folder { open: true, .. }) => self.toggle_folder(i),
                Some(TreeRow::App { depth: 1.., .. }) => {
                    match self.tree[..i]
                        .iter()
                        .rposition(|r| matches!(r, TreeRow::Folder { .. }))
                    {
                        Some(f) => self.light(Spot::Tree(f)),
                        None => return Event::None,
                    }
                }
                _ => return Event::None,
            },
            _ => return Event::None,
        }
        Event::Redraw
    }

    fn right(&mut self) -> Event {
        match self.lit() {
            Some(Spot::Program(i)) if self.program(i).is_some_and(|r| r.jump) => {
                self.set_mode(Mode::Jump(i));
                let first = layout::jumps_shown(self).next().unwrap_or(0);
                self.light(Spot::Jump(first));
            }
            Some(Spot::AllPrograms) if self.mode != Mode::Programs => {
                self.set_mode(Mode::Programs);
                if let Some(&first) = self.tree_rows().first() {
                    self.light(Spot::Tree(first));
                }
            }
            Some(Spot::Tree(i)) => match self.tree.get(i) {
                Some(TreeRow::Folder { open: false, .. }) => self.toggle_folder(i),
                _ => return Event::None,
            },
            Some(Spot::Place(i)) if self.places.get(i).is_some_and(|p| p.submenu) => {
                return Event::Activate(Spot::Place(i));
            }
            Some(Spot::Shutdown) if self.shape == Shape::Onyx => self.light(Spot::Lock),
            Some(Spot::Shutdown | Spot::Lock) => self.light(Spot::ShutdownArrow),
            Some(Spot::ShutdownArrow) => return Event::Activate(Spot::ShutdownArrow),
            Some(
                Spot::Place(_)
                | Spot::Jump(_)
                | Spot::AllPrograms
                | Spot::Result(..)
                | Spot::SeeMore,
            ) => {
                return Event::None;
            }
            _ => match self.right_column().first() {
                Some(&s) => self.light(s),
                None => return Event::None,
            },
        }
        Event::Redraw
    }

    fn tab(&mut self) -> Event {
        let next = match self.focus {
            Spot::Search => self.right_column()[0],
            Spot::Place(_) => Spot::Shutdown,
            Spot::Shutdown if self.shape == Shape::Onyx => Spot::Lock,
            Spot::Shutdown | Spot::Lock => Spot::ShutdownArrow,
            _ => Spot::Search,
        };
        if next == Spot::Search {
            self.hot = None;
            self.lit = None;
            self.focus = Spot::Search;
        } else {
            self.light(next);
        }
        Event::Redraw
    }

    fn enter(&mut self) -> Event {
        let target = match self.mode {
            Mode::Search => match self.lit() {
                Some(s @ (Spot::Result(..) | Spot::SeeMore)) => Some(s),
                _ if self.focus != Spot::Search => Some(self.focus),
                _ => self.first_result(),
            },
            _ => self.lit().or(Some(self.focus)),
        };
        match target {
            Some(Spot::Search) | None => Event::None,
            Some(s) => self.activate(s),
        }
    }

    fn escape(&mut self) -> Event {
        match self.mode {
            Mode::Search if !self.query().is_empty() => self.clear_query(),
            Mode::Search => {
                self.set_mode(self.before_search);
                Event::Redraw
            }
            Mode::Programs => {
                self.set_mode(Mode::Home);
                self.light(Spot::AllPrograms);
                Event::Redraw
            }
            Mode::Jump(i) => {
                self.set_mode(Mode::Home);
                self.light(Spot::Program(i));
                Event::Redraw
            }
            Mode::Home => Event::Close,
        }
    }

    fn activate(&mut self, s: Spot) -> Event {
        match s {
            Spot::AllPrograms if self.shape == Shape::Blue => Event::Activate(s),
            Spot::AllPrograms => {
                let to = if self.mode == Mode::Programs {
                    Mode::Home
                } else {
                    Mode::Programs
                };
                self.set_mode(to);
                Event::Redraw
            }
            Spot::Tree(i) if matches!(self.tree.get(i), Some(TreeRow::Folder { .. })) => {
                self.toggle_folder(i);
                Event::Redraw
            }
            Spot::Search => {
                self.focus = Spot::Search;
                self.lit = None;
                Event::Redraw
            }
            Spot::Clear => self.clear_query(),
            Spot::Jump(k) if k >= self.jump_len() => Event::None,
            Spot::Result(g, r) if self.results.get(g).is_none_or(|g| r >= g.rows.len()) => {
                Event::None
            }
            _ => Event::Activate(s),
        }
    }
}

/// The Blue menu's keys: the arrows walk and cross the columns and bottom band, Tab steps between
/// them, a letter jumps.
impl StartPanel {
    fn blue_key(&mut self, k: Key) -> Event {
        match k {
            Key::Char(EditKey::Insert(s)) => match s.chars().next() {
                Some(c) if !c.is_control() && !c.is_whitespace() => self.letter(c),
                _ => Event::None,
            },
            Key::Char(_) => Event::None,
            Key::Up => self.walk(Step::By(-1)),
            Key::Down => self.walk(Step::By(1)),
            Key::Home => self.walk(Step::First),
            Key::End => self.walk(Step::Last),
            Key::Left => self.blue_left(),
            Key::Right => self.blue_right(),
            Key::Tab => self.blue_tab(),
            Key::Enter => self.enter(),
            Key::Escape => self.escape(),
            Key::Menu => match self.lit() {
                Some(s) if self.has_context(s) => Event::Context(s),
                _ => Event::None,
            },
        }
    }

    /// Every row a letter can reach, top to bottom, left column first.
    fn rows_in_order(&self) -> Vec<Spot> {
        let mut v = self.left_column();
        v.extend(self.right_column());
        v
    }

    /// The letter that jumps to row `s`: its first letter. Log Off and Turn Off take none.
    fn jump_letter(&self, s: Spot) -> Option<char> {
        let first = |l: &str| l.chars().next();
        match s {
            Spot::Program(i) => self.program(i).and_then(|r| first(&r.name)),
            Spot::AllPrograms => first(&all_programs()),
            Spot::Place(i) => self.places.get(i).and_then(|p| first(&p.label)),
            _ => None,
        }
    }

    /// The rows whose jump letter is `c`, in [`Self::rows_in_order`].
    fn letter_rows(&self, c: char) -> Vec<Spot> {
        let low: Vec<char> = c.to_lowercase().collect();
        self.rows_in_order()
            .into_iter()
            .filter(|&s| {
                self.jump_letter(s)
                    .is_some_and(|f| f.to_lowercase().eq(low.iter().copied()))
            })
            .collect()
    }

    /// Blue: whether typing `c` lights or runs a row.
    pub fn takes_letter(&self, c: char) -> bool {
        !self.letter_rows(c).is_empty()
    }

    /// The rows whose jump letter is `c`: the one row runs; with more, the next one after the
    /// lit row lights, wrapping round.
    fn letter(&mut self, c: char) -> Event {
        let hits = self.letter_rows(c);
        match hits.as_slice() {
            [] => Event::None,
            &[only] => {
                self.light(only);
                self.activate(only)
            }
            _ => {
                let at = self.lit().and_then(|l| hits.iter().position(|&h| h == l));
                let next = at.map_or(0, |k| (k + 1) % hits.len());
                self.light(hits[next]);
                Event::Redraw
            }
        }
    }

    fn blue_right(&mut self) -> Event {
        match self.lit() {
            Some(s @ Spot::AllPrograms) => return self.activate(s),
            Some(s @ Spot::Place(i)) if self.places.get(i).is_some_and(|p| p.submenu) => {
                return Event::Activate(s);
            }
            Some(Spot::Place(_)) => self.light(Spot::LogOff),
            Some(Spot::LogOff) => self.light(Spot::Shutdown),
            Some(Spot::Shutdown) => return Event::None,
            _ => match self.right_column().first() {
                Some(&s) => self.light(s),
                None => return Event::None,
            },
        }
        Event::Redraw
    }

    fn blue_left(&mut self) -> Event {
        let to = match self.lit() {
            Some(Spot::Shutdown) => Some(Spot::LogOff),
            Some(Spot::LogOff) => self.left_column().last().copied(),
            Some(Spot::Place(_)) => self.left_column().first().copied(),
            _ => None,
        };
        match to {
            Some(s) => {
                self.light(s);
                Event::Redraw
            }
            None => Event::None,
        }
    }

    fn blue_tab(&mut self) -> Event {
        let left = self.left_column().first().copied();
        let places = self.right_column().first().copied();
        let next = match self.lit() {
            Some(Spot::Program(_) | Spot::AllPrograms) => places,
            Some(Spot::Place(_)) => Some(Spot::LogOff),
            Some(Spot::LogOff) => Some(Spot::Shutdown),
            _ => left,
        };
        match next {
            Some(s) => {
                self.light(s);
                Event::Redraw
            }
            None => Event::None,
        }
    }
}

#[cfg(test)]
mod grow_tests;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn prow(name: &str, jump: bool) -> ProgramRow {
        ProgramRow {
            detail: None,
            name: name.into(),
            icon: None,
            jump,
            new_pin: false,
        }
    }

    pub(crate) fn place(label: &str) -> PlaceRow {
        PlaceRow {
            label: label.into(),
            picture: None,
            rule_before: false,
            submenu: false,
            context: false,
        }
    }

    /// A jump section `title` listing `names`.
    pub(crate) fn section(title: &str, names: &[&str]) -> ResultGroup {
        ResultGroup {
            title: title.into(),
            rows: names.iter().map(|n| row(n)).collect(),
        }
    }

    pub(crate) fn row(name: &str) -> ResultRow {
        ResultRow {
            name: name.into(),
            ..ResultRow::default()
        }
    }

    fn typed(s: &str) -> Key {
        Key::Char(EditKey::Insert(s.into()))
    }

    fn folder(name: &str) -> TreeRow {
        TreeRow::Folder {
            name: name.into(),
            open: false,
            icon: None,
        }
    }

    fn app(name: &str, depth: u8) -> TreeRow {
        TreeRow::App {
            name: name.into(),
            icon: None,
            depth,
        }
    }

    #[test]
    fn typing_searches_and_escape_unwinds() {
        let mut p = StartPanel::new();
        assert_eq!(p.mode(), Mode::Home);
        assert_eq!(p.focus(), Spot::Search);
        assert_eq!(p.key(typed("no")), Event::QueryChanged);
        assert_eq!(p.mode(), Mode::Search);
        assert_eq!(p.key(Key::Escape), Event::QueryChanged);
        assert_eq!((p.mode(), p.query()), (Mode::Home, ""));
        assert_eq!(p.key(Key::Escape), Event::Close);
    }

    #[test]
    fn an_emptied_query_goes_back_to_the_tree() {
        let mut p = StartPanel::new();
        p.set_mode(Mode::Programs);
        p.key(typed("n"));
        assert_eq!(p.mode(), Mode::Search);
        assert_eq!(
            p.key(Key::Char(EditKey::Backspace { word: false })),
            Event::QueryChanged
        );
        assert_eq!(p.mode(), Mode::Programs);
        assert_eq!(p.paste("x"), Event::QueryChanged);
        assert_eq!((p.mode(), p.query()), (Mode::Search, "x"));
        assert_eq!(
            p.press(Spot::Clear, Button::Left),
            Event::QueryChanged,
            "the clear button empties the field"
        );
        assert_eq!((p.mode(), p.query()), (Mode::Programs, ""));
    }

    #[test]
    fn escape_from_the_tree_or_a_jump_list_goes_home() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.set_mode(Mode::Programs);
        assert_eq!(p.key(Key::Escape), Event::Redraw);
        assert_eq!(p.mode(), Mode::Home);
        assert_eq!(
            p.lit(),
            Some(Spot::AllPrograms),
            "Back lands on All Programs"
        );
        p.set_mode(Mode::Jump(0));
        assert_eq!(p.key(Key::Escape), Event::Redraw);
        assert_eq!((p.mode(), p.lit()), (Mode::Home, Some(Spot::Program(0))));
        assert_eq!(p.key(Key::Escape), Event::Close);
    }

    #[test]
    fn enter_in_search_runs_the_first_result() {
        let mut p = StartPanel::new();
        p.key(typed("pa"));
        p.set_results(vec![ResultGroup {
            title: "Programs".into(),
            rows: vec![row("Paint"), row("Pager")],
        }]);
        assert_eq!(p.lit(), Some(Spot::Result(0, 0)), "the first result is lit");
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Result(0, 0)));
    }

    #[test]
    fn down_skips_the_results_cut_off_above_see_more_results() {
        let mut p = StartPanel::new();
        p.key(typed("r"));
        let full = || ResultGroup {
            title: "G".into(),
            rows: (0..8).map(|k| row(&format!("r{k}"))).collect(),
        };
        p.set_results(vec![full(), full()]);
        for _ in 0..13 {
            p.key(Key::Down);
        }
        assert_eq!(p.lit(), Some(Spot::Result(1, 5)), "the last row shown");
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::SeeMore));
    }

    #[test]
    fn see_more_results_ends_the_walk_and_enter_on_it_asks_the_host() {
        let mut p = StartPanel::new();
        p.key(typed("no"));
        p.set_results(vec![ResultGroup {
            title: "Programs (1)".into(),
            rows: vec![row("Notepad")],
        }]);
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::SeeMore));
        assert_eq!(p.key(Key::Down), Event::Redraw);
        assert_eq!(p.lit(), Some(Spot::SeeMore), "the walk stops there");
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::SeeMore));
        p.set_results(Vec::new());
        p.key(Key::Down);
        assert_eq!(
            p.lit(),
            Some(Spot::SeeMore),
            "with nothing found it is the one row"
        );
    }

    #[test]
    fn down_walks_the_results_across_groups_and_enter_runs_the_lit_one() {
        let mut p = StartPanel::new();
        p.key(typed("no"));
        p.set_results(vec![
            ResultGroup {
                title: "Programs (1)".into(),
                rows: vec![row("Notepad")],
            },
            ResultGroup {
                title: "Files (2)".into(),
                rows: vec![row("notes.txt"), row("north.png")],
            },
        ]);
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::Result(1, 0)));
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Result(1, 0)));
        p.set_results(vec![ResultGroup {
            title: "Programs (1)".into(),
            rows: vec![row("Notepad")],
        }]);
        assert_eq!(p.lit(), Some(Spot::Result(0, 0)), "a gone result gives way");
    }

    fn named(title: &str, rows: &[&str]) -> ResultGroup {
        ResultGroup {
            title: title.into(),
            rows: rows.iter().map(|n| row(n)).collect(),
        }
    }

    #[test]
    fn a_section_that_fills_above_the_lit_result_leaves_its_row_lit() {
        let mut p = StartPanel::new();
        p.key(typed("no"));
        p.set_results(vec![
            named("Programs (1)", &["Notepad"]),
            named("Contacts (1)", &["Nora"]),
        ]);
        p.key(Key::Down);
        p.relist_results(
            vec![
                named("Programs (1)", &["Notepad"]),
                named("Files (1)", &["notes.txt"]),
                named("Contacts (1)", &["Nora"]),
            ],
            |g, i| (g == 1).then_some((2, i)),
        );
        assert_eq!(p.lit(), Some(Spot::Result(2, 0)));
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Result(2, 0)));
    }

    #[test]
    fn a_relisted_result_keeps_the_light_only_while_it_is_shown() {
        let lit_after = |rows: usize, to: Option<(usize, usize)>| {
            let names: Vec<String> = (0..rows).map(|k| format!("r{k}")).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let full = || vec![named("Files", &names), named("Contacts", &names)];
            let mut p = StartPanel::new();
            p.key(typed("r"));
            p.set_results(full());
            p.key(Key::Down);
            p.pointer(Some(Spot::Result(0, 0)));
            p.relist_results(full(), |_, _| Some((0, 1)));
            assert_eq!(p.hot(), Some(Spot::Result(0, 0)), "the same rows");
            let turned = full().into_iter().map(|mut g| {
                g.rows.reverse();
                g
            });
            p.relist_results(turned.collect(), |_, _| to);
            assert_eq!(p.hot(), None, "the pointer's row waits for a motion");
            p.lit()
        };
        let first = Some(Spot::Result(0, 0));
        assert_eq!(
            lit_after(3, Some((0, 2))),
            Some(Spot::Result(0, 2)),
            "its own section in another order"
        );
        assert_eq!(lit_after(3, None), first, "a row that is gone");
        assert_eq!(lit_after(8, Some((1, 7))), first, "a row cut off below");
    }

    #[test]
    fn a_group_keeps_eight_results_at_most() {
        let mut p = StartPanel::new();
        p.set_results(vec![ResultGroup {
            title: "Files".into(),
            rows: (0..12).map(|k| row(&format!("f{k}"))).collect(),
        }]);
        assert_eq!(p.results[0].rows.len(), MAX_RESULTS);
    }

    #[test]
    fn a_drop_on_the_search_field_replaces_the_query_and_searches() {
        let mut p = StartPanel::new();
        p.paste("old");
        assert_eq!(p.drop_query("notes\nmore"), Event::QueryChanged);
        assert_eq!((p.mode(), p.query()), (Mode::Search, "notes"));
        assert_eq!(p.edit().caret(), 5);
        assert_eq!(p.drop_query("\u{7}"), Event::None, "nothing to drop");
        assert_eq!(p.query(), "notes");
    }

    #[test]
    fn in_search_the_bare_arrows_move_the_caret() {
        let mut p = StartPanel::new();
        p.key(typed("ab"));
        assert_eq!(p.key(Key::Left), Event::Redraw);
        assert_eq!(p.edit().caret(), 1);
        assert_eq!(p.key(Key::Home), Event::Redraw);
        assert_eq!(p.edit().caret(), 0);
        assert_eq!(p.mode(), Mode::Search);
    }

    #[test]
    fn hovering_all_programs_opens_the_tree_after_the_delay() {
        let mut p = StartPanel::new();
        assert_eq!(
            p.pointer(Some(Spot::AllPrograms)),
            Event::ArmHover(Spot::AllPrograms)
        );
        assert_eq!(p.hover_fired(Spot::AllPrograms), Event::Redraw);
        assert_eq!(p.mode(), Mode::Programs);
        assert_eq!(
            p.pointer(Some(Spot::Search)),
            Event::Redraw,
            "Back arms nothing"
        );
        assert_eq!(p.pointer(Some(Spot::AllPrograms)), Event::Redraw);
    }

    #[test]
    fn typing_over_a_hot_program_lights_the_first_result() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", false)];
        p.pointer(Some(Spot::Program(0)));
        p.key(typed("no"));
        p.set_results(vec![ResultGroup {
            title: "Programs (1)".into(),
            rows: vec![row("Notepad")],
        }]);
        assert_eq!(p.lit(), Some(Spot::Result(0, 0)));
        let two = || {
            vec![ResultGroup {
                title: "Programs (2)".into(),
                rows: vec![row("Notepad"), row("Notes")],
            }]
        };
        p.set_results(two());
        p.pointer(Some(Spot::Result(0, 1)));
        p.key(typed("t"));
        p.set_results(two());
        assert_eq!(
            p.lit(),
            Some(Spot::Result(0, 0)),
            "each letter leads back to the first result, off the row under a resting pointer"
        );
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Result(0, 0)));
        p.pointer(Some(Spot::Result(0, 0)));
        p.key(Key::Escape);
        assert_eq!(
            (p.mode(), p.hot()),
            (Mode::Home, None),
            "the result is gone"
        );
    }

    #[test]
    fn a_scroll_drops_the_hot_tree_row() {
        let mut p = StartPanel::new();
        p.tree = (0..30).map(|k| app(&format!("App {k}"), 0)).collect();
        p.set_mode(Mode::Programs);
        p.pointer(Some(Spot::Tree(4)));
        assert_eq!(p.scroll_tree(3), Event::Redraw);
        assert_eq!(p.hot(), None);
    }

    #[test]
    fn a_stale_hover_does_nothing() {
        let mut p = StartPanel::new();
        p.pointer(Some(Spot::AllPrograms));
        p.pointer(Some(Spot::Place(0)));
        assert_eq!(p.hover_fired(Spot::AllPrograms), Event::None);
        assert_eq!(p.mode(), Mode::Home);
    }

    #[test]
    fn hovering_a_row_with_a_jump_list_opens_it_and_keeps_it_over_the_list() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true), prow("Paint", false)];
        assert_eq!(
            p.pointer(Some(Spot::Program(1))),
            Event::Redraw,
            "no jump list, nothing to arm"
        );
        assert_eq!(
            p.pointer(Some(Spot::Program(0))),
            Event::ArmHover(Spot::Program(0))
        );
        assert_eq!(p.hover_fired(Spot::Program(0)), Event::Redraw);
        assert_eq!(p.mode(), Mode::Jump(0));
        // On the way to the list the pointer crosses another row; the
        // list stays open once it arrives.
        assert_eq!(
            p.pointer(Some(Spot::Program(1))),
            Event::ArmHover(Spot::Program(1))
        );
        assert_eq!(p.pointer(Some(Spot::Jump(2))), Event::Redraw);
        assert_eq!(p.hover_fired(Spot::Program(1)), Event::None);
        assert_eq!(p.mode(), Mode::Jump(0));
        assert_eq!(p.lit(), Some(Spot::Jump(2)));
        p.pointer(Some(Spot::Program(1)));
        assert_eq!(p.hover_fired(Spot::Program(1)), Event::Redraw);
        assert_eq!(p.mode(), Mode::Home);
    }

    #[test]
    fn a_press_on_a_rows_arrow_opens_its_jump_list_and_keeps_it_open() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true), prow("Paint", false)];
        assert_eq!(p.press_arrow(1), Event::None, "no jump list");
        assert_eq!(p.mode(), Mode::Home);
        assert_eq!(p.press_arrow(0), Event::Redraw);
        assert_eq!(p.mode(), Mode::Jump(0));
        assert_eq!(p.press_arrow(0), Event::None, "already open");
        assert_eq!(p.mode(), Mode::Jump(0));
    }

    #[test]
    fn hovering_the_arrow_opens_the_shut_down_options() {
        let mut p = StartPanel::new();
        assert_eq!(
            p.pointer(Some(Spot::ShutdownArrow)),
            Event::ArmHover(Spot::ShutdownArrow)
        );
        assert_eq!(
            p.hover_fired(Spot::ShutdownArrow),
            Event::Activate(Spot::ShutdownArrow)
        );
        assert_eq!(p.pointer(Some(Spot::ShutdownArrow)), Event::None, "no move");
    }

    #[test]
    fn right_on_a_program_with_recent_files_opens_its_jump_list() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::Program(0)));
        assert_eq!(p.key(Key::Right), Event::Redraw);
        assert_eq!(p.mode(), Mode::Jump(0));
        assert_eq!(p.lit(), Some(Spot::Jump(0)));
        assert_eq!(p.key(Key::Left), Event::Redraw);
        assert_eq!((p.mode(), p.lit()), (Mode::Home, Some(Spot::Program(0))));
    }

    #[test]
    fn the_keys_walk_from_the_recent_files_on_into_the_tasks_and_enter_runs_one() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Mail", true)];
        p.jump = vec![
            section("Recent", &["a.eml"]),
            section("Tasks", &["Write Message", "Address Book"]),
        ];
        p.key(Key::Down);
        p.key(Key::Right);
        assert_eq!(p.lit(), Some(Spot::Jump(0)));
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::Jump(1)), "the first task");
        assert_eq!(
            p.jump_row(1).map(|r| r.name.as_str()),
            Some("Write Message")
        );
        p.key(Key::End);
        assert_eq!(p.lit(), Some(Spot::Jump(2)));
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Jump(2)));
        p.key(Key::Home);
        assert_eq!(p.lit(), Some(Spot::Jump(0)));

        p.relist_jump(
            vec![section("Recent", &[]), section("Tasks", &["Write Message"])],
            |_| None,
        );
        p.key(Key::Left);
        p.key(Key::Right);
        assert_eq!(
            (p.mode(), p.lit()),
            (Mode::Jump(0), Some(Spot::Jump(0))),
            "with no recent files Right lights the first task"
        );
    }

    #[test]
    fn a_relisted_jump_list_keeps_the_light_on_its_file_and_an_emptied_list_goes_home() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.jump = vec![section("Recent", &["a.txt", "b.txt"])];
        p.key(Key::Down);
        p.key(Key::Right);
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::Jump(1)));
        p.relist_jump(
            vec![section("Recent", &["new.txt", "a.txt", "b.txt"])],
            |k| Some(k + 1),
        );
        assert_eq!(p.lit(), Some(Spot::Jump(2)), "b.txt kept the light");
        p.relist_jump(vec![section("Recent", &["new.txt"])], |_| None);
        assert_eq!(p.lit(), Some(Spot::Jump(0)), "no row left below: the last");
        p.relist_jump(Vec::new(), |_| None);
        assert_eq!((p.mode(), p.lit()), (Mode::Home, Some(Spot::Program(0))));
    }

    #[test]
    fn relisted_places_keep_the_focus_light_hot_spot_and_picture_on_their_rows() {
        let names = |n: &[&str]| n.iter().map(|s| place(s)).collect::<Vec<_>>();
        let relist = |p: &mut StartPanel, old: &[&str], new: &[&str]| {
            p.relist_places(names(new), |i| {
                crate::selection::follow(old, new, i, |_| true)
            })
        };
        let mut p = StartPanel::new();
        let all = ["Home", "Documents", "Pictures", "Music", "Recent Items"];
        p.places = names(&all);
        p.key(Key::Right);
        p.key(Key::Down);
        p.key(Key::Down);
        p.key(Key::Down);
        p.pointer(Some(Spot::Place(1)));
        assert_eq!(p.focus(), Spot::Place(3));
        assert_eq!(p.picture(), Some(1), "the hot spot pictures Documents");

        let no_pictures = ["Home", "Documents", "Music", "Recent Items"];
        relist(&mut p, &all, &no_pictures);
        assert_eq!(p.focus(), Spot::Place(2), "Music kept the focus");
        assert_eq!(p.hot(), Some(Spot::Place(1)), "Documents kept the hot spot");
        assert_eq!(p.picture(), Some(1));

        let no_documents = ["Home", "Music", "Recent Items"];
        relist(&mut p, &no_pictures, &no_documents);
        assert_eq!(
            p.hot(),
            Some(Spot::Place(1)),
            "the next row took the hot spot"
        );
        assert_eq!(p.picture(), Some(1), "and the picture");
        p.pointer(None);
        assert_eq!(p.lit(), Some(Spot::Place(1)), "Music kept the light");

        relist(&mut p, &no_documents, &["Home", "Recent Items"]);
        assert_eq!((p.focus(), p.lit()), (Spot::Place(1), Some(Spot::Place(1))));
        assert_eq!(p.picture(), Some(1), "the next row, Recent Items");
        relist(&mut p, &["Home", "Recent Items"], &["Home"]);
        assert_eq!(p.focus(), Spot::Place(0), "no row below: the one before");
        assert_eq!(p.picture(), Some(0));
    }

    #[test]
    fn up_and_down_walk_the_programs_then_all_programs_with_typing_kept_in_the_field() {
        let mut p = StartPanel::new();
        p.pinned = vec![prow("Explorer", false)];
        p.frequent = vec![prow("Notepad", false)];
        assert_eq!(p.key(Key::Up), Event::Redraw);
        assert_eq!(p.lit(), Some(Spot::AllPrograms), "Up from the field");
        p.key(Key::Home);
        assert_eq!(p.lit(), Some(Spot::Program(0)));
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::Program(1)));
        assert_eq!(p.focus(), Spot::Search);
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Program(1)));
        p.key(Key::Down);
        p.key(Key::Down);
        assert_eq!(
            p.lit(),
            Some(Spot::AllPrograms),
            "the walk stops at the end"
        );
        assert_eq!(p.key(Key::Enter), Event::Redraw);
        assert_eq!(p.mode(), Mode::Programs);
    }

    #[test]
    fn right_on_all_programs_enters_the_tree_on_its_first_row() {
        let mut p = StartPanel::new();
        p.tree = vec![folder("Graphics"), app("Paint", 1)];
        p.key(Key::Up);
        assert_eq!(p.key(Key::Right), Event::Redraw);
        assert_eq!((p.mode(), p.lit()), (Mode::Programs, Some(Spot::Tree(0))));
    }

    #[test]
    fn the_picture_keeps_the_last_place_until_another_spot_lights() {
        let mut p = StartPanel::new();
        p.places = vec![place("Documents"), place("Music")];
        assert_eq!(p.picture(), None, "the user picture");
        p.pointer(Some(Spot::Place(1)));
        assert_eq!(p.picture(), Some(1));
        p.pointer(None);
        assert_eq!(p.picture(), Some(1), "a rule or a gap keeps Music's");
        p.pointer(Some(Spot::Shutdown));
        assert_eq!(p.picture(), None, "Shut down brings the user picture back");
        p.key(Key::Tab);
        assert_eq!(p.picture(), Some(0), "the keyboard's place too");
        p.pointer(Some(Spot::Program(0)));
        assert_eq!(p.picture(), None, "a program row");
    }

    #[test]
    fn a_click_on_the_user_picture_activates_it() {
        let mut p = StartPanel::new();
        let l = layout::layout(&p);
        let r = l.rect(Spot::Picture).expect("Home shows the picture");
        let at = layout::hit(&l, r.x + r.width / 2, r.y + r.height / 2);
        assert_eq!(at, Some(Spot::Picture));
        assert_eq!(
            p.press(Spot::Picture, Button::Left),
            Event::Activate(Spot::Picture)
        );
        assert_eq!(p.press(Spot::Picture, Button::Right), Event::None);
    }

    #[test]
    fn a_readers_focus_moves_the_keyboard_without_running_anything() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.places = vec![place("Documents")];
        assert_eq!(p.focus_on(Spot::Shutdown), Event::Redraw);
        assert_eq!((p.focus(), p.lit()), (Spot::Shutdown, Some(Spot::Shutdown)));
        assert_eq!(p.key(Key::Tab), Event::Redraw);
        assert_eq!(p.focus(), Spot::ShutdownArrow, "Tab goes on from there");
        assert_eq!(p.focus_on(Spot::Program(0)), Event::Redraw);
        assert_eq!((p.focus(), p.lit()), (Spot::Search, Some(Spot::Program(0))));
        assert_eq!(p.mode(), Mode::Home, "the jump list stays shut");
        assert_eq!(p.focus_on(Spot::Program(0)), Event::None);
        assert_eq!(p.focus_on(Spot::Picture), Event::None);
        assert_eq!(p.focus_on(Spot::Search), Event::Redraw);
        assert_eq!((p.focus(), p.lit()), (Spot::Search, None));
    }

    #[test]
    fn tab_goes_to_the_places_then_shut_down_its_arrow_and_back() {
        let mut p = StartPanel::new();
        p.places = vec![place("Documents"), place("Music")];
        p.key(Key::Tab);
        assert_eq!((p.focus(), p.lit()), (Spot::Place(0), Some(Spot::Place(0))));
        p.key(Key::Down);
        assert_eq!(p.focus(), Spot::Place(1));
        p.key(Key::Tab);
        assert_eq!(p.focus(), Spot::Shutdown);
        p.key(Key::Tab);
        assert_eq!(p.focus(), Spot::ShutdownArrow);
        assert_eq!(
            p.key(Key::Enter),
            Event::Activate(Spot::ShutdownArrow),
            "Enter opens the options"
        );
        p.key(Key::Tab);
        assert_eq!((p.focus(), p.lit()), (Spot::Search, None));
    }

    #[test]
    fn right_from_the_field_walks_to_the_places_and_shut_down() {
        let mut p = StartPanel::new();
        p.places = vec![place("Documents")];
        p.key(Key::Right);
        assert_eq!(p.focus(), Spot::Place(0));
        p.key(Key::Down);
        assert_eq!(p.focus(), Spot::Shutdown);
        p.key(Key::Right);
        assert_eq!(p.focus(), Spot::ShutdownArrow);
        p.key(Key::Left);
        assert_eq!(p.focus(), Spot::Shutdown);
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Shutdown));
        p.key(Key::Left);
        assert_eq!(p.focus(), Spot::Search, "back to the left pane");
        assert_eq!(p.lit(), Some(Spot::AllPrograms));
    }

    #[test]
    fn typing_on_a_place_takes_the_keyboard_back_to_the_field() {
        let mut p = StartPanel::new();
        p.places = vec![place("Documents")];
        p.key(Key::Tab);
        assert_eq!(p.key(typed("n")), Event::QueryChanged);
        assert_eq!(p.focus(), Spot::Search);
    }

    #[test]
    fn a_right_click_opens_a_context_menu_on_program_rows_and_places_with_one() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", false)];
        let documents = PlaceRow {
            context: true,
            ..place("Documents")
        };
        p.places = vec![documents, place("Run...")];
        p.tree = vec![folder("Graphics"), app("Paint", 1)];
        for s in [
            Spot::Program(0),
            Spot::Tree(1),
            Spot::Result(0, 0),
            Spot::Place(0),
        ] {
            assert_eq!(p.press(s, Button::Right), Event::Context(s));
        }
        for s in [
            Spot::Place(1),
            Spot::Tree(0),
            Spot::AllPrograms,
            Spot::Shutdown,
            Spot::Jump(0),
        ] {
            assert_eq!(p.press(s, Button::Right), Event::None, "{s:?}");
        }
        p.jump = vec![ResultGroup {
            title: "Recent".into(),
            rows: vec![row("a.txt"), row("New Window")],
        }];
        p.jump_files = 1;
        p.set_mode(Mode::Jump(0));
        assert_eq!(
            p.press(Spot::Jump(0), Button::Right),
            Event::Context(Spot::Jump(0)),
            "a file"
        );
        assert_eq!(p.press(Spot::Jump(1), Button::Right), Event::None, "a task");
        p.set_mode(Mode::Home);
        p.key(Key::Down);
        assert_eq!(p.key(Key::Menu), Event::Context(Spot::Program(0)));
        p.lit = Some(Spot::Place(0));
        assert_eq!(p.key(Key::Menu), Event::Context(Spot::Place(0)));
        p.lit = Some(Spot::Place(1));
        assert_eq!(p.key(Key::Menu), Event::None, "a place without a menu");
    }

    #[test]
    fn a_click_runs_rows_and_toggles_all_programs_and_folders_in_place() {
        let mut p = StartPanel::new();
        p.frequent = vec![prow("Notepad", true)];
        p.tree = vec![folder("Graphics"), app("Paint", 1)];
        assert_eq!(
            p.press(Spot::Program(0), Button::Left),
            Event::Activate(Spot::Program(0))
        );
        assert_eq!(p.press(Spot::AllPrograms, Button::Left), Event::Redraw);
        assert_eq!(p.mode(), Mode::Programs);
        assert_eq!(p.press(Spot::Tree(0), Button::Left), Event::Redraw);
        assert_eq!(p.tree_rows(), [0, 1], "the folder opened");
        assert_eq!(
            p.press(Spot::Tree(1), Button::Left),
            Event::Activate(Spot::Tree(1))
        );
        assert_eq!(p.press(Spot::AllPrograms, Button::Left), Event::Redraw);
        assert_eq!(p.mode(), Mode::Home, "Back");
        assert_eq!(
            p.press(Spot::Jump(0), Button::Left),
            Event::None,
            "no jump row"
        );
    }

    #[test]
    fn closed_folders_hide_their_apps_and_a_hidden_lit_row_gives_way_to_its_folder() {
        let mut p = StartPanel::new();
        p.tree = vec![
            app("Terminal", 0),
            folder("Graphics"),
            app("Paint", 1),
            app("Gimp", 1),
            folder("Office"),
            app("Writer", 1),
        ];
        assert_eq!(p.tree_rows(), [0, 1, 4]);
        p.toggle_folder(1);
        assert_eq!(p.tree_rows(), [0, 1, 2, 3, 4]);
        p.set_mode(Mode::Programs);
        p.key(Key::Down);
        p.key(Key::Down);
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::Tree(2)));
        assert_eq!(p.key(Key::Left), Event::Redraw);
        assert_eq!(
            p.lit(),
            Some(Spot::Tree(1)),
            "Left from an app to its folder"
        );
        p.key(Key::Down);
        p.toggle_folder(1);
        assert_eq!(p.tree_rows(), [0, 1, 4]);
        assert_eq!(p.lit(), Some(Spot::Tree(1)));
        p.key(Key::Right);
        assert_eq!(
            p.tree_rows(),
            [0, 1, 2, 3, 4],
            "Right opens a closed folder"
        );
        p.key(Key::Left);
        assert_eq!(p.tree_rows(), [0, 1, 4], "Left closes an open one");
    }

    #[test]
    fn the_tree_scrolls_to_keep_the_lit_row_shown() {
        let mut p = StartPanel::new();
        p.tree = (0..30).map(|k| app(&format!("App {k}"), 0)).collect();
        p.set_mode(Mode::Programs);
        let cap = layout::tree_capacity(&p);
        assert!(cap < 30);
        p.key(Key::Up);
        p.key(Key::Up);
        assert_eq!(p.lit(), Some(Spot::Tree(29)));
        assert_eq!(p.tree_top, 30 - cap, "the last row sits at the bottom");
        p.key(Key::Home);
        assert_eq!(p.tree_top, 0);
        assert_eq!(p.scroll_tree(3), Event::Redraw);
        assert_eq!(p.scroll_tree(100), Event::Redraw);
        assert_eq!(p.tree_top, 30 - cap, "scrolling stops at the last row");
        assert_eq!(p.scroll_tree(1), Event::None);
    }

    fn blue() -> StartPanel {
        let mut p = StartPanel::new();
        p.shape = Shape::Blue;
        p.pinned = vec![prow("Files", false)];
        p.frequent = vec![prow("Notepad", false), prow("Nautilus", false)];
        p.places = ["Documents", "Recent Items", "Computer"]
            .iter()
            .map(|&l| PlaceRow {
                submenu: l == "Recent Items",
                context: false,
                ..place(l)
            })
            .collect();
        p
    }

    #[test]
    fn a_blue_letter_cycles_its_rows_or_runs_the_only_one() {
        let mut p = blue();
        assert_eq!(p.key(typed("n")), Event::Redraw);
        assert_eq!(p.lit(), Some(Spot::Program(1)));
        assert_eq!(p.key(typed("N")), Event::Redraw);
        assert_eq!(p.lit(), Some(Spot::Program(2)), "the next N row");
        p.key(typed("n"));
        assert_eq!(p.lit(), Some(Spot::Program(1)), "round to the first");
        assert_eq!(p.key(typed("f")), Event::Activate(Spot::Program(0)));
        assert_eq!(p.key(typed("q")), Event::None);
        assert_eq!(p.mode(), Mode::Home, "typing never searches");
        assert_eq!(p.query(), "");
        assert!(p.takes_letter('N') && p.takes_letter('f'));
        assert!(!p.takes_letter('q'), "Q is no row's letter");
    }

    #[test]
    fn blue_log_off_and_turn_off_take_no_letter() {
        let mut p = blue();
        for c in ["l", "u", "t"] {
            assert_eq!(p.key(typed(c)), Event::None, "{c} runs no session row");
        }
        assert_eq!(p.lit(), None);
        assert!(!p.takes_letter('l') && !p.takes_letter('u'));
    }

    #[test]
    fn blue_arrows_cross_the_columns_and_reach_the_bottom_buttons() {
        let mut p = blue();
        p.key(Key::Down);
        assert_eq!(p.lit(), Some(Spot::Program(0)));
        p.key(Key::Right);
        assert_eq!(p.lit(), Some(Spot::Place(0)));
        p.key(Key::Right);
        assert_eq!(p.lit(), Some(Spot::LogOff));
        p.key(Key::Right);
        assert_eq!(p.lit(), Some(Spot::Shutdown));
        assert_eq!(p.key(Key::Right), Event::None);
        p.key(Key::Left);
        p.key(Key::Left);
        assert_eq!(p.lit(), Some(Spot::AllPrograms));
        p.key(Key::End);
        assert_eq!(p.lit(), Some(Spot::AllPrograms));
        assert_eq!(p.key(Key::Right), Event::Activate(Spot::AllPrograms));
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::AllPrograms));
        p.key(Key::Tab);
        assert_eq!(p.lit(), Some(Spot::Place(0)));
        p.key(Key::Down);
        assert_eq!(p.key(Key::Right), Event::Activate(Spot::Place(1)));
        p.key(Key::End);
        assert_eq!(p.lit(), Some(Spot::Shutdown), "the column ends at Turn Off");
        p.key(Key::Up);
        assert_eq!(p.lit(), Some(Spot::LogOff));
        assert_eq!(p.key(Key::Escape), Event::Close);
    }

    #[test]
    fn blue_all_programs_and_recent_items_open_after_the_hover_delay() {
        let mut p = blue();
        assert_eq!(
            p.pointer(Some(Spot::AllPrograms)),
            Event::ArmHover(Spot::AllPrograms)
        );
        assert_eq!(
            p.hover_fired(Spot::AllPrograms),
            Event::Activate(Spot::AllPrograms)
        );
        assert_eq!(p.mode(), Mode::Home, "no tree in place");
        assert_eq!(
            p.press(Spot::AllPrograms, Button::Left),
            Event::Activate(Spot::AllPrograms)
        );
        assert_eq!(
            p.pointer(Some(Spot::Place(1))),
            Event::ArmHover(Spot::Place(1))
        );
        assert_eq!(
            p.hover_fired(Spot::Place(1)),
            Event::Activate(Spot::Place(1))
        );
        assert_eq!(p.pointer(Some(Spot::Place(0))), Event::Redraw);
        assert_eq!(
            p.hover_fired(Spot::Place(1)),
            Event::None,
            "the pointer left"
        );
    }

    fn onyx() -> StartPanel {
        let mut p = StartPanel::new();
        p.shape = Shape::Onyx;
        p.frequent = vec![prow("Notepad", false)];
        p.places = vec![place("Documents"), place("Computer")];
        p
    }

    #[test]
    fn onyx_tabs_and_arrows_through_power_lock_and_the_arrow() {
        let mut p = onyx();
        let mut stops = Vec::new();
        for _ in 0..5 {
            p.key(Key::Tab);
            stops.push(p.focus());
        }
        assert_eq!(
            stops,
            [
                Spot::Place(0),
                Spot::Shutdown,
                Spot::Lock,
                Spot::ShutdownArrow,
                Spot::Search
            ]
        );
        p.focus_on(Spot::Shutdown);
        p.key(Key::Right);
        assert_eq!(p.lit(), Some(Spot::Lock));
        p.key(Key::Right);
        assert_eq!(p.lit(), Some(Spot::ShutdownArrow));
        p.key(Key::Left);
        assert_eq!(p.lit(), Some(Spot::Lock));
        p.key(Key::Up);
        assert_eq!(
            p.lit(),
            Some(Spot::Place(1)),
            "up from the buttons to the last place"
        );
        p.focus_on(Spot::Lock);
        assert_eq!(p.key(Key::Enter), Event::Activate(Spot::Lock));
    }

    #[test]
    fn onyx_opens_its_arrow_on_a_click_only_and_keeps_its_places_while_searching() {
        let mut p = onyx();
        assert_eq!(p.pointer(Some(Spot::ShutdownArrow)), Event::Redraw);
        let mut glass = StartPanel::new();
        assert_eq!(
            glass.pointer(Some(Spot::ShutdownArrow)),
            Event::ArmHover(Spot::ShutdownArrow)
        );
        p.key(Key::Char(EditKey::Insert("no".into())));
        assert_eq!(p.mode(), Mode::Search);
        p.key(Key::Tab);
        assert_eq!(
            p.focus(),
            Spot::Place(0),
            "Tab reaches the places in Search"
        );
    }

    #[test]
    fn onyxs_recent_items_opens_on_hover() {
        let mut p = onyx();
        p.places[1].submenu = true;
        assert_eq!(
            p.pointer(Some(Spot::Place(1))),
            Event::ArmHover(Spot::Place(1))
        );
        assert_eq!(
            p.hover_fired(Spot::Place(1)),
            Event::Activate(Spot::Place(1))
        );
    }
}
