use std::collections::HashMap;

use crate::access::{
    self, Tree,
    accesskit::{NodeId, Role},
};
use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H, draw_focus_ring, draw_label};
use crate::controls::grouplist::{self, GroupList, Row};
use crate::controls::metrics::ControlMetrics;
use crate::controls::scrollbar::ThumbDrag;
use crate::controls::{form, label_rect};
use crate::cues::Cues;
use crate::look::Paint;
use crate::look::widgets::{
    draw_button, draw_checkbox, draw_checkbox_disabled, draw_disabled_label, draw_group_box,
};
use crate::pointer::{Axis, Pointer};
use crate::raster::{Canvas, Rect};
use crate::style::Part;
use crate::text::{Align, TextRenderer, split_mnemonic, wrap_capped};

const ICON_AT: Rect = Rect::new(11, 11, 32, 32);
const ICON_GAP: i32 = 4;
const PROMPT_AT: Rect = Rect::new(54, 12, 327, LINE_H);
const FILE_AT: Rect = Rect::new(54, 38, 327, LINE_H);
const FILE_NAME_X: i32 = 90;
/// How much narrower a link is counted than drawn, so its lines still fit at another scale's glyph
/// widths.
const LINK_SLACK: i32 = 6;
/// Between the label of a link's host and the host.
const HOST_GAP: i32 = 4;
/// The most lines a link takes; a longer one ends in "...".
const LINK_LINES: i32 = 8;
const GROUP_R: Rect = Rect::new(9, 66, 368, 288);
const GROUP_LABEL: (i32, i32) = (18, 61);
const CHECK_AT: (i32, i32) = (27, 299);
const BROWSE_R: Rect = Rect::new(291, 320, BUTTON_W, BUTTON_H);
const OK_R: Rect = Rect::new(210, 363, BUTTON_W, BUTTON_H);
const CANCEL_R: Rect = Rect::new(291, 363, BUTTON_W, BUTTON_H);

pub const CLIENT: (i32, i32) = (390, 395);

/// The client's size with its text grown by `cm.text`.
pub fn client(cm: &ControlMetrics) -> (i32, i32) {
    cm.text.size(CLIENT)
}
pub fn title() -> String {
    tr!("openwith-title")
}
pub const ICON: &str = "system-run";
pub const PROGRAM_ICON: &str = "application-x-executable";
/// What the chooser picks a program for: the heading names it, and only a file or a link has
/// the "Always use" box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    #[default]
    File,
    /// A file no type or ending tells the kind of, so no choice of program can be kept for it.
    Untyped,
    Link,
    /// A program to start at log on.
    Startup,
}

impl Target {
    fn key(self) -> &'static str {
        match self {
            Target::File => "file",
            Target::Untyped => "untyped",
            Target::Link => "link",
            Target::Startup => "startup",
        }
    }
}

/// The heading over the programs.
pub fn prompt(target: Target) -> String {
    tr!("openwith-prompt", target = target.key())
}
pub fn recommended() -> String {
    tr!("openwith-recommended")
}
pub fn others() -> String {
    tr!("openwith-others")
}
pub fn group() -> String {
    tr!("openwith-group")
}
/// The check box under the programs.
pub fn always(target: Target) -> String {
    tr!("openwith-always", target = target.key())
}
pub fn browse() -> String {
    tr!("openwith-browse")
}
const FOLDER_ICON: &str = "folder";

pub(crate) const LIST: crate::raster::Rect = crate::raster::Rect::new(24, 81, 338, 210);
pub const ROWS: usize = ((LIST.height - 4) / grouplist::ROW_H) as usize;
/// The rows a list squeezed by [`OpenWith::room`] keeps.
const MIN_ROWS: i32 = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// A desktop-file id, or an absolute path for a Browse pick.
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    /// What tells it from another program of its name: its desktop-file id's stem, or the path.
    pub tell: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check {
    pub on: bool,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    List,
    Always,
    Browse,
    Ok,
    Cancel,
}

const TAB_ORDER: [Focus; 5] = [
    Focus::List,
    Focus::Always,
    Focus::Browse,
    Focus::Ok,
    Focus::Cancel,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    List(grouplist::Hit),
    Always,
    Browse,
    Ok,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub client: Rect,
    pub icon: Rect,
    pub prompt: Rect,
    /// Zero height when no file is named.
    pub file: Rect,
    pub group: Rect,
    pub group_label: Rect,
    pub list: grouplist::Layout,
    pub check: Rect,
    pub check_label: Rect,
    pub browse: Rect,
    pub ok: Rect,
    pub cancel: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    /// The host picks a program file and hands it to `add_program`.
    /// OK with this program picked; `always` is the box.
    Choose {
        id: String,
        always: bool,
    },
    Browse,
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenWith {
    pub file: String,
    /// The host a link leads to, on a line of its own under it, as a long link can hide it; empty
    /// for none.
    pub host: String,
    pub target: Target,
    pub list: GroupList<Program>,
    pub always: Check,
    pub browse_enabled: bool,
    pub focus: Focus,
    pointer: Pointer<Focus>,
    thumb: ThumbDrag,
    /// The list's rows in view at the last layout's text size: what the keys page and scroll by.
    rows: std::cell::Cell<usize>,
    /// The client height the box must fit in, at its text size: on a short screen the list gives
    /// up height, down to [`MIN_ROWS`] rows, and what lies under it moves up.
    pub room: Option<i32>,
}

/// A program's name with `tell` (what tells it from another program of its name, such as its
/// maker or its desktop-file id's stem) after it.
pub fn tagged(name: &str, tell: &str) -> String {
    tr!("openwith-same-name", name = name, tell = tell)
}

/// How a program was installed, when its desktop entry says: its tell next to a twin of its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Snap,
    Flatpak,
    AppImage,
}

impl Origin {
    /// The word [`tagged`] shows for a program installed this way.
    pub fn tell(self) -> String {
        match self {
            Origin::Snap => tr!("openwith-origin-snap"),
            Origin::Flatpak => tr!("openwith-origin-flatpak"),
            Origin::AppImage => tr!("openwith-origin-appimage"),
        }
    }
}

/// The names a list of `programs`, each `(name, tell)`, shows: a name listed more than once
/// [`tagged`] with each one's tell.
pub fn told_apart_each(programs: &[(&str, &str)]) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for &(name, _) in programs {
        *counts.entry(name).or_default() += 1;
    }
    (programs.iter())
        .map(|&(name, tell)| match counts[name] >= 2 {
            true => tagged(name, tell),
            false => name.to_string(),
        })
        .collect()
}

/// The list's rows. Hosts name indexed programs already told apart; [`told_apart_each`] still
/// tells apart a Browse pick by path that shares a listed program's name.
fn rows(recommended_programs: Vec<Program>, other_programs: Vec<Program>) -> Vec<Row<Program>> {
    let listed: Vec<(&str, &str)> = (recommended_programs.iter())
        .chain(&other_programs)
        .map(|p| (p.name.as_str(), p.tell.as_str()))
        .collect();
    let mut names = told_apart_each(&listed).into_iter();
    let mut rows = Vec::new();
    for (label, programs) in [
        (recommended(), recommended_programs),
        (others(), other_programs),
    ] {
        if programs.is_empty() {
            continue;
        }
        rows.push(Row::Group(label));
        rows.extend(programs.into_iter().map(|p| Row::Item {
            name: names.next().unwrap_or_default(),
            data: p,
        }));
    }
    rows
}

fn programs_list(recommended: Vec<Program>, others: Vec<Program>) -> GroupList<Program> {
    let matched = !recommended.is_empty();
    let mut list = GroupList::new(rows(recommended, others));
    if !matched {
        list.selected = None;
    }
    list
}

pub fn icon_name(row: &Row<Program>) -> Option<&str> {
    match row {
        Row::Group(_) => Some(FOLDER_ICON),
        Row::Item { data, .. } => data.icon.as_deref(),
    }
}

/// The most characters a host name has (RFC 1035).
const HOST_CHARS: usize = 253;

/// `host` cut from its start to `width` px: whose it is stands at its end. Only its last
/// [`HOST_CHARS`] are fitted, since a program can hand over one of any length.
fn keep_end(text: &TextRenderer, host: &str, width: i32, px: u32) -> String {
    let fits = |t: &str| text.measure(t, false, px) <= width;
    let last = host.char_indices().rev().take(HOST_CHARS).last();
    let from = last.map_or(0, |(i, _)| i);
    if from == 0 && fits(host) {
        return host.into();
    }
    (host[from..].char_indices().skip(usize::from(from == 0)))
        .map(|(i, _)| format!("...{}", &host[from + i..]))
        .find(|t| fits(t))
        .unwrap_or_default()
}

fn redraw_if(changed: bool) -> Event {
    if changed { Event::Redraw } else { Event::None }
}

impl OpenWith {
    /// The chooser for `file`, its first recommended program picked; with none recommended
    /// nothing is, and OK waits for a pick.
    pub fn new(file: &str, recommended: Vec<Program>, others: Vec<Program>) -> OpenWith {
        OpenWith {
            file: file.into(),
            host: String::new(),
            target: Target::File,
            list: programs_list(recommended, others),
            always: Check {
                on: false,
                enabled: true,
            },
            browse_enabled: true,
            focus: Focus::List,
            pointer: Pointer::new(),
            thumb: ThumbDrag::default(),
            rows: std::cell::Cell::new(ROWS),
            room: None,
        }
    }

    pub fn chosen(&self) -> Option<&Program> {
        self.list.chosen()
    }

    pub fn ok_enabled(&self) -> bool {
        self.chosen().is_some()
    }

    /// Replace the programs, keeping the pick when its id is still
    /// listed; otherwise the pick is [`OpenWith::new`]'s.
    pub fn set_programs(&mut self, recommended: Vec<Program>, others: Vec<Program>) {
        let keep = self.chosen().map(|p| p.id.clone());
        self.list = programs_list(recommended, others);
        if let Some(id) = keep {
            self.select_id(&id);
        }
        self.refocus();
    }

    pub fn select_id(&mut self, id: &str) -> bool {
        let at = self
            .list
            .rows
            .iter()
            .position(|r| matches!(r, Row::Item { data, .. } if data.id == id));
        if let Some(i) = at {
            self.list.select(i, self.rows.get());
        }
        at.is_some()
    }

    pub fn add_program(&mut self, p: Program) {
        self.focus = Focus::List;
        if self.select_id(&p.id) {
            return;
        }
        let rows = &mut self.list.rows;
        if !rows
            .iter()
            .any(|r| matches!(r, Row::Group(g) if g == &others()))
        {
            rows.push(Row::Group(others()));
        }
        rows.push(Row::Item {
            name: p.name.clone(),
            data: p,
        });
        let last = rows.len() - 1;
        self.list.select(last, self.rows.get());
    }

    /// Whether the "Always use" box is there: a program for log on has no kind of file to keep.
    fn shows_always(&self) -> bool {
        self.target != Target::Startup
    }

    fn focusable(&self, f: Focus) -> bool {
        match f {
            Focus::List | Focus::Cancel => true,
            Focus::Always => self.shows_always() && self.always.enabled,
            Focus::Browse => self.browse_enabled,
            Focus::Ok => self.ok_enabled(),
        }
    }

    fn refocus(&mut self) {
        if !self.focusable(self.focus) {
            self.focus = Focus::List;
        }
    }

    fn press(&mut self, f: Focus) -> Event {
        match f {
            Focus::List => Event::None,
            Focus::Always if self.focusable(Focus::Always) => {
                self.always.on = !self.always.on;
                self.focus = Focus::Always;
                Event::Redraw
            }
            Focus::Browse if self.browse_enabled => Event::Browse,
            Focus::Ok => match self.chosen() {
                Some(p) => Event::Choose {
                    id: p.id.clone(),
                    always: self.always.on,
                },
                None => Event::None,
            },
            Focus::Cancel => Event::Cancel,
            Focus::Always | Focus::Browse => Event::None,
        }
    }

    pub fn key(&mut self, key: form::Key) -> Event {
        use form::Key;
        match key {
            Key::Tab { back } => {
                let n = TAB_ORDER.len();
                let mut at = TAB_ORDER.iter().position(|&f| f == self.focus).unwrap_or(0);
                // The list and Cancel always take the focus, so this stops within a lap.
                loop {
                    at = (if back { at + n - 1 } else { at + 1 }) % n;
                    if self.focusable(TAB_ORDER[at]) {
                        break;
                    }
                }
                self.focus = TAB_ORDER[at];
                Event::Redraw
            }
            Key::Escape => Event::Cancel,
            Key::Enter => match self.focus {
                Focus::Cancel => Event::Cancel,
                Focus::Browse => self.press(self.focus),
                _ => self.press(Focus::Ok),
            },
            Key::Space if self.focus == Focus::List && self.list.typed.takes(' ') => {
                self.type_ahead(' ')
            }
            Key::Space => self.press(self.focus),
            Key::Access(c) => match c.to_ascii_lowercase() {
                'a' => self.press(Focus::Always),
                'b' => self.press(Focus::Browse),
                'p' => {
                    self.focus = Focus::List;
                    Event::Redraw
                }
                _ => Event::None,
            },
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End
                if self.focus == Focus::List =>
            {
                let delta = match key {
                    Key::Up => -1,
                    Key::Down => 1,
                    Key::PageUp => -(self.rows.get() as i64),
                    Key::PageDown => self.rows.get() as i64,
                    Key::Home => i64::MIN / 2,
                    _ => i64::MAX / 2,
                };
                redraw_if(self.list.step(delta, self.rows.get()))
            }
            // Hosts flatten one-character inserts to `Key::Char` (`form::flat_key`)
            // and drop longer ones, so no raw `Key::Edit` insert lands here.
            Key::Char(c) if self.focus == Focus::List => self.type_ahead(c),
            _ => Event::None,
        }
    }

    fn type_ahead(&mut self, c: char) -> Event {
        if !self.list.typed.takes(c) {
            return Event::None;
        }
        redraw_if(self.list.jump(c, self.rows.get()))
    }

    pub fn click(&mut self, hit: Option<Hit>) -> Event {
        let Some(hit) = hit else {
            return Event::None;
        };
        match hit {
            Hit::List(grouplist::Hit::Row(i)) => {
                self.focus = Focus::List;
                if i < self.list.rows.len() {
                    self.list.select(i, self.rows.get());
                }
                Event::Redraw
            }
            Hit::List(h) => {
                let Some(bar) = h.bar() else {
                    return Event::None;
                };
                let by = self
                    .thumb
                    .press(Axis::Vertical, bar)
                    .by(1, self.rows.get() as i64);
                redraw_if(self.list.scroll(by as i32, self.rows.get()))
            }
            Hit::Always => self.arm(Focus::Always),
            Hit::Browse => self.arm(Focus::Browse),
            Hit::Ok => self.arm(Focus::Ok),
            Hit::Cancel => self.arm(Focus::Cancel),
        }
    }

    /// A reader asked to see list row `row`: it scrolls in and nothing is picked.
    pub fn reveal(&mut self, row: usize) -> Event {
        redraw_if(self.list.reveal(row, self.rows.get()))
    }

    /// A reader's Focus on what `hit` names: it takes the keyboard as Tab gives it, unpressed.
    pub fn focus_on(&mut self, hit: Option<Hit>) -> Event {
        let f = match hit {
            Some(Hit::List(_)) => Focus::List,
            Some(Hit::Always) => Focus::Always,
            Some(Hit::Browse) => Focus::Browse,
            Some(Hit::Ok) => Focus::Ok,
            Some(Hit::Cancel) => Focus::Cancel,
            None => return Event::None,
        };
        if !self.focusable(f) || self.focus == f {
            return Event::None;
        }
        self.focus = f;
        Event::Redraw
    }

    fn arm(&mut self, f: Focus) -> Event {
        if !self.focusable(f) {
            return Event::None;
        }
        if f != Focus::Ok {
            self.focus = f;
        }
        self.pointer.press(Some(f), false);
        Event::Redraw
    }

    pub fn holding(&self) -> bool {
        self.pointer.holding() || self.thumb.holding()
    }

    pub fn drag(&mut self, lay: &Layout, y: i32) -> Option<Event> {
        let grab = self.thumb.grab(Axis::Vertical)?;
        let top = grouplist::top_at(&self.list, &lay.list, y, grab);
        let moved = top != self.list.top;
        self.list.top = top;
        Some(redraw_if(moved))
    }

    fn button(hit: Option<Hit>) -> Option<Focus> {
        match hit {
            Some(Hit::Always) => Some(Focus::Always),
            Some(Hit::Browse) => Some(Focus::Browse),
            Some(Hit::Ok) => Some(Focus::Ok),
            Some(Hit::Cancel) => Some(Focus::Cancel),
            _ => None,
        }
    }

    pub fn motion(&mut self, hit: Option<Hit>) -> Event {
        if self.pointer.holding() && self.pointer.motion(Self::button(hit)) {
            Event::Redraw
        } else {
            Event::None
        }
    }

    pub fn release(&mut self, hit: Option<Hit>) -> Event {
        if self.thumb.release() {
            return Event::Redraw;
        }
        if !self.pointer.holding() {
            return Event::None;
        }
        self.pointer.motion(Self::button(hit));
        let Some(f) = self.pointer.release() else {
            return Event::Redraw;
        };
        match self.press(f) {
            Event::None => Event::Redraw,
            e => e,
        }
    }

    pub fn double_click(&mut self, hit: Option<Hit>) -> Event {
        let row = matches!(hit, Some(Hit::List(grouplist::Hit::Row(_))));
        let clicked = self.click(hit);
        if !row {
            return clicked;
        }
        match self.press(Focus::Ok) {
            Event::None => clicked,
            chosen => chosen,
        }
    }

    /// `rows` counts down as positive.
    pub fn wheel(&mut self, hit: Option<Hit>, rows: i32) -> Event {
        match hit {
            Some(Hit::List(_)) => redraw_if(self.list.scroll(rows, self.rows.get())),
            _ => Event::None,
        }
    }

    /// How many lines the file or link takes: a link shows whole, wrapped, as far as the list keeps
    /// its [`MIN_ROWS`].
    fn link_lines(&self, text: &TextRenderer, px: u32, cm: &ControlMetrics) -> i32 {
        if self.target != Target::Link || self.file.is_empty() {
            return 1;
        }
        let u = cm.text;
        let keep = 4 + MIN_ROWS * u.len(grouplist::ROW_H);
        let room = (u.rect(LIST).height - keep) / u.len(LINE_H) + 1;
        let width = u.rect(FILE_AT).right() - u.len(FILE_NAME_X) - LINK_SLACK;
        let host = i32::from(!self.host.is_empty());
        let max = (room - host).clamp(1, LINK_LINES) as usize;
        wrap_capped(text, &self.file, width, px, false, max).len() as i32 + host
    }

    pub fn layout(
        &self,
        text: &TextRenderer,
        px: u32,
        origin: (i32, i32),
        cm: &ControlMetrics,
    ) -> Layout {
        let u = cm.text;
        let moved = |r: Rect| Rect::new(r.x + origin.0, r.y + origin.1, r.width, r.height);
        let full = moved(u.rect(LIST));
        let keep = 4 + MIN_ROWS * u.len(grouplist::ROW_H);
        // With no file named, the group moves up into the File: line's place, kept below the
        // icon, which does not grow with the text, and the list takes the height. A link's further
        // lines push the group down.
        let more = self.link_lines(text, px, cm) - 1;
        let lift = match self.file.is_empty() {
            true => {
                let below_icon = u.at(ICON_AT).bottom() + u.len(ICON_GAP);
                u.len(GROUP_LABEL.1) - u.len(FILE_AT.y).max(below_icon)
            }
            false => -more * u.len(LINE_H),
        };
        let give = (self.room)
            .map_or(0, |h| u.len(CLIENT.1) - h)
            .clamp(0, (full.height + lift - keep).max(0));
        let at = |r: Rect| {
            let r = moved(u.rect(r));
            match r.y > full.y {
                true => Rect::new(r.x, r.y - give, r.width, r.height),
                false => r,
            }
        };
        let tall = |r: Rect| {
            let r = at(r);
            Rect::new(r.x, r.y, r.width, r.height - give)
        };
        let raised = |r: Rect| {
            let r = tall(r);
            Rect::new(r.x, r.y - lift, r.width, r.height + lift)
        };
        let (plain_group, _) = split_mnemonic(&group());
        let (plain_always, _) = split_mnemonic(&always(self.target));
        // The box grows with the text, centred down the label's grown line.
        let line = at(Rect::new(
            CHECK_AT.0,
            CHECK_AT.1,
            cm.check_100(),
            cm.check_100(),
        ));
        let check = Rect::new(
            line.x,
            line.y + (line.height - cm.check) / 2,
            cm.check,
            cm.check,
        );
        let list = grouplist::layout(&self.list, raised(LIST), cm);
        self.rows.set(list.visible);
        let file = at(FILE_AT);
        let label = at(Rect::new(GROUP_LABEL.0, GROUP_LABEL.1, 0, LINE_H));
        Layout {
            client: tall(Rect::new(0, 0, CLIENT.0, CLIENT.1)),
            icon: moved(u.at(ICON_AT)),
            prompt: at(PROMPT_AT),
            file: match self.file.is_empty() {
                true => Rect { height: 0, ..file },
                false => Rect {
                    height: file.height + more * u.len(LINE_H),
                    ..file
                },
            },
            group: raised(GROUP_R),
            group_label: Rect {
                y: label.y - lift,
                width: text.measure(&plain_group, false, px),
                ..label
            },
            list,
            check,
            check_label: Rect::new(
                line.x + cm.check_label,
                line.y,
                text.measure(&plain_always, false, px),
                line.height,
            ),
            browse: at(BROWSE_R),
            ok: at(OK_R),
            cancel: at(CANCEL_R),
        }
    }

    pub fn hit(&self, lay: &Layout, x: i32, y: i32) -> Option<Hit> {
        if lay.ok.contains(x, y) {
            return Some(Hit::Ok);
        }
        if lay.cancel.contains(x, y) {
            return Some(Hit::Cancel);
        }
        if lay.browse.contains(x, y) {
            return Some(Hit::Browse);
        }
        if self.shows_always() && lay.check.join(&lay.check_label).contains(x, y) {
            return Some(Hit::Always);
        }
        if lay.list.frame.contains(x, y) {
            return grouplist::hit(&self.list, &lay.list, x, y).map(Hit::List);
        }
        None
    }

    /// `lay` is laid out at the device font size, so its label widths are
    /// already device px.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        c: &mut Canvas,
        text: &TextRenderer,
        p: &Paint,
        lay: &Layout,
        icon: Option<&Canvas>,
        row_icons: &[Option<&Canvas>],
        cues: Cues,
        px: u32,
    ) {
        let Paint { cs, s, active, .. } = *p;
        let dots = cues.focus && active;
        c.fill_rect(lay.client.scaled(s), cs.button_face);
        if let Some(ic) = icon {
            let r = lay.icon.scaled(s);
            c.blit_over(
                r.x + (r.width - ic.width as i32) / 2,
                r.y + (r.height - ic.height as i32) / 2,
                ic,
            );
        }
        text.draw(
            c,
            lay.prompt.scaled(s),
            &prompt(self.target),
            false,
            cs.button_text,
            Align::Left,
            px,
        );
        if !self.file.is_empty() {
            let line = Rect {
                height: p.text.len(LINE_H),
                ..lay.file
            };
            text.draw(
                c,
                line.scaled(s),
                &tr!("openwith-file", target = self.target.key()),
                false,
                cs.button_text,
                Align::Left,
                px,
            );
            let indent = p.text.len(FILE_NAME_X) - p.text.len(FILE_AT.x);
            let name_r = Rect::new(
                lay.file.x + indent,
                lay.file.y,
                lay.file.width - indent,
                line.height,
            );
            let host = i32::from(!self.host.is_empty());
            let lines = match lay.file.height / line.height.max(1) - host {
                ..2 => vec![text.ellipsize(&self.file, name_r.width * s, false, px)],
                n => wrap_capped(text, &self.file, name_r.width * s, px, false, n as usize),
            };
            for (i, cut) in lines.iter().enumerate() {
                let y = name_r.y + i as i32 * line.height;
                text.pinned(cut.lang).draw(
                    c,
                    Rect { y, ..name_r }.scaled(s),
                    &cut.text,
                    false,
                    cs.button_text,
                    Align::Left,
                    px,
                );
            }
            if host > 0 {
                let y = line.y + lines.len() as i32 * line.height;
                let label = tr!("openwith-host");
                let gap = p.text.len(HOST_GAP);
                let x = (line.x + text.measure(&label, false, px) / s + gap).max(name_r.x);
                let value = Rect::new(x, y, line.right() - x, line.height);
                let host = keep_end(text, &self.host, value.width * s, px);
                for (r, words) in [(Rect { y, ..line }, label), (value, host)] {
                    let color = cs.button_text;
                    text.draw(c, r.scaled(s), &words, false, color, Align::Left, px);
                }
            }
        }
        let label = label_rect(lay.group_label, s);
        draw_group_box(
            c,
            text,
            p,
            lay.group.scaled(s),
            label,
            &cues.label(&group()),
            true,
            px,
        );
        let shown = match (self.focus == Focus::List && active, dots) {
            (false, _) => grouplist::Shown::Away,
            (true, false) => grouplist::Shown::Focused,
            (true, true) => grouplist::Shown::Cued,
        };
        grouplist::draw(c, text, p, &self.list, &lay.list, row_icons, shown, px);
        let (b, lr) = (lay.check.scaled(s), label_rect(lay.check_label, s));
        let always_text = always(self.target);
        let always = cues.label(&always_text);
        match (self.shows_always(), self.always.enabled) {
            (false, _) => {}
            (true, true) => {
                draw_checkbox(c, p, b, self.always.on, self.pointer.of(Focus::Always));
                draw_label(
                    c,
                    text,
                    lr,
                    &always,
                    false,
                    cs.button_text,
                    Align::Left,
                    px,
                    s,
                );
            }
            (true, false) => {
                draw_checkbox_disabled(c, p, b, self.always.on);
                draw_disabled_label(
                    c,
                    text,
                    p,
                    lr,
                    &always,
                    Align::Left,
                    px,
                    Some(Part::CheckBox),
                );
            }
        }
        if self.focus == Focus::Always && dots {
            let ring = Rect::new(lr.x - s, lr.y - s, lr.width + 2 * s, lr.height + 2 * s);
            draw_focus_ring(c, ring, s, cs.button_text);
        }
        let ring = |f: Focus| {
            active
                && match self.focus {
                    Focus::Browse | Focus::Cancel => f == self.focus,
                    _ => f == Focus::Ok,
                }
        };
        for (r, label, enabled, f) in [
            (
                lay.browse,
                &*cues.label(&browse()),
                self.browse_enabled,
                Focus::Browse,
            ),
            (lay.ok, "OK", self.ok_enabled(), Focus::Ok),
            (lay.cancel, &tr!("cancel"), true, Focus::Cancel),
        ] {
            draw_button(
                c,
                text,
                p,
                r.scaled(s),
                label,
                ring(f),
                self.pointer.of(f),
                enabled,
                dots && self.focus == f,
                px,
            );
        }
    }

    pub fn access(&self, tree: &mut Tree, lay: &Layout) -> NodeId {
        let root = access::ROOT;
        let (words, at) = match self.file.is_empty() {
            true => (prompt(self.target), lay.prompt),
            false => (
                tr!(
                    "openwith-file-line",
                    target = self.target.key(),
                    prompt = prompt(self.target).as_str(),
                    file = self.file.as_str()
                ),
                lay.prompt.union(&lay.file),
            ),
        };
        tree.push(root, "text", access::static_text(at, &words, true));
        if !self.host.is_empty() {
            let line = format!("{} {}", tr!("openwith-host"), self.host);
            tree.push(root, "host", access::static_text(lay.file, &line, true));
        }
        let name = crate::text::split_mnemonic(&group()).0;
        let group = tree.push(
            root,
            "group",
            access::named(Role::Group, lay.group, &group()),
        );
        let list = grouplist::access(&self.list, &lay.list, &name, tree, group, "list");
        let always = self.shows_always().then(|| {
            tree.push(
                root,
                "always",
                access::toggle(
                    Role::CheckBox,
                    lay.check.union(&lay.check_label),
                    &always(self.target),
                    self.always.on.into(),
                    self.always.enabled,
                ),
            )
        });
        let browse = tree.push(
            root,
            "browse",
            access::button(lay.browse, &browse(), self.browse_enabled, false),
        );
        let ok = tree.push(
            root,
            "ok",
            access::button(lay.ok, "OK", self.ok_enabled(), true),
        );
        let cancel = tree.push(
            root,
            "cancel",
            access::button(lay.cancel, &tr!("cancel"), true, false),
        );
        let focus = match self.focus {
            Focus::List => list,
            Focus::Always => always.unwrap_or(list),
            Focus::Browse => browse,
            Focus::Ok => ok,
            Focus::Cancel => cancel,
        };
        tree.set_focus(focus);
        focus
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;
    use crate::pointer::Interaction;
    use crate::theme::ColorScheme;
    use form::Key;

    fn p(id: &str, name: &str) -> Program {
        Program {
            id: id.into(),
            name: name.into(),
            icon: Some("text-x-generic".into()),
            tell: id.into(),
        }
    }

    fn sample() -> OpenWith {
        let others = (0..12)
            .map(|i| {
                p(
                    &format!("app{}.desktop", 10 + i),
                    &format!("Program {i:02}"),
                )
            })
            .collect();
        OpenWith::new(
            "New Text Document.txt",
            vec![p("micro.desktop", "Micro"), p("vim.desktop", "Vim")],
            others,
        )
    }

    #[test]
    fn the_first_program_is_picked_under_two_headers() {
        let o = sample();
        assert_eq!(o.list.rows.len(), 16, "two headers and fourteen programs");
        assert_eq!(o.list.rows[0], Row::Group(recommended()));
        assert_eq!(o.list.rows[3], Row::Group(others()));
        assert_eq!(o.list.selected, Some(1));
        assert_eq!(ROWS, 11);
        assert!(o.ok_enabled());
    }

    /// At 200% text the client, the list and the buttons grow, the list's rows with them; the
    /// check box doubles on its label's line, the icon keeps its 32 px, and Page Down
    /// steps by the rows the grown list shows.
    #[test]
    fn a_grown_chooser_grows_its_rects_and_rows() {
        let mut o = sample();
        let u = crate::theme::TextUnits::new(22, 11);
        let cm = ControlMetrics::CLASSIC.grown(u);
        let lay = o.layout(&text(), 22, (0, 0), &cm);
        assert_eq!(client(&cm), (2 * CLIENT.0, 2 * CLIENT.1));
        assert_eq!(lay.client, Rect::new(0, 0, 2 * CLIENT.0, 2 * CLIENT.1));
        assert_eq!(lay.icon, Rect::new(22, 22, 32, 32));
        assert_eq!(lay.ok, Rect::new(420, 726, 2 * BUTTON_W, 2 * BUTTON_H));
        assert_eq!(lay.list.frame, Rect::new(48, 162, 676, 420));
        assert_eq!(lay.list.row_h, 36);
        assert_eq!(lay.list.visible, (420 - 4) / 36);
        assert_eq!(lay.check.width, 26);
        assert_eq!(lay.check.y, 598);
        assert_eq!(lay.check_label.height, 26);
        assert_eq!(o.list.selected, Some(1));
        o.key(Key::PageDown);
        assert_eq!(o.list.selected, Some(1 + lay.list.visible));
        let ok = grouplist::hit(&o.list, &lay.list, 60, 162 + 2 + 36 + 5);
        assert_eq!(ok, Some(grouplist::Hit::Row(o.list.top + 1)));
    }

    /// At 125% on a 540-line screen the window holds a 453 px client: the list gives up the
    /// rest, so the box, Browse..., OK and Cancel stay inside, and a client too short for that
    /// leaves the list three rows.
    #[test]
    fn a_short_client_takes_its_height_from_the_list() {
        let mut o = sample();
        let u = crate::theme::TextUnits::new(15, 12);
        let cm = ControlMetrics::CLASSIC.grown(u);
        let tall = o.layout(&text(), 15, (0, 0), &cm);
        o.room = Some(client(&cm).1);
        assert_eq!(
            o.layout(&text(), 15, (0, 0), &cm),
            tall,
            "a room that holds the box"
        );
        o.room = Some(453);
        let lay = o.layout(&text(), 15, (0, 0), &cm);
        let give = tall.client.height - 453;
        assert_eq!(lay.client.height, 453);
        assert_eq!(lay.list.frame.height, tall.list.frame.height - give);
        assert_eq!(lay.group.bottom(), tall.group.bottom() - give);
        for (r, was, what) in [
            (lay.check, tall.check, "the box"),
            (lay.browse, tall.browse, "Browse..."),
            (lay.ok, tall.ok, "OK"),
            (lay.cancel, tall.cancel, "Cancel"),
        ] {
            assert_eq!(
                r,
                Rect {
                    y: was.y - give,
                    ..was
                },
                "{what} moves up"
            );
            assert!(r.bottom() <= 453, "{what} ends inside the client");
        }
        assert_eq!((lay.prompt, lay.file), (tall.prompt, tall.file));
        o.room = Some(100);
        let lay = o.layout(&text(), 15, (0, 0), &cm);
        assert_eq!(
            lay.list.visible, MIN_ROWS as usize,
            "the list keeps three rows"
        );
    }

    /// A URL that names no file leaves the File: line out, on screen and for a reader, and the
    /// group moves up into its place.
    #[test]
    fn an_empty_file_gives_the_file_line_to_the_list() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let t = text();
        let o = OpenWith::new("", vec![p("a", "A")], vec![]);
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        o.draw(
            &mut c,
            &t,
            &classic_paint(cs, 1),
            &l,
            None,
            &[],
            Cues::NONE,
            theme.fonts.size_px,
        );
        let named = OpenWith::new("f", vec![p("a", "A")], vec![]).layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let band = Rect::new(
            0,
            l.prompt.bottom(),
            CLIENT.0,
            l.group_label.y - l.prompt.bottom(),
        );
        assert!(!any_in(&c, band, cs.button_text.argb()), "no File: line");
        assert_eq!(l.file.height, 0);
        assert!(l.group_label.y < named.group_label.y, "Programs moves up");
        assert_eq!(
            l.group_label.y,
            l.icon.bottom() + ICON_GAP,
            "Programs stays below the icon"
        );
        let big = Theme::default().with_text_size(200);
        let at = |file: &str| {
            OpenWith::new(file, vec![p("a", "A")], vec![]).layout(
                &t,
                big.fonts.size_px,
                (0, 0),
                &big.controls(),
            )
        };
        let (empty, filed) = (at(""), at("f"));
        assert_eq!(
            empty.group_label.y, filed.file.y,
            "at 200% Programs takes the File: line's place"
        );
        assert!(empty.group_label.y > empty.icon.bottom());
        let lift = named.group.y - l.group.y;
        assert_eq!(l.list.frame.y, named.list.frame.y - lift);
        assert_eq!(
            l.list.frame.bottom(),
            named.list.frame.bottom(),
            "the list takes the height"
        );
        assert_eq!(
            (l.group.bottom(), l.ok, l.client),
            (named.group.bottom(), named.ok, named.client)
        );
        let mut tree = Tree::window(&title(), CLIENT);
        o.access(&mut tree, &l);
        assert!(
            tree.nodes()
                .any(|(_, n)| n.value() == Some(prompt(Target::File).as_str())),
            "the reader hears the prompt alone"
        );
    }

    #[test]
    fn a_link_is_called_a_link_in_the_heading_and_the_check_box() {
        let theme = Theme::default();
        let t = text();
        assert_eq!(
            prompt(Target::Link),
            "Choose the program you want to use to open this link:"
        );
        let mut o = OpenWith::new("", vec![p("a", "A")], vec![]);
        o.target = Target::Link;
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let mut tree = Tree::window(&title(), CLIENT);
        o.access(&mut tree, &l);
        let heard = |words: &str| tree.nodes().any(|(_, n)| n.value() == Some(words));
        assert!(
            heard(&prompt(Target::Link)),
            "the reader hears the link heading"
        );
        assert!(!heard(&prompt(Target::File)), "and no file heading");
        let box_named = |words: &str| tree.nodes().any(|(_, n)| n.label() == Some(words));
        assert_eq!(
            split_mnemonic(&always(Target::Link)).0,
            "Always use the selected program to open this kind of link"
        );
        assert!(
            box_named(&split_mnemonic(&always(Target::Link)).0),
            "the check box speaks of a link"
        );
        assert!(
            !box_named(&split_mnemonic(&always(Target::File)).0),
            "and not of a file"
        );
    }

    #[test]
    fn a_startup_chooser_pins_its_pixels_in_every_interface() {
        use crate::interface::Interface;
        crate::pins::fonts();
        let mut o = OpenWith::new(
            "",
            vec![],
            vec![p("calc", "Calculator"), p("notepad", "Notepad")],
        );
        o.target = Target::Startup;
        o.select_id("notepad");
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(i);
            let t = TextRenderer::load(&theme.fonts);
            let px = theme.fonts.size_px;
            let l = o.layout(&t, px, (0, 0), &theme.controls());
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            o.draw(&mut c, &t, &theme.paint(), &l, None, &[], Cues::NONE, px);
            got.push((i.as_str().to_string(), crate::pins::fnv(&c)));
        }
        crate::pins::check("controls/openwith_startup", &got);
    }

    #[test]
    fn a_long_link_shows_whole_on_lines_of_its_own_and_the_list_gives_the_height() {
        let theme = Theme::default();
        let (text, px, cm) = (text(), theme.fonts.size_px, theme.look.controls_at_100());
        let lay = |file: &str, target| {
            let mut o = OpenWith::new(file, vec![], vec![]);
            o.target = target;
            o.layout(&text, px, (0, 0), &cm)
        };
        let one = lay("snap://openscad", Target::Link);
        assert_eq!(one.file, FILE_AT);
        let long = format!("https://example.org/{}", "a-long-path/".repeat(12));
        let more = lay(&long, Target::Link);
        let down = more.file.height - LINE_H;
        assert!(down > 0 && down % LINE_H == 0, "{:?}", more.file);
        assert_eq!(more.group.y, one.group.y + down);
        assert_eq!(more.group.bottom(), one.group.bottom());
        assert_eq!(
            (more.check, more.ok, more.client),
            (one.check, one.ok, one.client)
        );
        assert!(more.file.bottom() <= more.group_label.y, "{more:?}");
        let endless = lay(&long.repeat(40), Target::Link);
        assert!(endless.list.visible >= MIN_ROWS as usize, "{endless:?}");
        let mut hosted = OpenWith::new(&long.repeat(40), vec![], vec![]);
        (hosted.target, hosted.host) = (Target::Link, "evil.example".into());
        let l = hosted.layout(&text, px, (0, 0), &cm);
        assert_eq!(
            l.file.height,
            endless.file.height + LINE_H,
            "a line for the host"
        );
        let host = format!("{}evil.example", "bank.example.".repeat(30));
        let cut = keep_end(&text, &host, 200, px);
        assert!(
            cut.starts_with("...") && cut.ends_with(".evil.example"),
            "{cut}"
        );
        assert!(text.measure(&cut, false, px) <= 200);
        let huge = format!("{}evil.example", "i".repeat(4_000_000));
        let cut = keep_end(&text, &huge, i32::MAX, px);
        assert_eq!(cut.len(), "...".len() + HOST_CHARS);
        assert_eq!(
            lay(&long, Target::File).file,
            FILE_AT,
            "a file's name stays on one line"
        );
    }

    #[test]
    fn a_startup_chooser_has_no_always_box() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let t = text();
        assert_eq!(
            prompt(Target::Startup),
            "Choose the program you want to start when you log on:"
        );
        let mut o = OpenWith::new("", vec![], vec![p("a", "A")]);
        o.target = Target::Startup;
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        assert_eq!(o.hit(&l, l.check.x + 6, l.check.y + 6), None);
        assert_eq!(o.key(Key::Access('a')), Event::None);
        assert!(!o.always.on, "Alt+A ticks nothing");
        o.key(Key::Tab { back: false });
        assert_eq!(
            o.focus,
            Focus::Browse,
            "Tab goes from the list to Browse..."
        );
        let mut tree = Tree::window(&title(), CLIENT);
        o.access(&mut tree, &l);
        let heard = |words: &str| tree.nodes().any(|(_, n)| n.value() == Some(words));
        assert!(
            heard(&prompt(Target::Startup)),
            "the reader hears the heading"
        );
        assert!(
            !tree.nodes().any(|(_, n)| n.role() == Role::CheckBox),
            "the reader finds no check box"
        );
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        o.draw(
            &mut c,
            &t,
            &classic_paint(cs, 1),
            &l,
            None,
            &[],
            Cues::NONE,
            theme.fonts.size_px,
        );
        let r = l.check.union(&l.check_label);
        let face = |x, y| c.get(x, y) == cs.button_face.argb();
        assert!(
            (r.x..r.right()).all(|x| (r.y..r.bottom()).all(|y| face(x, y))),
            "the box's place is plain face"
        );
    }

    #[test]
    fn an_empty_group_gets_no_header() {
        let o = OpenWith::new("f", vec![], vec![p("a", "A")]);
        assert_eq!(
            o.list.rows,
            vec![
                Row::Group(others()),
                Row::Item {
                    name: "A".into(),
                    data: p("a", "A")
                }
            ]
        );
    }

    #[test]
    fn with_no_recommended_program_nothing_is_picked_until_one_is() {
        let mut o = OpenWith::new("archive.zip", vec![], vec![p("a", "A"), p("b", "B")]);
        assert_eq!(o.list.selected, None);
        assert!(!o.ok_enabled(), "OK waits for a pick");
        assert_eq!(o.key(Key::Enter), Event::None, "Enter opens nothing");
        o.key(Key::Down);
        o.key(Key::Down);
        assert_eq!(o.chosen().map(|p| p.id.as_str()), Some("a"));
        assert!(o.ok_enabled());
        o.set_programs(vec![], vec![p("c", "C")]);
        assert_eq!(o.list.selected, None, "a list without A picks nothing");
    }

    #[test]
    fn each_program_of_a_name_listed_more_than_once_shows_its_tell() {
        let listed = [
            ("Firefox", "firefox"),
            ("Vim", "vim"),
            ("Firefox", "org.mozilla.firefox"),
            ("Paint", "paint"),
            ("Firefox", "/opt/firefox/firefox"),
        ];
        assert_eq!(
            told_apart_each(&listed),
            [
                "Firefox (firefox)",
                "Vim",
                "Firefox (org.mozilla.firefox)",
                "Paint",
                "Firefox (/opt/firefox/firefox)",
            ]
        );
        assert!(told_apart_each(&[]).is_empty());
    }

    #[test]
    fn two_programs_of_one_name_show_their_ids() {
        let mut o = OpenWith::new(
            "page.html",
            vec![p("firefox", "Firefox")],
            vec![p("org.mozilla.firefox", "Firefox"), p("vim", "Vim")],
        );
        let names: Vec<&str> = (o.list.rows.iter())
            .filter_map(|r| match r {
                Row::Item { name, .. } => Some(name.as_str()),
                Row::Group(_) => None,
            })
            .collect();
        assert_eq!(
            names,
            ["Firefox (firefox)", "Firefox (org.mozilla.firefox)", "Vim"]
        );
        assert!(o.select_id("org.mozilla.firefox"));
    }

    #[test]
    fn a_reader_scrolls_a_program_in_and_focuses_a_button_without_pressing_it() {
        use crate::access::{Published, Tree};
        let mut o = sample();
        let lay = o.layout(&text(), 11, (0, 0), &ControlMetrics::CLASSIC);
        let mut tree = Tree::window("", (lay.client.width, lay.client.height));
        o.access(&mut tree, &lay);
        assert!(
            tree.find(Role::ListBox, "Programs").is_some(),
            "a reader hears the list's name"
        );
        let last = tree.find(Role::ListBoxOption, "Program 11").unwrap();
        let mut p = Published::default();
        p.update(tree);
        let r = p.reveal(last).expect("the last program is out of view");
        assert_eq!(r.row, 15);
        assert_eq!(p.target(last), None);
        assert_eq!(o.reveal(r.row), Event::Redraw);
        assert_eq!(o.list.top, 16 - ROWS);
        assert_eq!(o.list.selected, Some(1), "the pick stays");
        assert_eq!(o.focus_on(Some(Hit::Ok)), Event::Redraw);
        assert_eq!(o.focus, Focus::Ok);
        assert_eq!(o.pointer.held(), None, "OK is not pressed");
        assert_eq!(o.focus_on(Some(Hit::Ok)), Event::None);
    }

    #[test]
    fn an_empty_chooser_has_ok_greyed_and_enter_does_nothing() {
        let mut o = OpenWith::new("f", vec![], vec![]);
        assert!(!o.ok_enabled());
        assert_eq!(o.key(Key::Enter), Event::None);
        assert_eq!(
            o.double_click(Some(Hit::List(grouplist::Hit::Row(0)))),
            Event::Redraw
        );
        for _ in 0..5 {
            o.key(Key::Tab { back: false });
            assert_ne!(o.focus, Focus::Ok, "OK never takes the focus while greyed");
        }
    }

    #[test]
    fn up_onto_a_header_greys_ok_and_enter_then_does_nothing() {
        let mut o = sample();
        assert_eq!(o.key(Key::Up), Event::Redraw);
        assert_eq!(o.list.selected, Some(0));
        assert!(!o.ok_enabled());
        assert_eq!(o.key(Key::Enter), Event::None);
        assert_eq!(o.key(Key::Up), Event::None, "the top row stops the walk");
    }

    #[test]
    fn home_end_and_the_page_keys_walk_the_list() {
        let mut o = sample();
        assert_eq!(o.key(Key::PageDown), Event::Redraw);
        assert_eq!((o.list.selected, o.list.top), (Some(12), 2), "a page on");
        assert_eq!(o.key(Key::End), Event::Redraw);
        assert_eq!(o.list.selected, Some(15));
        assert_eq!(o.key(Key::PageDown), Event::None, "the last row stops it");
        assert_eq!(o.key(Key::PageUp), Event::Redraw);
        assert_eq!(o.list.selected, Some(4));
        assert_eq!(o.key(Key::Home), Event::Redraw);
        assert_eq!((o.list.selected, o.list.top), (Some(0), 0));
        o.focus = Focus::Cancel;
        assert_eq!(o.key(Key::End), Event::None, "only the focused list walks");
        assert_eq!(o.list.selected, Some(0));
    }

    #[test]
    fn enter_chooses_the_pick_with_the_box() {
        let mut o = sample();
        assert_eq!(o.key(Key::Access('a')), Event::Redraw);
        assert!(o.always.on);
        assert_eq!(o.focus, Focus::Always);
        assert_eq!(
            o.key(Key::Enter),
            Event::Choose {
                id: "micro.desktop".into(),
                always: true
            }
        );
    }

    #[test]
    fn a_greyed_box_does_not_flip() {
        let mut o = sample();
        o.always = Check {
            on: true,
            enabled: false,
        };
        assert_eq!(o.key(Key::Access('a')), Event::None);
        assert_eq!(o.click(Some(Hit::Always)), Event::None);
        assert!(!o.holding(), "a greyed box is not held");
        assert!(o.always.on);
    }

    #[test]
    fn the_box_flips_on_the_release_over_it() {
        let mut o = sample();
        assert_eq!(o.click(Some(Hit::Always)), Event::Redraw, "the press arms");
        assert_eq!(o.pointer.of(Focus::Always), Interaction::Pressed);
        assert!(!o.always.on, "the press waits for the release");
        assert_eq!(o.focus, Focus::Always);
        assert_eq!(o.release(Some(Hit::Always)), Event::Redraw);
        assert!(o.always.on, "the release flips it");
        o.click(Some(Hit::Always));
        assert_eq!(o.motion(None), Event::Redraw, "dragged off");
        assert_eq!(o.pointer.of(Focus::Always), Interaction::Idle);
        assert_eq!(o.release(None), Event::Redraw);
        assert!(o.always.on, "released off it, unchanged");
        o.click(Some(Hit::Always));
        o.motion(None);
        assert_eq!(o.motion(Some(Hit::Always)), Event::Redraw, "back on");
        o.release(Some(Hit::Always));
        assert!(!o.always.on, "back on, the release flips it");
    }

    #[test]
    fn letters_walk_the_rows_and_wrap() {
        let mut o = sample();
        assert_eq!(o.key(Key::Char('o')), Event::Redraw);
        assert_eq!(
            o.list.selected,
            Some(3),
            "o lands on the Other Programs header"
        );
        let apart = |o: &mut OpenWith| o.list.typed = Default::default();
        apart(&mut o);
        assert_eq!(o.key(Key::Char('p')), Event::Redraw);
        assert_eq!(o.list.selected, Some(4));
        apart(&mut o);
        assert_eq!(o.key(Key::Char('z')), Event::None);
        o.list.select(15, ROWS);
        apart(&mut o);
        assert_eq!(o.key(Key::Char('p')), Event::Redraw);
        assert_eq!(
            o.list.selected,
            Some(4),
            "from the last P a p wraps to the first"
        );
    }

    #[test]
    fn a_name_typed_quickly_lands_on_its_program() {
        let others = ["Date and Time", "Disk Usage", "Notepad", "Notes"];
        let others = (others.iter())
            .map(|n| p(&format!("{}.desktop", n.to_lowercase()), n))
            .collect();
        let mut o = OpenWith::new("a.txt", vec![p("vim.desktop", "Vim")], others);
        for c in "notep".chars() {
            o.key(Key::Char(c));
        }
        assert_eq!(o.list.rows[o.list.selected.unwrap()].label(), "Notepad");
    }

    #[test]
    fn a_space_goes_on_with_the_program_name_typed() {
        let others = ["Disk Images", "Disk Usage"];
        let others = (others.iter())
            .map(|n| p(&format!("{}.desktop", n.to_lowercase()), n))
            .collect();
        let mut o = OpenWith::new("a.txt", vec![p("vim.desktop", "Vim")], others);
        for c in "disk".chars() {
            o.key(Key::Char(c));
        }
        assert_eq!(o.key(Key::Space), Event::None, "the row stays");
        o.key(Key::Char('u'));
        assert_eq!(o.list.rows[o.list.selected.unwrap()].label(), "Disk Usage");
    }

    #[test]
    fn double_click_on_a_program_chooses_it_and_on_a_header_only_picks() {
        let mut o = sample();
        let row = |i| Some(Hit::List(grouplist::Hit::Row(i)));
        assert_eq!(
            o.double_click(row(5)),
            Event::Choose {
                id: "app11.desktop".into(),
                always: false
            }
        );
        assert_eq!(o.double_click(row(3)), Event::Redraw);
        assert_eq!(o.list.selected, Some(3));
    }

    #[test]
    fn tab_skips_greyed_parts_and_escape_cancels() {
        let mut o = sample();
        o.browse_enabled = false;
        o.always.enabled = false;
        o.key(Key::Tab { back: false });
        assert_eq!(o.focus, Focus::Ok);
        o.key(Key::Tab { back: false });
        assert_eq!(o.focus, Focus::Cancel);
        assert_eq!(o.key(Key::Enter), Event::Cancel);
        o.key(Key::Tab { back: false });
        assert_eq!(o.focus, Focus::List);
        assert_eq!(o.key(Key::Escape), Event::Cancel);
    }

    #[test]
    fn browse_asks_the_host_unless_greyed() {
        let mut o = sample();
        assert_eq!(o.key(Key::Access('b')), Event::Browse);
        assert_eq!(o.click(Some(Hit::Browse)), Event::Redraw);
        assert_eq!(o.release(Some(Hit::Browse)), Event::Browse);
        o.browse_enabled = false;
        assert_eq!(o.click(Some(Hit::Browse)), Event::None);
        assert!(!o.holding(), "a greyed Browse... does not arm");
    }

    #[test]
    fn a_press_on_ok_arms_it_and_the_release_on_it_chooses() {
        let mut o = sample();
        assert_eq!(o.click(Some(Hit::Ok)), Event::Redraw, "the press only arms");
        assert_eq!(o.pointer.lit(), Some((Focus::Ok, Interaction::Pressed)));
        assert_eq!(
            o.release(Some(Hit::Ok)),
            Event::Choose {
                id: "micro.desktop".into(),
                always: false
            }
        );
        assert!(!o.holding());
        assert_eq!(o.release(Some(Hit::Ok)), Event::None, "nothing held");
    }

    #[test]
    fn a_release_off_the_pressed_button_only_pops_it_up() {
        let mut o = sample();
        o.click(Some(Hit::Ok));
        assert_eq!(o.release(Some(Hit::Cancel)), Event::Redraw);
        assert!(!o.holding(), "the release clears the held button");
        assert_eq!(o.click(Some(Hit::Cancel)), Event::Redraw);
        assert_eq!(o.focus, Focus::Cancel, "Cancel takes the focus");
        assert_eq!(o.release(None), Event::Redraw);
        assert_eq!(o.click(Some(Hit::Cancel)), Event::Redraw);
        assert_eq!(o.release(Some(Hit::Cancel)), Event::Cancel);
    }

    #[test]
    fn a_held_button_dragged_off_draws_at_rest() {
        let mut o = sample();
        o.click(Some(Hit::Ok));
        assert_eq!(o.motion(Some(Hit::Cancel)), Event::Redraw, "dragged off");
        assert_eq!(o.pointer.of(Focus::Ok), Interaction::Idle);
        assert_eq!(o.motion(None), Event::None, "still off it");
        assert_eq!(o.motion(Some(Hit::Ok)), Event::Redraw, "back on");
        assert_eq!(o.pointer.of(Focus::Ok), Interaction::Pressed);
        assert_eq!(o.motion(Some(Hit::Ok)), Event::None);
    }

    #[test]
    fn a_greyed_ok_does_not_arm() {
        let mut o = sample();
        o.key(Key::Up);
        assert!(!o.ok_enabled(), "a header greys OK");
        assert_eq!(o.click(Some(Hit::Ok)), Event::None);
        assert!(!o.holding());
    }

    #[test]
    fn a_browse_pick_joins_other_programs_once() {
        let mut o = OpenWith::new("f", vec![p("a", "A")], vec![]);
        o.add_program(Program {
            id: "/usr/bin/nano".into(),
            name: "nano".into(),
            icon: Some(PROGRAM_ICON.into()),
            tell: "/usr/bin/nano".into(),
        });
        assert_eq!(o.list.rows.len(), 4, "a header was added for it");
        assert_eq!(o.list.rows[2], Row::Group(others()));
        assert_eq!(o.chosen().map(|p| p.id.as_str()), Some("/usr/bin/nano"));
        o.list.select(1, ROWS);
        o.add_program(Program {
            id: "/usr/bin/nano".into(),
            name: "nano".into(),
            icon: None,
            tell: "/usr/bin/nano".into(),
        });
        assert_eq!(o.list.rows.len(), 4, "picked again, it is only selected");
        assert_eq!(o.list.selected, Some(3));
    }

    #[test]
    fn a_browse_pick_hands_the_focus_back_to_the_list() {
        let mut o = sample();
        o.click(Some(Hit::Browse));
        assert_eq!(o.release(Some(Hit::Browse)), Event::Browse);
        assert_eq!(o.focus, Focus::Browse);
        o.add_program(p("/usr/bin/nano", "nano"));
        assert_eq!(
            o.focus,
            Focus::List,
            "a new pick puts the focus on the list"
        );
        assert_eq!(
            o.key(Key::Enter),
            Event::Choose {
                id: "/usr/bin/nano".into(),
                always: false
            }
        );
        o.focus = Focus::Browse;
        o.add_program(p("vim.desktop", "Vim"));
        assert_eq!(
            o.focus,
            Focus::List,
            "a listed pick puts the focus on the list"
        );
    }

    #[test]
    fn a_refill_keeps_a_pick_that_is_still_listed() {
        let mut o = sample();
        assert!(o.select_id("vim.desktop"));
        o.set_programs(vec![p("vim.desktop", "Vim")], vec![p("x", "X")]);
        assert_eq!(o.chosen().map(|p| p.id.as_str()), Some("vim.desktop"));
    }

    #[test]
    fn a_refill_that_drops_the_pick_takes_the_first_recommended_program() {
        let mut o = sample();
        o.focus = Focus::Ok;
        o.set_programs(vec![p("x", "X")], vec![p("y", "Y")]);
        assert_eq!(o.chosen().map(|p| p.id.as_str()), Some("x"));
        o.set_programs(vec![], vec![p("y", "Y")]);
        assert_eq!(o.chosen(), None, "no recommended program, no pick");
        assert_eq!(o.focus, Focus::List, "the focus leaves a greyed OK");
    }

    #[test]
    fn select_id_is_false_for_an_unlisted_id() {
        let mut o = sample();
        assert!(!o.select_id("nope"));
        assert_eq!(o.list.selected, Some(1));
    }

    #[test]
    fn rows_name_their_icons() {
        let o = sample();
        assert_eq!(icon_name(&o.list.rows[0]), Some("folder"));
        assert_eq!(icon_name(&o.list.rows[1]), Some("text-x-generic"));
    }

    use crate::theme::{FontConfig, Theme};

    fn text() -> TextRenderer {
        TextRenderer::load(&FontConfig::default())
    }

    #[test]
    fn a_blue_always_label_starts_16_px_in_and_the_gap_takes_clicks() {
        let o = OpenWith::new("a.txt", Vec::new(), Vec::new());
        let blue = crate::interfaces::theme_for(crate::interface::Interface::Blue);
        let l = o.layout(&text(), 11, (0, 0), &blue.look.controls_at_100());
        assert_eq!(l.check, Rect::new(27, 299, 13, 13));
        assert_eq!(l.check_label.x, 27 + 16);
        assert_eq!(o.hit(&l, 27 + 16, 305), Some(Hit::Always));
        for x in l.check.right()..l.check_label.x {
            assert_eq!(o.hit(&l, x, 305), Some(Hit::Always), "x {x}: the gap");
        }
    }

    #[test]
    fn the_lists_thumb_drags_and_the_track_pages() {
        let t = text();
        let mut o = sample();
        let l = o.layout(&t, 11, (0, 0), &ControlMetrics::CLASSIC);
        let sb = l.list.scrollbar.unwrap();
        // 16 rows, 11 in view: a 120 px thumb on the 174 px track.
        let grab_y = sb.y + 16 + 4;
        let hit = o.hit(&l, sb.x + 8, grab_y);
        assert_eq!(
            hit,
            Some(Hit::List(grouplist::Hit::Bar(
                crate::classic::widgets::BarHit::Thumb(4)
            )))
        );
        assert_eq!(o.click(hit), Event::None, "the press moves nothing");
        assert!(o.holding());
        assert_eq!(o.drag(&l, grab_y + 27), Some(Event::Redraw));
        assert_eq!(o.list.top, 3, "half the 54 px span: 3 rows of 5");
        assert_eq!(o.drag(&l, grab_y + 400), Some(Event::Redraw));
        assert_eq!(o.list.top, 5, "past the end: the last page");
        assert_eq!(o.release(None), Event::Redraw);
        assert!(!o.holding());
        assert_eq!(o.drag(&l, grab_y), None, "let go: nothing follows");
        assert_eq!(o.list.top, 5);
        let above = o.hit(&l, sb.x + 8, sb.y + 20);
        assert_eq!(
            above,
            Some(Hit::List(grouplist::Hit::Bar(
                crate::classic::widgets::BarHit::PageBack
            )))
        );
        assert_eq!(o.click(above), Event::Redraw);
        assert_eq!(o.list.top, 0, "a page back");
        assert!(!o.holding(), "the track grabs nothing");
    }

    #[test]
    fn the_wheel_over_the_list_scrolls_it() {
        let t = text();
        let mut o = sample();
        let l = o.layout(&t, 11, (0, 0), &ControlMetrics::CLASSIC);
        let picked = o.list.selected;
        let row = o.hit(&l, l.list.inner.x + 40, l.list.inner.y + 5);
        assert_eq!(o.wheel(row, 3), Event::Redraw);
        assert_eq!(o.list.top, 3);
        let sb = l.list.scrollbar.unwrap();
        let bar = o.hit(&l, sb.x + 8, sb.y + sb.height / 2);
        assert_eq!(o.wheel(bar, 3), Event::Redraw);
        assert_eq!(o.list.top, 5, "16 rows, 11 in view: 5 is the last top");
        assert_eq!(o.wheel(row, 3), Event::None, "at the bottom");
        assert_eq!(o.wheel(Some(Hit::Ok), -3), Event::None, "off the list");
        assert_eq!(o.list.top, 5);
        assert_eq!(o.wheel(row, -9), Event::Redraw);
        assert_eq!(o.list.top, 0);
        assert_eq!(o.list.selected, picked, "the pick stays");
    }

    #[test]
    fn the_grid_is_pinned_and_follows_the_origin() {
        let t = text();
        let o = sample();
        let l = o.layout(&t, 11, (0, 0), &ControlMetrics::CLASSIC);
        assert_eq!(l.client, Rect::new(0, 0, 390, 395));
        assert_eq!(l.icon, Rect::new(11, 11, 32, 32));
        assert_eq!((l.prompt.x, l.prompt.y), (54, 12));
        assert_eq!((l.file.x, l.file.y), (54, 38));
        assert_eq!(l.group, Rect::new(9, 66, 368, 288));
        assert_eq!(l.list.frame, Rect::new(24, 81, 338, 210));
        assert_eq!(l.check, Rect::new(27, 299, 13, 13));
        assert_eq!(l.check_label.x, 45);
        assert_eq!(l.browse, Rect::new(291, 320, 75, 23));
        assert_eq!(l.ok, Rect::new(210, 363, 75, 23));
        assert_eq!(l.cancel, Rect::new(291, 363, 75, 23));
        assert_eq!(
            l.list.scrollbar,
            Some(Rect::new(24 + 338 - 2 - 16, 83, 16, 206))
        );
        let moved = o.layout(&t, 11, (3, 21), &ControlMetrics::CLASSIC);
        assert_eq!(moved.list.frame, Rect::new(27, 102, 338, 210));
        assert_eq!(moved.ok, Rect::new(213, 384, 75, 23));
    }

    #[test]
    fn points_land_on_their_parts() {
        let t = text();
        let o = sample();
        let l = o.layout(&t, 11, (0, 0), &ControlMetrics::CLASSIC);
        let row3 = (l.list.inner.x + 40, l.list.inner.y + 3 * 18 + 5);
        assert_eq!(
            o.hit(&l, row3.0, row3.1),
            Some(Hit::List(grouplist::Hit::Row(3)))
        );
        assert_eq!(o.hit(&l, l.check.x + 6, l.check.y + 6), Some(Hit::Always));
        assert_eq!(
            o.hit(&l, l.check_label.x + 10, l.check_label.y + 6),
            Some(Hit::Always)
        );
        assert_eq!(o.hit(&l, 300, 330), Some(Hit::Browse));
        assert_eq!(o.hit(&l, 250, 369), Some(Hit::Ok));
        assert_eq!(o.hit(&l, 300, 369), Some(Hit::Cancel));
        assert_eq!(o.hit(&l, 5, 5), None);
    }

    #[test]
    fn it_draws_the_group_box_list_pick_and_greyed_box() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let t = text();
        let mut o = sample();
        o.always = Check {
            on: true,
            enabled: false,
        };
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        o.draw(
            &mut c,
            &t,
            &classic_paint(cs, 1),
            &l,
            None,
            &[],
            Cues::NONE,
            theme.fonts.size_px,
        );
        let g = l.group;
        assert_eq!(
            c.get(g.x + 200, g.y),
            cs.button_shadow.argb(),
            "etched top line, shadow"
        );
        assert_eq!(
            c.get(g.x + 200, g.y + 1),
            cs.button_hilight.argb(),
            "etched top line, light"
        );
        assert_eq!(
            c.get(g.x + 12, g.y),
            cs.button_face.argb(),
            "the line breaks under the label"
        );
        let f = l.list.frame;
        assert_eq!(c.get(f.x, f.y), cs.button_shadow.argb(), "sunken list edge");
        assert_eq!(
            c.get(f.x + 200, f.y + 4 + 18 + 9),
            cs.window.argb(),
            "list inside is window colour"
        );
        let sel_y = l.list.inner.y + 18 + 9;
        // A px left of the label, inside the selection's lead-in padding,
        // so the check never lands on a glyph's own ink.
        assert_eq!(
            c.get(f.x + 44, sel_y),
            cs.hilight.argb(),
            "the picked row is highlighted"
        );
        let b = l.check;
        let has = |r: Rect, color: u32| {
            (r.x..r.right()).any(|x| (r.y..r.bottom()).any(|y| c.get(x, y) == color))
        };
        assert!(
            has(b.inset(2), cs.button_face.argb()),
            "a greyed box is face inside"
        );
        assert!(
            !has(b, cs.button_text.argb()),
            "a greyed box has no black mark"
        );
        assert!(
            !has(l.check_label, cs.button_text.argb()),
            "a greyed label is etched"
        );
    }

    #[test]
    fn a_held_ok_draws_pushed() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let t = text();
        let mut o = sample();
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let shot = |o: &OpenWith| {
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            o.draw(
                &mut c,
                &t,
                &classic_paint(cs, 1),
                &l,
                None,
                &[],
                Cues::NONE,
                theme.fonts.size_px,
            );
            c.get(l.ok.x + 1, l.ok.y + 1)
        };
        assert_ne!(
            shot(&o),
            cs.button_shadow.argb(),
            "raised: light inside the ring"
        );
        o.click(Some(Hit::Ok));
        assert_eq!(
            shot(&o),
            cs.button_shadow.argb(),
            "pushed: shadow inside the ring"
        );
    }

    fn shot(o: &OpenWith, active: bool, cues: Cues) -> (Canvas, Layout) {
        let theme = Theme::default();
        let t = text();
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        let p = Paint {
            active,
            ..classic_paint(&theme.colors, 1)
        };
        o.draw(&mut c, &t, &p, &l, None, &[], cues, theme.fonts.size_px);
        (c, l)
    }

    #[test]
    fn an_inactive_chooser_draws_ok_without_the_default_ring() {
        let cs = Theme::default().colors;
        let o = sample();
        let (c, l) = shot(&o, true, Cues::NONE);
        assert_eq!(
            c.get(l.ok.x, l.ok.y + 10),
            cs.button_text.argb(),
            "active: the ring"
        );
        let (c, l) = shot(&o, false, Cues::NONE);
        assert_eq!(
            c.get(l.ok.x, l.ok.y + 10),
            cs.button_hilight.argb(),
            "inactive: a plain raised edge"
        );
    }

    /// A focused button or box wears its dotted rectangle only once the
    /// keyboard is used, and never in an inactive window; the default
    /// ring still follows the focus.
    #[test]
    fn focus_rectangles_wait_for_the_keyboard() {
        let cs = Theme::default().colors;
        let mut o = sample();
        let dotted =
            |c: &Canvas, r: Rect| any_in(c, Rect::new(r.x, r.y, r.width, 1), cs.button_text.argb());
        o.focus = Focus::Cancel;
        let (c, l) = shot(&o, true, Cues::ALL);
        let dots = l.cancel.inset(4);
        assert!(dotted(&c, dots), "with cues Cancel is dotted");
        let (c, _) = shot(&o, true, Cues::NONE);
        assert!(!dotted(&c, dots), "without cues no dots");
        assert_eq!(
            c.get(l.cancel.x, l.cancel.y + 10),
            cs.button_text.argb(),
            "the ring stays"
        );
        let (c, _) = shot(&o, false, Cues::ALL);
        assert!(!dotted(&c, dots), "inactive: no dots");
        o.focus = Focus::Always;
        let lr = l.check_label;
        let above = Rect::new(lr.x, lr.y - 1, lr.width, 1);
        let (c, _) = shot(&o, true, Cues::ALL);
        assert!(dotted(&c, above), "with cues the box's label is ringed");
        let (c, _) = shot(&o, true, Cues::NONE);
        assert!(!dotted(&c, above), "without cues the label has no ring");
    }

    #[test]
    fn underlines_wait_for_alt() {
        let mut o = sample();
        o.focus = Focus::Cancel;
        let focus = Cues {
            focus: true,
            keys: false,
        };
        let (bare, l) = shot(&o, true, focus);
        let (keyed, _) = shot(&o, true, Cues::ALL);
        let differs = |r: Rect| {
            (r.x..r.right())
                .any(|x| (r.y..r.bottom() + 2).any(|y| bare.get(x, y) != keyed.get(x, y)))
        };
        assert!(differs(l.group_label), "Programs' P");
        assert!(differs(l.check_label), "Always' A");
        assert!(differs(l.browse), "Browse...'s B");
        assert!(
            !differs(l.cancel) && !differs(l.list.frame),
            "the rest is alike"
        );
    }

    #[test]
    fn a_greyed_ok_and_browse_etch_their_labels() {
        let cs = Theme::default().colors;
        let mut o = sample();
        o.key(Key::Up);
        o.browse_enabled = false;
        assert!(!o.ok_enabled(), "a header greys OK");
        let (c, l) = shot(&o, true, Cues::NONE);
        for (r, name) in [(l.ok, "OK"), (l.browse, "Browse...")] {
            let label = r.inset(5);
            assert!(
                any_in(&c, label, cs.button_shadow.argb()),
                "{name}: shadow ink"
            );
            assert!(
                any_in(&c, label, cs.button_hilight.argb()),
                "{name}: white copy"
            );
            assert!(
                !any_in(&c, label, cs.button_text.argb()),
                "{name}: no black ink"
            );
        }
        assert!(
            any_in(&c, l.cancel.inset(5), cs.button_text.argb()),
            "Cancel stays live"
        );
    }

    #[test]
    fn a_live_box_is_white_inside() {
        let theme = Theme::default();
        let cs = &theme.colors;
        let t = text();
        let o = sample();
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        o.draw(
            &mut c,
            &t,
            &classic_paint(cs, 1),
            &l,
            None,
            &[],
            Cues::NONE,
            theme.fonts.size_px,
        );
        assert_eq!(c.get(l.check.x + 6, l.check.y + 6), cs.window.argb());
    }

    #[test]
    fn the_file_name_starts_at_x_90_after_the_file_label() {
        crate::pins::fonts();
        let theme = Theme::default();
        let cs = &theme.colors;
        let t = text();
        let o = sample();
        let l = o.layout(
            &t,
            theme.fonts.size_px,
            (0, 0),
            &theme.look.controls_at_100(),
        );
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        o.draw(
            &mut c,
            &t,
            &classic_paint(cs, 1),
            &l,
            None,
            &[],
            Cues::NONE,
            theme.fonts.size_px,
        );
        let ink =
            |x0: i32, x1: i32| any_in(&c, Rect::new(x0, 38, x1 - x0, 13), cs.button_text.argb());
        assert!(ink(54, 72), "\"File:\" draws from x 54");
        assert!(!ink(72, 90), "a gap from the label's end to x 90");
        assert!(ink(90, 91), "the name's N starts at x 90");
    }

    fn draw_at_2x(o: &OpenWith) -> (Canvas, Layout, ColorScheme) {
        let theme = Theme::default().scaled(2);
        let t = text();
        let px = theme.fonts.size_px;
        let l = o.layout(&t, px, (0, 0), &ControlMetrics::CLASSIC);
        let mut c = Canvas::new(2 * CLIENT.0 as u32, 2 * CLIENT.1 as u32);
        o.draw(
            &mut c,
            &t,
            &classic_paint(&theme.colors, 2),
            &l,
            None,
            &[],
            Cues::ALL,
            px,
        );
        (c, l, theme.colors)
    }

    fn any_in(c: &Canvas, r: Rect, color: u32) -> bool {
        (r.x..r.right()).any(|x| (r.y..r.bottom()).any(|y| c.get(x, y) == color))
    }

    #[test]
    fn at_scale_2_the_always_focus_ring_stays_inside_the_group() {
        let mut o = sample();
        o.focus = Focus::Always;
        let (c, l, cs) = draw_at_2x(&o);
        let g = l.group;
        let past = Rect::new(
            2 * g.right(),
            2 * (l.check.y - 2),
            2 * (CLIENT.0 - g.right()),
            2 * (l.check.height + 4),
        );
        assert!(
            !any_in(&c, past, cs.button_text.argb()),
            "no ring dots right of the group box (x {})",
            g.right()
        );
        let lr = l.check_label;
        let ring_top = Rect::new(2 * lr.x, 2 * (lr.y - 1), lr.width, 2);
        assert!(
            any_in(&c, ring_top, cs.button_text.argb()),
            "the ring's top edge runs over the label"
        );
    }

    #[test]
    fn the_pick_is_highlighted_only_with_the_focus() {
        let cs = Theme::default().colors;
        let mut o = sample();
        let pick = |(c, l): (Canvas, Layout)| c.get(l.list.frame.x + 44, l.list.inner.y + 27);
        assert_eq!(pick(shot(&o, true, Cues::NONE)), cs.hilight.argb());
        assert_eq!(
            pick(shot(&o, false, Cues::NONE)),
            cs.button_face.argb(),
            "inactive"
        );
        o.focus = Focus::Cancel;
        assert_eq!(
            pick(shot(&o, true, Cues::ALL)),
            cs.button_face.argb(),
            "focus elsewhere"
        );
    }

    #[test]
    fn the_tree_has_the_list_focused_and_ok_greyed_on_a_header() {
        let t = text();
        let mut o = sample();
        o.key(form::Key::Up);
        let l = o.layout(&t, 11, (0, 0), &ControlMetrics::CLASSIC);
        let mut tree = Tree::window(&title(), CLIENT);
        let focus = o.access(&mut tree, &l);
        let n = tree.get(focus).unwrap();
        assert_eq!(
            n.label(),
            Some(recommended().as_str()),
            "the picked header row has the focus"
        );
        let ok = tree
            .nodes()
            .find(|(_, n)| n.label() == Some("OK"))
            .map(|(_, n)| n.clone())
            .unwrap();
        assert!(ok.is_disabled(), "OK is greyed on a header");
        assert!(
            tree.nodes().any(|(_, n)| n.role() == Role::CheckBox),
            "the box is a check box"
        );
    }
}
