//! The security page Ctrl+Alt+Delete opens over the desktop: Lock, Switch User or Disconnect,
//! Log Off, Change a password and Task Manager, Cancel, and the power button. Its model, hit and
//! access; each interface's `logon::security` lays it out and paints it, `interfaces::security`
//! picks the one in force. An item the machine cannot do is greyed: drawn, never focused or
//! picked.

use crate::access::accesskit::{NodeId, Role};
use crate::access::{self as ax, Tree};
use crate::interface::Interface;
use crate::pointer::Interaction;
use crate::raster::Rect;
use crate::text::access_key;

/// The page's strings, one accessor per Fluent id.
pub mod text {
    pub fn title() -> String {
        tr!("security-title")
    }
    pub fn lock() -> String {
        tr!("security-lock")
    }
    pub fn switch_user() -> String {
        tr!("powerpanel-switch-user")
    }
    pub fn disconnect() -> String {
        tr!("powerpanel-disconnect")
    }
    pub fn log_off() -> String {
        tr!("security-log-off")
    }
    pub fn password() -> String {
        tr!("security-password")
    }
    pub fn task_manager() -> String {
        tr!("security-task-manager")
    }
    pub fn cancel() -> String {
        tr!("cancel")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    Lock,
    SwitchUser,
    /// In Switch User's place while a remote client has the session.
    Disconnect,
    LogOff,
    Password,
    TaskManager,
}

impl Item {
    /// The item's words, with its access key marked.
    pub fn label(self) -> String {
        match self {
            Item::Lock => text::lock(),
            Item::SwitchUser => text::switch_user(),
            Item::Disconnect => text::disconnect(),
            Item::LogOff => text::log_off(),
            Item::Password => text::password(),
            Item::TaskManager => text::task_manager(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Item(Item),
    Cancel,
    /// Opens the same power choices as the lock's power button.
    Power,
    /// Glass's arrow half of the power button, its own part as on the lock.
    PowerMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Tab {
        back: bool,
    },
    Enter,
    Escape,
    /// A letter typed alone, or with Alt: picks the item it is the access key of.
    Letter(char),
    /// Alt pressed, alone or before a key: the labels underline their access keys.
    Alt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Redraw,
    /// Cancel or Escape: the page goes and nothing else happens.
    Close,
    Pick(Item),
    Power,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Security {
    pub interface: Interface,
    /// Disconnect stands in Switch User's place.
    pub disconnect: bool,
    /// The items the machine cannot do.
    pub greyed: Vec<Item>,
    pub focus: Part,
    pub lit: Option<(Part, Interaction)>,
    /// The labels underline their access keys: the host sets it for a page opened from the
    /// keyboard, and Alt brings the underlines out for the page's life.
    pub underlined: bool,
}

impl Security {
    /// Focused on its first item that is not greyed.
    pub fn new(interface: Interface, greyed: Vec<Item>) -> Security {
        let mut m = Security {
            interface,
            disconnect: false,
            greyed,
            focus: Part::Cancel,
            lit: None,
            underlined: false,
        };
        m.focus = m.stops()[0];
        m
    }

    /// The page's items, in order.
    pub fn items(&self) -> [Item; 5] {
        let second = match self.disconnect {
            true => Item::Disconnect,
            false => Item::SwitchUser,
        };
        [
            Item::Lock,
            second,
            Item::LogOff,
            Item::Password,
            Item::TaskManager,
        ]
    }

    pub fn live(&self, part: Part) -> bool {
        match part {
            Part::Item(i) => !self.greyed.contains(&i),
            Part::Cancel | Part::Power | Part::PowerMenu => true,
        }
    }

    /// The parts Tab visits, in order: the live items, Cancel, the power button and, on Glass,
    /// its arrow. Classic's power button stands in its rows of items, so it comes before Cancel.
    pub fn stops(&self) -> Vec<Part> {
        let end: &[Part] = match self.interface {
            Interface::Classic => &[Part::Power, Part::Cancel],
            Interface::Blue => &[Part::Cancel, Part::Power],
            Interface::Glass => &[Part::Cancel, Part::Power, Part::PowerMenu],
        };
        (self.items().into_iter().map(Part::Item))
            .chain(end.iter().copied())
            .filter(|&p| self.live(p))
            .collect()
    }

    /// The part's name, for a reader and the painters.
    pub fn name_of(&self, part: Part) -> String {
        match part {
            Part::Item(i) => i.label(),
            Part::Cancel => text::cancel(),
            Part::Power => power_name(self.interface),
            Part::PowerMenu => crate::logon::text::power_options(),
        }
    }

    pub fn key(&mut self, key: Key) -> Event {
        let stops = self.stops();
        let at = stops.iter().position(|&p| p == self.focus).unwrap_or(0);
        let step = |by: isize| stops[(at as isize + by).rem_euclid(stops.len() as isize) as usize];
        let to = match key {
            Key::Escape => return Event::Close,
            Key::Alt if self.underlined => return Event::None,
            Key::Alt => {
                self.underlined = true;
                return Event::Redraw;
            }
            Key::Enter => return self.activate(self.focus),
            Key::Up | Key::Tab { back: true } => step(-1),
            Key::Down | Key::Tab { back: false } => step(1),
            Key::Letter(c) => {
                let c = c.to_lowercase().next();
                let hit = (self.items().into_iter())
                    .find(|i| access_key(&i.label()) == c && self.live(Part::Item(*i)));
                return match hit {
                    Some(i) => self.activate(Part::Item(i)),
                    None => Event::None,
                };
            }
        };
        self.focus_on(to)
    }

    /// The pointer over `part`, or off the page's parts.
    pub fn hover(&mut self, part: Option<Part>) -> Event {
        let lit = part
            .filter(|&p| self.live(p))
            .map(|p| (p, Interaction::Hot));
        if lit == self.lit {
            return Event::None;
        }
        self.lit = lit;
        Event::Redraw
    }

    /// A press on `part`: it takes the focus and does what it does.
    pub fn click(&mut self, part: Option<Part>) -> Event {
        match part.filter(|&p| self.live(p)) {
            Some(p) => {
                self.focus = p;
                self.activate(p)
            }
            None => Event::None,
        }
    }

    fn activate(&self, part: Part) -> Event {
        match part {
            _ if !self.live(part) => Event::None,
            Part::Item(i) => Event::Pick(i),
            Part::Cancel => Event::Close,
            Part::Power | Part::PowerMenu => Event::Power,
        }
    }

    fn focus_on(&mut self, part: Part) -> Event {
        if part == self.focus {
            return Event::None;
        }
        self.focus = part;
        Event::Redraw
    }
}

/// The power button's name in `interface`: the words the lock's power button says.
fn power_name(interface: Interface) -> String {
    use crate::logon::text as logon;
    match interface {
        Interface::Classic => logon::shut_down(),
        Interface::Blue => logon::turn_off(),
        Interface::Glass => logon::power_off(),
    }
}

/// The page's parts on its output, design px in the output's space; `dialog` is Classic's box.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SecurityLayout {
    pub output: Rect,
    pub dialog: Option<Rect>,
    pub parts: Vec<(Part, Rect)>,
}

impl SecurityLayout {
    pub fn rect(&self, part: Part) -> Option<Rect> {
        (self.parts.iter())
            .find(|(p, _)| *p == part)
            .map(|&(_, r)| r)
    }
}

pub fn hit(l: &SecurityLayout, x: i32, y: i32) -> Option<Part> {
    (l.parts.iter())
        .find(|(_, r)| r.contains(x, y))
        .map(|&(p, _)| p)
}

/// The page's buttons under `parent`, greyed ones disabled; the focused one's id.
pub fn access(m: &Security, l: &SecurityLayout, tree: &mut Tree, parent: NodeId) -> Option<NodeId> {
    let parent = match l.dialog {
        Some(r) => tree.push(
            parent,
            "dialog",
            ax::titled(Role::Dialog, r, &text::title()),
        ),
        None => parent,
    };
    let mut focus = None;
    for &(part, r) in &l.parts {
        let node = ax::button(r, &m.name_of(part), m.live(part), false);
        let id = tree.push(parent, part, node);
        if part == m.focus {
            focus = Some(id);
        }
    }
    focus
}

#[cfg(test)]
mod tests;
