//! The Log Off and Turn Off Computer panels: a title band with the logo, big icon buttons with
//! labels under them on a lit band, and Cancel in the bottom band, with Restart Into... when offered
//! and the Install updates check box while an offline update is prepared left of it. Model,
//! layout, hit and access here; `blue::powerpanel` paints it and `interfaces::draw_power_panel` puts the two together.

use crate::access::accesskit::{NodeId, Role};
use crate::access::{self as ax, Tree};
use crate::raster::Rect;
use crate::text::split_mnemonic;
use crate::theme::TextUnits;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Choice {
    SwitchUser,
    Lock,
    LogOff,
    StandBy,
    Hibernate,
    TurnOff,
    Restart,
    Disconnect,
}

impl Choice {
    /// The label under the button, with its access key marked by `&`.
    pub fn label(self) -> String {
        match self {
            Choice::SwitchUser => tr!("powerpanel-switch-user"),
            Choice::Lock => tr!("powerpanel-lock"),
            Choice::LogOff => tr!("powerpanel-log-off"),
            Choice::StandBy => tr!("powerpanel-stand-by"),
            Choice::Hibernate => tr!("powerpanel-hibernate"),
            Choice::TurnOff => tr!("powerpanel-turn-off"),
            Choice::Restart => tr!("powerpanel-restart"),
            Choice::Disconnect => tr!("powerpanel-disconnect"),
        }
    }

    /// The balloon tip shown while the pointer rests on the button.
    pub fn tip(self) -> String {
        match self {
            Choice::SwitchUser => tr!("powerpanel-switch-user-tip"),
            Choice::Lock => tr!("powerpanel-lock-tip"),
            Choice::LogOff => tr!("powerpanel-log-off-tip"),
            Choice::StandBy => tr!("powerpanel-stand-by-tip"),
            Choice::Hibernate => tr!("powerpanel-hibernate-tip"),
            Choice::TurnOff => tr!("powerpanel-turn-off-tip"),
            Choice::Restart => tr!("powerpanel-restart-tip"),
            Choice::Disconnect => tr!("powerpanel-disconnect-tip"),
        }
    }
}

/// A big button: `choice` and whether it is live, and the choice it turns into while Shift is
/// held (Stand By into Hibernate), which is always live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Big {
    pub choice: Choice,
    pub enabled: bool,
    pub shifted: Option<Choice>,
}

impl Big {
    fn new(choice: Choice, enabled: bool) -> Big {
        Big {
            choice,
            enabled,
            shifted: None,
        }
    }

    /// What the button offers with Shift held or not, and whether it is live.
    pub fn shown(&self, shift: bool) -> (Choice, bool) {
        match self.shifted {
            Some(c) if shift => (c, true),
            _ => (self.choice, self.enabled),
        }
    }
}

/// The Log Off panel's first button: Switch User, live or greyed, or Disconnect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    SwitchUser { live: bool },
    Disconnect,
}

/// The Turn Off panel's first button: Stand By, live or greyed and with Hibernate under Shift or
/// not, or Disconnect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    StandBy { live: bool, hibernate: bool },
    Disconnect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Big(usize),
    Updates,
    Cancel,
    /// Opens the list of boot entries to restart into.
    RestartInto,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub title: String,
    pub bigs: Vec<Big>,
    pub focus: Part,
    pub shift: bool,
    /// Restart Into... shows left of Cancel.
    pub restart_into: bool,
    /// The Install updates check box, None while no offline update is prepared.
    pub updates: Option<UpdatesBox>,
}

/// The Install updates check box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdatesBox {
    pub checked: bool,
    /// The user ticked or unticked it.
    pub touched: bool,
}

/// What Turn Off or Restart does about a prepared offline update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Updates {
    /// Install it at the next start.
    Install,
    /// The user unticked the box: install nothing, taking back a trigger made elsewhere.
    Skip,
    /// No box, or one the user never touched: leave whatever is set.
    Leave,
}

/// Restart Into...'s label, with its access key marked by `&`.
pub fn restart_into_label() -> String {
    tr!("powerpanel-restart-into")
}

/// The Install updates check box's label, with its access key marked by `&`.
pub fn updates_label() -> String {
    tr!("powerpanel-install-updates")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Tab { back: bool },
    Enter,
    Space,
    Escape,
    Char(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    Press(Part),
}

impl Panel {
    /// `leave`'s button, Lock and Log Off, which has the focus.
    pub fn log_off(leave: Leave) -> Panel {
        let first = match leave {
            Leave::SwitchUser { live } => Big::new(Choice::SwitchUser, live),
            Leave::Disconnect => Big::new(Choice::Disconnect, true),
        };
        Panel {
            title: tr!("powerpanel-title-log-off"),
            bigs: vec![
                first,
                Big::new(Choice::Lock, true),
                Big::new(Choice::LogOff, true),
            ],
            focus: Part::Big(2),
            shift: false,
            restart_into: false,
            updates: None,
        }
    }

    /// `first`, Turn Off, which has the focus unless `first` is Disconnect, and Restart.
    pub fn turn_off(first: First) -> Panel {
        let (first, focus) = match first {
            First::StandBy { live, hibernate } => {
                let shifted = hibernate.then_some(Choice::Hibernate);
                let stand_by = Big::new(Choice::StandBy, live);
                (
                    Big {
                        shifted,
                        ..stand_by
                    },
                    1,
                )
            }
            First::Disconnect => (Big::new(Choice::Disconnect, true), 0),
        };
        Panel {
            title: tr!("powerpanel-title-turn-off"),
            bigs: vec![
                first,
                Big::new(Choice::TurnOff, true),
                Big::new(Choice::Restart, true),
            ],
            focus: Part::Big(focus),
            shift: false,
            restart_into: false,
            updates: None,
        }
    }

    pub fn shown(&self, i: usize) -> Option<(Choice, bool)> {
        self.bigs.get(i).map(|b| b.shown(self.shift))
    }

    pub fn live(&self, part: Part) -> bool {
        match part {
            Part::Big(i) => self.shown(i).is_some_and(|(_, on)| on),
            Part::Updates => self.updates.is_some(),
            Part::Cancel => true,
            Part::RestartInto => self.restart_into && !self.installs_updates(),
        }
    }

    /// Whether a prepared offline update is to be installed: the check box is shown and checked.
    pub fn installs_updates(&self) -> bool {
        self.updates.is_some_and(|b| b.checked)
    }

    /// What Turn Off or Restart does about the prepared update, by the check box.
    pub fn updates(&self) -> Updates {
        match self.updates {
            Some(b) if b.checked => Updates::Install,
            Some(b) if b.touched => Updates::Skip,
            _ => Updates::Leave,
        }
    }

    /// Show the Install updates check box, `checked` or not, while an update is `prepared`, else
    /// hide it. Only a box the panel shows from its first frame may start checked, so a late one
    /// never turns a press under way into an install. A focused part that greys or goes hands the
    /// focus to the middle button.
    pub fn offer_updates(&mut self, prepared: bool, checked: bool) -> Event {
        if prepared == self.updates.is_some() {
            return Event::None;
        }
        self.updates = prepared.then_some(UpdatesBox {
            checked,
            touched: false,
        });
        if !self.live(self.focus) {
            self.focus = Part::Big(1.min(self.bigs.len().saturating_sub(1)));
        }
        Event::Redraw
    }

    /// Check or uncheck the Install updates check box, giving it the focus.
    pub fn toggle_updates(&mut self) -> Event {
        let Some(b) = self.updates else {
            return Event::None;
        };
        self.updates = Some(UpdatesBox {
            checked: !b.checked,
            touched: true,
        });
        self.focus = Part::Updates;
        Event::Redraw
    }

    /// Arrows walk the live big buttons and stop at the ends; Tab and Shift+Tab cycle them, the
    /// check box, Restart Into... and Cancel. Enter and Space press the focused one or toggle the
    /// check box, Escape presses Cancel and a letter the live button whose access key it is or
    /// toggles the check box.
    pub fn key(&mut self, key: Key) -> Event {
        match key {
            Key::Left | Key::Up => self.step(false),
            Key::Right | Key::Down => self.step(true),
            Key::Enter | Key::Space if self.focus == Part::Updates => self.toggle_updates(),
            Key::Tab { back } => {
                let mut stops: Vec<Part> = (0..self.bigs.len())
                    .map(Part::Big)
                    .filter(|&p| self.live(p))
                    .collect();
                stops.extend(
                    [Part::Updates, Part::RestartInto, Part::Cancel]
                        .into_iter()
                        .filter(|&p| self.live(p)),
                );
                let n = stops.len();
                let at = stops.iter().position(|&p| p == self.focus).unwrap_or(0);
                self.focus_on(stops[if back { (at + n - 1) % n } else { (at + 1) % n }])
            }
            Key::Enter | Key::Space => Event::Press(self.focus),
            Key::Escape => Event::Press(Part::Cancel),
            Key::Char(c) => {
                let c = c.to_lowercase().next();
                if self.updates.is_some() && access_key(&updates_label()) == c {
                    return self.toggle_updates();
                }
                let big = (0..self.bigs.len()).find(|&i| {
                    let (choice, on) = self.bigs[i].shown(self.shift);
                    on && access_key(&choice.label()) == c
                });
                match big {
                    Some(i) => Event::Press(Part::Big(i)),
                    None if self.live(Part::RestartInto)
                        && access_key(&restart_into_label()) == c =>
                    {
                        Event::Press(Part::RestartInto)
                    }
                    None => Event::None,
                }
            }
        }
    }

    fn step(&mut self, forward: bool) -> Event {
        let Part::Big(i) = self.focus else {
            return Event::None;
        };
        let next = if forward {
            (i + 1..self.bigs.len()).find(|&j| self.live(Part::Big(j)))
        } else {
            (0..i).rev().find(|&j| self.live(Part::Big(j)))
        };
        next.map_or(Event::None, |j| self.focus_on(Part::Big(j)))
    }

    /// Give `part` the focus, if it is live and does not have it.
    pub fn focus_on(&mut self, part: Part) -> Event {
        if part == self.focus || !self.live(part) {
            return Event::None;
        }
        self.focus = part;
        Event::Redraw
    }

    /// Shift went down or up. A button that turns into another redraws; a focused one that goes
    /// greyed hands the focus to the middle button.
    pub fn set_shift(&mut self, on: bool) -> Event {
        if self.shift == on {
            return Event::None;
        }
        self.shift = on;
        if !self.live(self.focus) {
            self.focus = Part::Big(1.min(self.bigs.len().saturating_sub(1)));
        }
        if self.bigs.iter().any(|b| b.shifted.is_some()) {
            Event::Redraw
        } else {
            Event::None
        }
    }
}

fn access_key(label: &str) -> Option<char> {
    let (plain, at) = split_mnemonic(label);
    at.and_then(|i| plain.chars().nth(i))
        .and_then(|c| c.to_lowercase().next())
}

/// Where everything sits, in logical px from the panel's top-left, grown with the text size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub size: (i32, i32),
    pub title: Rect,
    /// The lit band the big buttons stand on; the separator fills the rows between it and the
    /// title band.
    pub band: Rect,
    pub cells: Vec<Rect>,
    pub cancel: Rect,
    pub restart_into: Option<Rect>,
    /// The Install updates check box and its label, in Cancel's row.
    pub updates: Option<Rect>,
    pub units: TextUnits,
}

const W: i32 = 314;
const H: i32 = 200;
pub const BORDER: i32 = 1;
const TITLE_H: i32 = 43;
pub const SEPARATOR: i32 = 2;
const BAND_BOTTOM: i32 = 156;
const CELL_Y: i32 = 72;
const CELL_H: i32 = 64;
pub const ICON: i32 = 32;
const ICON_Y: i32 = 8;
const LABEL_Y: i32 = 44;
const CANCEL: Rect = Rect::new(W - BORDER - 10 - 60, BORDER + 167, 60, 20);
const RESTART_INTO: Rect = Rect::new(BORDER + 10, CANCEL.y, 90, CANCEL.height);
/// The check box's row: from the panel's left as far in as Cancel is from the right, or past
/// Restart Into... when it shows, up to a gap before Cancel.
const UPDATES: Rect = Rect::new(
    BORDER + 10,
    CANCEL.y,
    CANCEL.x - 8 - (BORDER + 10),
    CANCEL.height,
);
const UPDATES_PAST_RESTART_INTO: Rect = Rect::new(
    RESTART_INTO.x + RESTART_INTO.width + 8,
    CANCEL.y,
    CANCEL.x - 8 - (RESTART_INTO.x + RESTART_INTO.width + 8),
    CANCEL.height,
);
/// The box itself, and the gap between it and its label.
pub const CHECK: i32 = 13;
pub const CHECK_GAP: i32 = 4;
/// The three big buttons' cell width and left edges; another count is centred in cells as wide.
const THREE: (i32, [i32; 3]) = (85, [29, 115, 200]);

pub fn layout(p: &Panel, u: TextUnits) -> Layout {
    let title = u.rect(Rect::new(BORDER, BORDER, W - 2 * BORDER, TITLE_H));
    let band_y = title.bottom() + SEPARATOR;
    let band = Rect::new(title.x, band_y, title.width, u.len(BAND_BOTTOM) - band_y);
    let n = p.bigs.len();
    let (w, xs): (i32, Vec<i32>) = match n {
        3 => (THREE.0, THREE.1.to_vec()),
        _ => {
            let left = (W - n as i32 * THREE.0) / 2;
            (THREE.0, (0..n as i32).map(|i| left + i * THREE.0).collect())
        }
    };
    let cells = xs
        .into_iter()
        .map(|x| u.rect(Rect::new(x, BORDER + CELL_Y, w, CELL_H)))
        .collect();
    Layout {
        size: u.size((W, H)),
        title,
        band,
        cells,
        cancel: u.rect(CANCEL),
        restart_into: p.restart_into.then(|| u.rect(RESTART_INTO)),
        updates: (p.updates.is_some()).then(|| match p.restart_into {
            true => u.rect(UPDATES_PAST_RESTART_INTO),
            false => u.rect(UPDATES),
        }),
        units: u,
    }
}

impl Layout {
    /// A cell's icon and label: the label keeps its gap to the cell's bottom as the text grows,
    /// the icon keeps its size and moves down half as far as the label did.
    pub fn cell_parts(&self, cell: Rect) -> (Rect, Rect) {
        let u = self.units;
        let label_y = (cell.height - u.len(CELL_H - LABEL_Y)).max(LABEL_Y);
        let icon_y = ICON_Y + (label_y - LABEL_Y) / 2;
        let icon = Rect::new(
            cell.x + (cell.width - ICON) / 2,
            cell.y + icon_y,
            ICON,
            ICON,
        );
        let label = Rect::new(
            cell.x,
            cell.y + label_y,
            cell.width,
            u.len(CELL_H - LABEL_Y),
        );
        (icon, label)
    }

    pub fn rect(&self, part: Part) -> Option<Rect> {
        match part {
            Part::Big(i) => self.cells.get(i).copied(),
            Part::Updates => self.updates,
            Part::Cancel => Some(self.cancel),
            Part::RestartInto => self.restart_into,
        }
    }

    /// The check box row `row`'s box, centred down it, and its label's line right of the box,
    /// the box and the gap grown with the text `u`.
    pub fn check_parts(row: Rect, u: TextUnits) -> (Rect, Rect) {
        let side = u.len(CHECK);
        let b = Rect::new(row.x, row.y + (row.height - side) / 2, side, side);
        let x = b.right() + u.len(CHECK_GAP);
        (b, Rect::new(x, row.y, row.right() - x, row.height))
    }
}

pub fn hit(lay: &Layout, x: i32, y: i32) -> Option<Part> {
    if lay.cancel.contains(x, y) {
        return Some(Part::Cancel);
    }
    if lay.restart_into.is_some_and(|r| r.contains(x, y)) {
        return Some(Part::RestartInto);
    }
    if lay.updates.is_some_and(|r| r.contains(x, y)) {
        return Some(Part::Updates);
    }
    lay.cells
        .iter()
        .position(|r| r.contains(x, y))
        .map(Part::Big)
}

/// The buttons under `parent`, placed at `origin`, each described by its tip. Returns the focused
/// one.
pub fn access(
    p: &Panel,
    lay: &Layout,
    origin: (i32, i32),
    tree: &mut Tree,
    parent: NodeId,
) -> NodeId {
    let at = |r: Rect| Rect::new(r.x + origin.0, r.y + origin.1, r.width, r.height);
    let mut focus = parent;
    for (i, cell) in lay.cells.iter().enumerate() {
        let Some((choice, on)) = p.shown(i) else {
            continue;
        };
        let mut n = ax::button(at(*cell), &choice.label(), on, p.focus == Part::Big(i));
        n.set_description(choice.tip());
        let id = tree.push(parent, ("button", i), n);
        if p.focus == Part::Big(i) {
            focus = id;
        }
    }
    if let (Some(b), Some(r)) = (p.updates, lay.updates) {
        let label = split_mnemonic(&updates_label()).0;
        let n = ax::toggle(Role::CheckBox, at(r), &label, b.checked.into(), true);
        let id = tree.push(parent, "updates", n);
        if p.focus == Part::Updates {
            focus = id;
        }
    }
    let mut plain = vec![(Part::Cancel, lay.cancel, tr!("cancel"))];
    if let Some(r) = lay.restart_into {
        plain.push((Part::RestartInto, r, restart_into_label()));
    }
    for (n, (part, r, label)) in plain.into_iter().enumerate() {
        let id = tree.push(
            parent,
            ("button", lay.cells.len() + n),
            ax::button(at(r), &label, p.live(part), p.focus == part),
        );
        if p.focus == part {
            focus = id;
        }
    }
    focus
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_off_focuses_turn_off_and_the_arrows_skip_a_greyed_stand_by() {
        let mut p = Panel::turn_off(First::StandBy {
            live: false,
            hibernate: false,
        });
        assert_eq!(p.focus, Part::Big(1));
        assert_eq!(p.key(Key::Left), Event::None, "Stand By is greyed");
        assert_eq!(p.key(Key::Right), Event::Redraw);
        assert_eq!(p.focus, Part::Big(2));
        assert_eq!(p.key(Key::Right), Event::None, "the arrows stop at Restart");
        assert_eq!(p.key(Key::Enter), Event::Press(Part::Big(2)));
        assert_eq!(p.key(Key::Escape), Event::Press(Part::Cancel));
    }

    #[test]
    fn tab_cycles_the_live_buttons_and_cancel() {
        let mut p = Panel::log_off(Leave::SwitchUser { live: false });
        assert_eq!(p.key(Key::Tab { back: false }), Event::Redraw);
        assert_eq!(p.focus, Part::Cancel);
        assert_eq!(p.key(Key::Tab { back: false }), Event::Redraw);
        assert_eq!(
            p.focus,
            Part::Big(1),
            "Tab wraps past the greyed Switch User to Lock"
        );
        assert_eq!(p.key(Key::Tab { back: true }), Event::Redraw);
        assert_eq!(p.focus, Part::Cancel);
        assert_eq!(
            p.key(Key::Left),
            Event::None,
            "the arrows leave Cancel alone"
        );
        assert_eq!(p.key(Key::Space), Event::Press(Part::Cancel));
    }

    #[test]
    fn a_letter_presses_the_live_button_it_marks() {
        let mut p = Panel::turn_off(First::StandBy {
            live: true,
            hibernate: false,
        });
        assert_eq!(p.key(Key::Char('S')), Event::Press(Part::Big(0)));
        assert_eq!(p.key(Key::Char('u')), Event::Press(Part::Big(1)));
        assert_eq!(p.key(Key::Char('r')), Event::Press(Part::Big(2)));
        assert_eq!(p.key(Key::Char('z')), Event::None);
        let mut l = Panel::log_off(Leave::SwitchUser { live: false });
        assert_eq!(l.key(Key::Char('s')), Event::None, "Switch User is greyed");
        assert_eq!(l.key(Key::Char('o')), Event::Press(Part::Big(1)));
        assert_eq!(l.key(Key::Char('l')), Event::Press(Part::Big(2)));
    }

    #[test]
    fn shift_turns_stand_by_into_hibernate_when_there_is_one() {
        let mut p = Panel::turn_off(First::StandBy {
            live: false,
            hibernate: true,
        });
        assert_eq!(p.shown(0), Some((Choice::StandBy, false)));
        assert_eq!(p.set_shift(true), Event::Redraw);
        assert_eq!(p.shown(0), Some((Choice::Hibernate, true)));
        assert_eq!(p.key(Key::Char('h')), Event::Press(Part::Big(0)));
        assert_eq!(p.key(Key::Left), Event::Redraw);
        assert_eq!(p.set_shift(false), Event::Redraw);
        assert_eq!(
            p.focus,
            Part::Big(1),
            "the greyed Stand By gives up the focus"
        );
        let mut none = Panel::turn_off(First::StandBy {
            live: true,
            hibernate: false,
        });
        assert_eq!(none.set_shift(true), Event::None);
        assert_eq!(none.shown(0), Some((Choice::StandBy, true)));
    }

    #[test]
    fn the_panel_lays_out_its_cells_and_cancel() {
        let t = layout(
            &Panel::turn_off(First::StandBy {
                live: true,
                hibernate: false,
            }),
            TextUnits::ONE,
        );
        assert_eq!(t.size, (314, 200));
        assert_eq!(t.title, Rect::new(1, 1, 312, 43));
        assert_eq!(t.band, Rect::new(1, 46, 312, 110));
        let centres: Vec<i32> = t.cells.iter().map(|r| r.x + r.width / 2).collect();
        assert_eq!(centres, vec![71, 157, 242]);
        assert_eq!(t.cells[0], Rect::new(29, 73, 85, 64));
        assert_eq!(t.cancel, Rect::new(243, 168, 60, 20));
        assert_eq!(
            t.cell_parts(t.cells[1]),
            (Rect::new(141, 81, 32, 32), Rect::new(115, 117, 85, 20))
        );
        assert_eq!(hit(&t, 156, 100), Some(Part::Big(1)));
        assert_eq!(hit(&t, 250, 175), Some(Part::Cancel));
        assert_eq!(hit(&t, 5, 100), None);
        let l = layout(
            &Panel::log_off(Leave::SwitchUser { live: false }),
            TextUnits::ONE,
        );
        assert_eq!(
            l.cells, t.cells,
            "Switch User, Lock and Log Off sit as Turn Off's three"
        );
        assert_eq!(l.cancel, t.cancel);
    }

    #[test]
    fn the_panel_grows_with_the_text_but_its_icons_do_not() {
        let p = Panel::turn_off(First::StandBy {
            live: true,
            hibernate: false,
        });
        let u = TextUnits::new(16, 11);
        let l = layout(&p, u);
        assert_eq!(l.size, (u.len(314), u.len(200)));
        let (icon, label) = l.cell_parts(l.cells[0]);
        assert_eq!((icon.width, icon.height), (32, 32));
        assert_eq!(
            label.bottom(),
            l.cells[0].bottom(),
            "the label keeps its gap"
        );
        assert!(icon.bottom() <= label.y, "the icon stays above its label");
    }

    #[test]
    fn access_names_the_buttons_greys_the_dead_and_focuses_the_default() {
        use crate::access::{ROOT, accesskit::Role};
        let p = Panel::log_off(Leave::SwitchUser { live: false });
        let lay = layout(&p, TextUnits::ONE);
        let mut tree = Tree::new(ax::node(Role::Dialog, Rect::new(0, 0, 314, 200)));
        let focus = access(&p, &lay, (100, 50), &mut tree, ROOT);
        let buttons: Vec<_> = tree
            .nodes()
            .filter(|(id, _)| *id != ROOT)
            .map(|(id, n)| (id, n.label().map(str::to_owned), n.is_disabled()))
            .collect();
        assert_eq!(buttons.len(), 4);
        assert_eq!(buttons[0].1.as_deref(), Some("Switch User"));
        assert!(buttons[0].2, "Switch User is greyed");
        assert_eq!(buttons[1].1.as_deref(), Some("Lock"));
        assert!(!buttons[1].2, "Lock is live");
        assert_eq!(buttons[3].1.as_deref(), Some("Cancel"));
        assert_eq!(focus, buttons[2].0, "Log Off has the focus");
        let b = tree.get(buttons[2].0).and_then(|n| n.bounds()).unwrap();
        assert_eq!((b.x0, b.y0), (300.0, 123.0), "placed at the origin");
    }

    #[test]
    fn the_log_off_panel_offers_disconnect_in_switch_users_place() {
        use crate::access::{ROOT, accesskit::Role};
        let mut p = Panel::log_off(Leave::Disconnect);
        assert_eq!(p.bigs.len(), 3);
        assert_eq!(p.shown(0), Some((Choice::Disconnect, true)));
        assert_eq!(p.shown(1), Some((Choice::Lock, true)));
        assert_eq!(p.shown(2), Some((Choice::LogOff, true)));
        assert_eq!(p.focus, Part::Big(2), "Log Off has the focus");
        assert_eq!(p.key(Key::Char('d')), Event::Press(Part::Big(0)));
        let lay = layout(&p, TextUnits::ONE);
        let mut tree = Tree::new(ax::node(Role::Dialog, Rect::new(0, 0, 314, 200)));
        access(&p, &lay, (0, 0), &mut tree, ROOT);
        let first = tree.nodes().find(|(id, _)| *id != ROOT).map(|(_, n)| n);
        assert_eq!(first.and_then(|n| n.label()), Some("Disconnect"));
    }

    #[test]
    fn restart_into_sits_left_of_cancel_and_takes_tab_and_its_key() {
        use crate::access::{ROOT, accesskit::Role};
        let mut p = Panel::turn_off(First::StandBy {
            live: true,
            hibernate: false,
        });
        assert_eq!(p.key(Key::Char('i')), Event::None, "not offered");
        assert_eq!(layout(&p, TextUnits::ONE).restart_into, None);
        p.restart_into = true;
        let lay = layout(&p, TextUnits::ONE);
        let r = lay.restart_into.expect("its button");
        assert_eq!(r, Rect::new(11, 168, 90, 20));
        assert_eq!((r.y, r.height), (lay.cancel.y, lay.cancel.height));
        assert_eq!(hit(&lay, 20, 175), Some(Part::RestartInto));
        assert_eq!(p.key(Key::Char('I')), Event::Press(Part::RestartInto));
        p.focus = Part::Big(2);
        assert_eq!(p.key(Key::Tab { back: false }), Event::Redraw);
        assert_eq!(p.focus, Part::RestartInto);
        assert_eq!(
            p.key(Key::Right),
            Event::None,
            "the arrows walk the big buttons"
        );
        assert_eq!(p.key(Key::Enter), Event::Press(Part::RestartInto));
        assert_eq!(p.key(Key::Tab { back: false }), Event::Redraw);
        assert_eq!(p.focus, Part::Cancel);
        let mut tree = Tree::new(ax::node(Role::Dialog, Rect::new(0, 0, 314, 200)));
        access(&p, &lay, (0, 0), &mut tree, ROOT);
        let last = tree
            .nodes()
            .last()
            .map(|(_, n)| n.label().map(str::to_owned));
        assert_eq!(last, Some(Some("Restart Into...".into())));
    }

    fn standby() -> Panel {
        Panel::turn_off(First::StandBy {
            live: true,
            hibernate: false,
        })
    }

    #[test]
    fn a_prepared_update_adds_a_box_tab_and_its_key_toggle() {
        let mut p = standby();
        assert!(!p.installs_updates());
        assert_eq!(p.offer_updates(false, true), Event::None);
        assert_eq!(p.offer_updates(true, true), Event::Redraw);
        assert!(p.installs_updates(), "checked when it shows from the start");
        assert_eq!(
            p.offer_updates(true, false),
            Event::None,
            "a second answer keeps the choice"
        );
        assert_eq!(p.key(Key::Tab { back: false }), Event::Redraw);
        assert_eq!(p.key(Key::Tab { back: false }), Event::Redraw);
        assert_eq!(p.focus, Part::Updates, "after Restart, before Cancel");
        assert_eq!(p.key(Key::Left), Event::None, "the arrows leave it alone");
        assert_eq!(p.key(Key::Space), Event::Redraw);
        assert!(!p.installs_updates());
        assert_eq!(p.key(Key::Enter), Event::Redraw);
        assert!(p.installs_updates());
        assert_eq!(p.key(Key::Tab { back: false }), Event::Redraw);
        assert_eq!(p.focus, Part::Cancel);
        assert_eq!(p.key(Key::Char('P')), Event::Redraw, "its access key");
        assert_eq!((p.focus, p.installs_updates()), (Part::Updates, false));
        assert_eq!(p.offer_updates(false, true), Event::Redraw);
        assert_eq!(p.focus, Part::Big(1), "Turn Off takes the focus back");
        assert_eq!(p.key(Key::Char('p')), Event::None, "gone with the update");
    }

    #[test]
    fn a_late_box_shows_unticked_and_an_untouched_one_leaves_the_update() {
        let mut p = standby();
        assert_eq!(p.updates(), Updates::Leave, "no box");
        p.offer_updates(true, false);
        assert!(!p.installs_updates(), "late, so unticked");
        assert_eq!(p.updates(), Updates::Leave, "never touched");
        assert_eq!(p.key(Key::Enter), Event::Press(Part::Big(1)));
        p.toggle_updates();
        assert_eq!(p.updates(), Updates::Install);
        p.toggle_updates();
        assert_eq!(p.updates(), Updates::Skip, "seen and unticked");
        p.offer_updates(false, false);
        p.offer_updates(true, true);
        assert_eq!(
            p.updates(),
            Updates::Install,
            "a box that comes back is new"
        );
    }

    #[test]
    fn a_ticked_box_greys_restart_into() {
        let mut p = standby();
        p.restart_into = true;
        p.focus = Part::RestartInto;
        p.offer_updates(true, true);
        assert!(!p.live(Part::RestartInto));
        assert_eq!(
            p.focus,
            Part::Big(1),
            "the greyed button gives up the focus"
        );
        assert_eq!(p.key(Key::Char('i')), Event::None);
        let stops: Vec<Part> = (0..6)
            .map(|_| {
                p.key(Key::Tab { back: false });
                p.focus
            })
            .collect();
        assert!(!stops.contains(&Part::RestartInto), "{stops:?}");
        let lay = layout(&p, TextUnits::ONE);
        let mut tree = Tree::new(ax::node(Role::Dialog, Rect::new(0, 0, 314, 200)));
        access(&p, &lay, (0, 0), &mut tree, crate::access::ROOT);
        let (_, last) = tree.nodes().last().unwrap();
        assert_eq!(last.label(), Some("Restart Into..."));
        assert!(last.is_disabled());
        p.toggle_updates();
        assert!(p.live(Part::RestartInto), "unticked, it is live again");
        assert_eq!(p.key(Key::Char('i')), Event::Press(Part::RestartInto));
    }

    #[test]
    fn the_box_sits_left_of_cancel_in_its_row() {
        let mut p = standby();
        assert_eq!(layout(&p, TextUnits::ONE).updates, None);
        p.offer_updates(true, true);
        let l = layout(&p, TextUnits::ONE);
        let row = l.updates.unwrap();
        assert_eq!(row, Rect::new(11, 168, 224, 20));
        assert!(row.right() < l.cancel.x);
        assert_eq!(
            Layout::check_parts(row, TextUnits::ONE),
            (Rect::new(11, 171, 13, 13), Rect::new(28, 168, 207, 20))
        );
        assert_eq!(hit(&l, 15, 175), Some(Part::Updates));
        assert_eq!(hit(&l, 250, 175), Some(Part::Cancel));
        let big = layout(&p, TextUnits::new(16, 11));
        assert_eq!(
            big.updates.unwrap().bottom(),
            big.cancel.bottom(),
            "grows with Cancel"
        );
        p.restart_into = true;
        let l = layout(&p, TextUnits::ONE);
        let (into, row) = (l.restart_into.unwrap(), l.updates.unwrap());
        assert_eq!(row, Rect::new(109, 168, 126, 20), "past Restart Into...");
        assert_eq!(hit(&l, 20, 175), Some(Part::RestartInto));
        assert_eq!(hit(&l, 112, 175), Some(Part::Updates));
        assert!(into.right() < row.x && row.right() < l.cancel.x);
    }

    #[test]
    fn access_names_the_box_and_its_state() {
        use crate::access::ROOT;
        let mut p = standby();
        p.offer_updates(true, true);
        p.toggle_updates();
        let lay = layout(&p, TextUnits::ONE);
        let mut tree = Tree::new(ax::node(Role::Dialog, Rect::new(0, 0, 314, 200)));
        let focus = access(&p, &lay, (0, 0), &mut tree, ROOT);
        let n = tree.get(focus).unwrap();
        assert_eq!(n.role(), Role::CheckBox);
        assert_eq!(n.label(), Some("Install updates"));
        assert_eq!(n.toggled(), Some(crate::access::accesskit::Toggled::False));
    }

    #[test]
    fn the_turn_off_panel_offers_disconnect_in_stand_bys_place_with_the_focus() {
        let mut p = Panel::turn_off(First::Disconnect);
        let shown: Vec<_> = (0..p.bigs.len()).filter_map(|i| p.shown(i)).collect();
        assert_eq!(
            shown,
            [
                (Choice::Disconnect, true),
                (Choice::TurnOff, true),
                (Choice::Restart, true)
            ]
        );
        assert_eq!(p.focus, Part::Big(0), "Disconnect has the focus");
        assert_eq!(
            p.set_shift(true),
            Event::None,
            "nothing turns into Hibernate"
        );
        assert_eq!(p.shown(0), Some((Choice::Disconnect, true)));
        assert_eq!(p.key(Key::Char('d')), Event::Press(Part::Big(0)));
    }
}
