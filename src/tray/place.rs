//! Where an item sits: on the bar, behind the ^ cell, or nowhere (a system icon turned off).
//!
//! The state file keeps [`Order`] as `tray_row`, so an item's cell does not depend on which program
//! registered first at login.

use super::{Notification, Remembered, TrayItem};
use crate::compositor::State;
use reprisekit::controls::traycustomize::Behaviour;
use reprisekit::trayart::SystemIcon;
use std::collections::BTreeMap;

/// How many keys [`Order`] keeps; past it the leftmost key no registered item has goes.
const ORDER_KEYS: usize = 64;

/// The item ids of Reprise's own tray programs. An item with one of them, served by that
/// installed program ([`TrayItem::ours`]), first takes its place right of every other item.
pub const REPRISE_ITEMS: [&str; 8] = [
    "reprise-network",
    "reprise-sound",
    "reprise-power",
    "reprise-bluetooth",
    "reprise-phone",
    "reprise-printers",
    "reprise-updates",
    "reprise-drives",
];

/// The tray item keys left to right.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Order(Vec<String>);

impl Order {
    pub fn new(row: Vec<String>) -> Self {
        Order(row)
    }

    pub fn keys(&self) -> &[String] {
        &self.0
    }

    pub fn rank(&self, key: &str) -> usize {
        self.0.iter().position(|k| k == key).unwrap_or(self.0.len())
    }

    /// Adds `key` if new: last when `ours`, else in front of the Reprise items that end the row.
    /// True if the order changed.
    pub fn note(&mut self, key: &str, ours: bool, registered: impl Fn(&str) -> bool) -> bool {
        if self.0.iter().any(|k| k == key) {
            return false;
        }
        let at = if ours {
            self.0.len()
        } else {
            let theirs = self.0.iter().rposition(|k| !is_reprise(k));
            theirs.map_or(0, |i| i + 1)
        };
        self.0.insert(at, key.to_string());
        if self.0.len() > ORDER_KEYS
            && let Some(at) = self.0.iter().position(|k| k != key && !registered(k))
        {
            self.0.remove(at);
        }
        true
    }

    /// Moves `key` in front of `before`, else just after `after`. True if the order changed.
    pub fn move_key(&mut self, key: &str, before: Option<&str>, after: Option<&str>) -> bool {
        let was = self.0.clone();
        self.0.retain(|k| k != key);
        let find =
            |row: &[String], k: Option<&str>| k.and_then(|k| row.iter().position(|x| x == k));
        let at = match (find(&self.0, before), find(&self.0, after)) {
            (Some(i), _) => i,
            (None, Some(i)) => i + 1,
            (None, None) => self.0.len(),
        };
        self.0.insert(at, key.to_string());
        self.0 != was
    }

    pub(super) fn sort(&self, list: &mut [TrayItem]) {
        list.sort_by_cached_key(|i| self.rank(&i.key));
    }
}

fn is_reprise(key: &str) -> bool {
    REPRISE_ITEMS.contains(&key)
}

pub fn overflow_enabled(config: &crate::config::Config) -> bool {
    config.taskbar.tray_overflow
}

pub fn chevron_shown(state: &State) -> bool {
    shows_chevron(&state.config, state.tray.as_ref().map_or(0, |t| t.hidden.len()))
}

pub(super) fn shows_chevron(config: &crate::config::Config, hidden: usize) -> bool {
    overflow_enabled(config) && hidden > 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Bar,
    Hidden,
    /// A system icon turned off (`[taskbar] icons_off`): drawn nowhere.
    Off,
}

pub fn behaviour_of(choices: &BTreeMap<String, Remembered>, item: &TrayItem) -> Behaviour {
    choices.get(&item.key).map_or(Behaviour::Auto, |r| r.behaviour)
}

pub(super) fn calls(item: &TrayItem, behaviour: Behaviour) -> bool {
    item.needs_attention && behaviour.balloons()
}

pub(super) fn placement(item: &TrayItem, behaviour: Behaviour, overflow: bool) -> Place {
    if overflow && behaviour.hidden(item.passive) && !calls(item, behaviour) {
        Place::Hidden
    } else {
        Place::Bar
    }
}

/// [`placement`], unless `item` shows the picture of a system icon in `off`.
pub fn place(item: &TrayItem, behaviour: Behaviour, overflow: bool, off: &[SystemIcon]) -> Place {
    let system = item.art.and_then(SystemIcon::of_art);
    if system.is_some_and(|i| off.contains(&i)) {
        Place::Off
    } else {
        placement(item, behaviour, overflow)
    }
}

/// What a fresh copy of an item changes in its tray cell. The tooltip, title, menu and pid are
/// read when used, never drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    None,
    /// Only Passive or NeedsAttention: the icons drawn for each status stay valid.
    Status,
    /// A new item, or other icon sources, attention icon or overlay.
    Icon,
}

fn change(old: &TrayItem, new: &TrayItem) -> Change {
    let icon_alike = old.pixmaps == new.pixmaps
        && old.named == new.named
        && old.icon_name == new.icon_name
        && old.icon_theme_path == new.icon_theme_path
        && old.attention == new.attention
        && old.overlay == new.overlay
        && old.art == new.art;
    if !icon_alike {
        Change::Icon
    } else if old.passive != new.passive || old.needs_attention != new.needs_attention {
        Change::Status
    } else {
        Change::None
    }
}

/// Puts a fresh copy of an item at `place`. A known item keeps its cell; one entering a list goes
/// after every item `order` ranks with or before it.
pub(super) fn merge_item(
    [items, hidden, off]: [&mut Vec<TrayItem>; 3],
    order: &Order,
    item: TrayItem,
    place: Place,
) -> Change {
    let changed = (items.iter().chain(hidden.iter()).chain(off.iter()))
        .find(|i| i.id == item.id)
        .map_or(Change::Icon, |old| change(old, &item));
    let (to, from) = match place {
        Place::Bar => (items, [hidden, off]),
        Place::Hidden => (hidden, [items, off]),
        Place::Off => (off, [items, hidden]),
    };
    for l in from {
        l.retain(|i| i.id != item.id);
    }
    match to.iter().position(|i| i.id == item.id) {
        Some(i) => to[i] = item,
        None => {
            let rank = order.rank(&item.key);
            let at = to.partition_point(|i| order.rank(&i.key) <= rank);
            to.insert(at, item);
        }
    }
    changed
}

/// Places every item again, after the choices, `[taskbar] tray_overflow` or `icons_off` changed.
pub fn replace_all(state: &mut State) {
    let overflow = overflow_enabled(&state.config);
    let off = &state.config.taskbar.icons_off;
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    let lists = [&mut tray.items, &mut tray.hidden, &mut tray.off];
    arrange(lists, &tray.choices, &tray.order, overflow, off);
    state.redraw_taskbars();
}

pub(super) fn arrange(
    mut lists: [&mut Vec<TrayItem>; 3],
    choices: &BTreeMap<String, Remembered>,
    order: &Order,
    overflow: bool,
    off: &[SystemIcon],
) {
    let all: Vec<TrayItem> = (lists.iter_mut()).flat_map(|l| l.drain(..)).collect();
    let [items, hidden, turned_off] = lists;
    for i in all {
        match place(&i, behaviour_of(choices, &i), overflow, off) {
            Place::Bar => items.push(i),
            Place::Hidden => hidden.push(i),
            Place::Off => turned_off.push(i),
        }
    }
    order.sort(items);
    order.sort(hidden);
}

pub fn mutes(state: &State, n: &Notification) -> bool {
    let Some(tray) = state.tray.as_ref() else {
        return false;
    };
    overflow_enabled(&state.config) && muted(&tray.choices, tray.all(), n)
}

/// Whether a Mute in `choices` is for the program sending `n`: one of `items` under such a choice,
/// or the choice itself, runs as the same app, or, where one side knows no app, has its program
/// key or (an item only) its process.
pub(super) fn muted<'a>(
    choices: &BTreeMap<String, Remembered>,
    items: impl IntoIterator<Item = &'a TrayItem>,
    n: &Notification,
) -> bool {
    let sends = |app: Option<&str>, key: &str, pid: Option<i32>| match (app, n.app_id.as_deref()) {
        (Some(a), Some(b)) => a == b,
        _ => key == n.key || pid.is_some_and(|p| n.pid == Some(p)),
    };
    let mutes = |r: &Remembered| !r.behaviour.balloons();
    let item = |i: &TrayItem| choices.get(&i.key).is_some_and(mutes);
    (items.into_iter()).any(|i| item(i) && sends(i.app_id.as_deref(), &i.key, i.pid))
        || (choices.iter()).any(|(key, r)| mutes(r) && sends(r.app_id.as_deref(), key, None))
}
