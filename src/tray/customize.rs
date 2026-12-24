use super::builtin::Builtin;
use super::icons::art_sources;
use super::{TrayItem, behaviour_of, overflow_enabled, replace_all};
use crate::compositor::State;
use crate::icontheme::IconCache;
use reprisekit::controls::shellview;
use reprisekit::controls::traycustomize::{
    Behaviour, Choices, Entry, List, TrayCustomize, Wording,
};
use reprisekit::icon::IconSource;
use reprisekit::interface::Interface;
use reprisekit::trayart::{SystemIcon, TrayArt};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remembered {
    pub behaviour: Behaviour,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Set when `icon` is a host item's own or a desktop entry's. A row without it may hold a
    /// path a sandboxed app sent, so [`trusted_icons`] drops such a path.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub icon_trusted: bool,
    /// The item's [`TrayItem::app_id`], so a Mute holds while no item of it is registered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    /// The item's [`TrayItem::art`] id, for an interface with its own picture for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art: Option<String>,
}

impl Remembered {
    fn art(&self) -> Option<TrayArt> {
        self.art.as_deref().and_then(TrayArt::from_item)
    }
}

/// Drops the path icons of rows without `icon_trusted`.
pub fn trusted_icons(mut choices: BTreeMap<String, Remembered>) -> BTreeMap<String, Remembered> {
    for r in choices.values_mut() {
        if !r.icon_trusted && r.icon.as_deref().is_some_and(|i| i.contains('/')) {
            r.icon = None;
        }
        r.icon_trusted = true;
    }
    choices
}

fn item_name(item: &TrayItem) -> &str {
    first_line(&[&item.tooltip, &item.title, &item.key])
}

fn first_line<'a>(texts: &[&'a String]) -> &'a str {
    texts
        .iter()
        .find_map(|s| s.lines().map(str::trim).find(|l| !l.is_empty()))
        .unwrap_or("")
}

/// A name and the line under it. Glass names the item by its title with its tip below; Classic
/// lists it by its tip.
fn live_words(w: Wording, i: &TrayItem) -> (String, String) {
    match w {
        Wording::Glass => (
            first_line(&[&i.title, &i.key]).to_string(),
            first_line(&[&i.tooltip]).to_string(),
        ),
        Wording::Classic => (item_name(i).to_string(), String::new()),
    }
}

/// The kept name, else the key; Glass repeats it below.
fn past_words(w: Wording, key: &str, r: &Remembered) -> (String, String) {
    let name = if r.name.is_empty() { key } else { &r.name };
    let detail = match w {
        Wording::Glass => name.to_string(),
        Wording::Classic => String::new(),
    };
    (name.to_string(), detail)
}

pub fn customize(state: &mut State) {
    crate::trayflyout::close(state);
    let list = shellview::list_icon_px(state.config.theme.controls().text);
    let stand_in = stand_in(&mut state.icons, list);
    let Some(tray) = state.tray.as_ref() else {
        return;
    };
    let theme = &state.config.theme;
    let interface = state.config.interface;
    let wording = Wording::of(theme);
    let mut keys = std::collections::HashSet::new();
    let current: Vec<Entry> = tray
        .all()
        .map(|i| {
            keys.insert(i.key.clone());
            let (name, detail) = live_words(wording, i);
            Entry {
                key: i.key.clone(),
                name,
                detail,
                icon: live_icon(interface, i, list, &stand_in),
                passive: i.passive,
                behaviour: behaviour_of(&tray.choices, i),
            }
        })
        .collect();
    let past_keys: Vec<(String, Remembered)> = tray
        .choices
        .iter()
        .filter(|(k, _)| !keys.contains(*k))
        .map(|(k, r)| (k.clone(), r.clone()))
        .collect();
    let all_icons = (wording == Wording::Glass).then(|| !overflow_enabled(&state.config));
    let metrics = theme.controls();
    let past = past_keys
        .into_iter()
        .map(|(key, r)| {
            let icon = past_row_icon(&mut state.icons, interface, &r, list);
            let (name, detail) = past_words(wording, &key, &r);
            Entry {
                name,
                detail,
                key,
                icon,
                passive: false,
                behaviour: r.behaviour,
            }
        })
        .collect();
    let t = TrayCustomize::new(wording, current, past, all_icons, metrics);
    state.open_dialog(crate::dialog::Dialog::tray_customize(t));
}

/// After the Customize dialog's OK. An Auto pick forgets its key; any other keeps the name, icon
/// and app of the registered item with that key, or what was kept before.
pub(super) fn remember(
    choices: &mut BTreeMap<String, Remembered>,
    picked: &[(String, Behaviour)],
    current: &[&TrayItem],
) {
    for (key, b) in picked {
        if *b == Behaviour::Auto {
            choices.remove(key);
            continue;
        }
        let kept = choices.remove(key);
        let (name, icon, app_id, art) = match current.iter().find(|i| i.key == *key) {
            Some(i) => (
                item_name(i).to_string(),
                i.saved_icon.clone(),
                i.app_id.clone(),
                i.art.map(|a| a.id()),
            ),
            None => kept.map_or_else(
                || (key.clone(), None, None, None),
                |r| (r.name, r.icon, r.app_id, r.art),
            ),
        };
        choices.insert(
            key.clone(),
            Remembered {
                behaviour: *b,
                name,
                icon,
                icon_trusted: true,
                app_id,
                art,
            },
        );
    }
}

/// Over the Customize dialog `customize`, On or Off as `[taskbar] icons_off` has them.
pub fn system_icons(state: &mut State, customize: Option<u64>) {
    let theme = &state.config.theme;
    let (wording, metrics) = (Wording::of(theme), theme.controls());
    let entries = system_entries(state, wording);
    let t = TrayCustomize::system(wording, entries, metrics);
    state.open_dialog_over_id(crate::dialog::Dialog::tray_customize(t), customize);
}

/// With the item's picture and tip while one shows the icon (the clock its date), else a picture of
/// its own.
fn system_entries(state: &mut State, w: Wording) -> Vec<Entry> {
    let interface = state.config.interface;
    let list = shellview::list_icon_px(state.config.theme.controls().text);
    let off = state.config.taskbar.icons_off.clone();
    let stand_in = stand_in(&mut state.icons, list);
    let items: Vec<TrayItem> = (state.tray.iter())
        .flat_map(|t| t.all())
        .filter(|i| i.art.and_then(SystemIcon::of_art).is_some())
        .cloned()
        .collect();
    SystemIcon::ALL
        .into_iter()
        .map(|icon| {
            let item = (items.iter()).find(|i| i.art.and_then(SystemIcon::of_art) == Some(icon));
            let cell = match icon {
                SystemIcon::Layout => Some(Builtin::Layout),
                SystemIcon::Notifications => Some(Builtin::Notifications),
                _ => None,
            };
            let detail = match (w, item) {
                (Wording::Classic, _) => String::new(),
                (Wording::Glass, Some(i)) => first_line(&[&i.tooltip]).to_string(),
                (Wording::Glass, None) if icon == SystemIcon::Clock => crate::taskbar::date_text(),
                (Wording::Glass, None) => (cell.and_then(|b| super::builtin::label(state, b)))
                    .and_then(|tip| tip.lines().next().map(str::to_string))
                    .unwrap_or_default(),
            };
            let picture = match item {
                Some(i) => live_icon(interface, i, list, &stand_in),
                None => {
                    let art = icon
                        .art()
                        .map(|a| art_sources(interface, a, &list_sizes(list)));
                    art.unwrap_or_else(|| past_icon(&mut state.icons, Some(theme_icon(icon)), list))
                        .into()
                }
            };
            Entry {
                key: icon.name().into(),
                name: icon.label(),
                detail,
                icon: picture,
                passive: false,
                behaviour: if off.contains(&icon) {
                    Behaviour::Hide
                } else {
                    Behaviour::Show
                },
            }
        })
        .collect()
}

/// The theme icon a system icon's row wears while no item draws it.
fn theme_icon(icon: SystemIcon) -> &'static str {
    match icon {
        SystemIcon::Clock => "preferences-system-time",
        SystemIcon::Volume => "audio-volume-high",
        SystemIcon::Network => "network-wired",
        SystemIcon::Power => "battery-full",
        SystemIcon::Layout => "input-keyboard",
        SystemIcon::Notifications => "preferences-system-notifications",
    }
}

/// In [`SystemIcon::ALL`]'s order.
pub(super) fn picked_off(picked: &[(String, Behaviour)]) -> Vec<SystemIcon> {
    let off = |i: &SystemIcon| (picked.iter()).any(|(k, b)| k == i.name() && *b == Behaviour::Hide);
    SystemIcon::ALL.into_iter().filter(off).collect()
}

pub fn apply_choices(state: &mut State, picked: Choices) {
    if picked.list == List::System {
        let off = picked_off(&picked.behaviours);
        if off != state.config.taskbar.icons_off {
            crate::configwrite::save_icons_off(&state.config_path, off.clone());
            state.config.taskbar.icons_off = off;
            replace_all(state);
            crate::access::touch(state);
        }
        return;
    }
    if let Some(all) = picked.all_icons
        && all == state.config.taskbar.tray_overflow
    {
        state.config.taskbar.tray_overflow = !all;
        let key = repriseconf::key("taskbar", "tray_overflow");
        crate::configwrite::save_flag(&state.config_path, key, !all);
    }
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    let current: Vec<&TrayItem> = tray.all().collect();
    let mut choices = tray.choices.clone();
    remember(&mut choices, &picked.behaviours, &current);
    if choices != tray.choices {
        if let Some(read) = crate::state::Read::of(state.persisted.as_ref()) {
            crate::state::save_tray_icons(read, &choices);
        }
        tray.choices = choices;
    }
    replace_all(state);
}

/// As a Customize OK picking `b` would. An open Customize dialog's row shows `b` too, so the
/// dialog's OK does not undo it.
pub(super) fn pick(state: &mut State, key: String, b: Behaviour) {
    let mut redraw = Vec::new();
    for (n, v) in state.dialogs.views.iter_mut().enumerate() {
        if let Some(t) = v.dialog.tray_mut().filter(|t| t.list == List::Items)
            && t.set_behaviour(&key, b)
        {
            redraw.push(n);
        }
    }
    for n in redraw {
        state.redraw_dialog(n);
    }
    let behaviours = vec![(key, b)];
    let list = List::Items;
    apply_choices(
        state,
        Choices {
            list,
            behaviours,
            all_icons: None,
        },
    );
    crate::access::touch(state);
}

/// For open Customize and system icons' lists. `keys` are icon files or theme names.
pub(crate) fn customize_icon_landed(state: &mut State, keys: &[&str]) {
    let lists =
        |l| (state.dialogs.views.iter()).any(|v| v.dialog.tray().is_some_and(|t| t.list == l));
    let system =
        lists(List::System).then(|| system_entries(state, Wording::of(&state.config.theme)));
    let stand_in_landed = keys.contains(&crate::icon::STAND_IN);
    let Some(tray) = state.tray.as_ref() else {
        return;
    };
    let i = state.config.interface;
    let items: Vec<&TrayItem> = tray.all().collect();
    let mut refilled = Vec::new();
    for (n, v) in state.dialogs.views.iter_mut().enumerate() {
        let Some(t) = v.dialog.tray_mut() else {
            continue;
        };
        let changed = match &system {
            Some(system) if t.list == List::System => take_system(t, system),
            _ if t.list == List::System => false,
            _ if stand_in_landed => {
                let stand_in = stand_in(&mut state.icons, shellview::list_icon_px(t.metrics.text));
                let live = |key: &str, list| {
                    (items.iter().find(|item| item.key == key))
                        .map(|item| live_icon(i, item, list, &stand_in))
                };
                repicture(t, live, &tray.choices, &mut state.icons, i);
                true
            }
            _ => (keys.iter()).fold(false, |r, k| {
                refill_past(t, &tray.choices, &mut state.icons, k, i) | r
            }),
        };
        if changed {
            refilled.push(n);
        }
    }
    for n in refilled {
        state.redraw_dialog(n);
    }
}

/// `system` is [`system_entries`] as of now; true if any row changed.
fn take_system(t: &mut TrayCustomize, system: &[Entry]) -> bool {
    let mut changed = false;
    for e in &mut t.entries {
        if let Some(f) = system.iter().find(|f| f.key == e.key)
            && (e.icon != f.icon || e.detail != f.detail)
        {
            (e.icon, e.detail) = (f.icon.clone(), f.detail.clone());
            changed = true;
        }
    }
    changed
}

/// Open lists take the interface's words and pictures.
pub(crate) fn customize_interface_changed(state: &mut State) {
    let w = Wording::of(&state.config.theme);
    let system_open = (state.dialogs.views.iter())
        .any(|v| v.dialog.tray().is_some_and(|t| t.list == List::System));
    let system = if system_open {
        system_entries(state, w)
    } else {
        Vec::new()
    };
    let Some(tray) = state.tray.as_ref() else {
        return;
    };
    let i = state.config.interface;
    let items: Vec<&TrayItem> = tray.all().collect();
    let mut redrawn = Vec::new();
    for (n, v) in state.dialogs.views.iter_mut().enumerate() {
        let Some(t) = v.dialog.tray_mut() else {
            continue;
        };
        if t.list == List::System {
            take_system(t, &system);
        } else {
            let stand_in = stand_in(&mut state.icons, shellview::list_icon_px(t.metrics.text));
            let live = |key: &str, list| {
                (items.iter().find(|item| item.key == key))
                    .map(|item| live_icon(i, item, list, &stand_in))
            };
            repicture(t, live, &tray.choices, &mut state.icons, i);
            reword(t, w, &items, &tray.choices);
        }
        redrawn.push(n);
    }
    for n in redrawn {
        state.redraw_dialog(n);
    }
}

/// A live row's words come from `items`, a remembered one's from `choices`.
pub(super) fn reword(
    t: &mut TrayCustomize,
    w: Wording,
    items: &[&TrayItem],
    choices: &BTreeMap<String, Remembered>,
) {
    let current = t.current;
    for (row, e) in t.entries.iter_mut().enumerate() {
        let words = if row < current {
            (items.iter().find(|i| i.key == e.key)).map(|i| live_words(w, i))
        } else {
            (choices.get(&e.key)).map(|r| past_words(w, &e.key, r))
        };
        if let Some((name, detail)) = words {
            (e.name, e.detail) = (name, detail);
        }
    }
}

/// `live` draws the icon of a key's item at the list's px; a remembered row takes its art or kept
/// icon from `choices`.
pub(super) fn repicture(
    t: &mut TrayCustomize,
    live: impl Fn(&str, i32) -> Option<Arc<[IconSource]>>,
    choices: &BTreeMap<String, Remembered>,
    icons: &mut IconCache,
    i: Interface,
) {
    let list = shellview::list_icon_px(t.metrics.text);
    let current = t.current;
    for (row, e) in t.entries.iter_mut().enumerate() {
        let icon = if row < current {
            live(&e.key, list)
        } else {
            (choices.get(&e.key)).map(|r| past_row_icon(icons, i, r, list))
        };
        if let Some(icon) = icon {
            e.icon = icon;
        }
    }
}

/// As the bar draws it: the art's picture under interface `i`, else the pixmaps, the named icon,
/// `stand_in`.
pub(super) fn live_icon(
    i: Interface,
    item: &TrayItem,
    list: i32,
    stand_in: &Arc<[IconSource]>,
) -> Arc<[IconSource]> {
    match (item.art).map(|a| art_sources(i, a, &list_sizes(list))) {
        Some(art) => art.into(),
        None if !item.pixmaps.is_empty() => item.pixmaps.clone(),
        None if !item.named.is_empty() => item.named.clone(),
        None => stand_in.clone(),
    }
}

fn stand_in(icons: &mut IconCache, list: i32) -> Arc<[IconSource]> {
    past_icon(icons, None, list).into()
}

fn past_row_icon(
    icons: &mut IconCache,
    i: Interface,
    r: &Remembered,
    list: i32,
) -> Arc<[IconSource]> {
    past_art(i, r, list)
        .unwrap_or_else(|| past_icon(icons, r.icon.as_deref(), list))
        .into()
}

/// For remembered rows whose kept icon is `file`, unless interface `i` draws their art; true if any
/// changed.
pub(super) fn refill_past(
    t: &mut TrayCustomize,
    choices: &BTreeMap<String, Remembered>,
    icons: &mut IconCache,
    file: &str,
    i: Interface,
) -> bool {
    let current = t.current;
    let list = shellview::list_icon_px(t.metrics.text);
    let mut refilled = false;
    for e in &mut t.entries[current..] {
        let Some(r) = choices.get(&e.key) else {
            continue;
        };
        if r.icon.as_deref() == Some(file) && past_art(i, r, list).is_none() {
            e.icon = past_icon(icons, Some(file), list).into();
            refilled = true;
        }
    }
    refilled
}

/// 16 and 32 px, and the list's px at scale 1 and 2.
fn list_sizes(list: i32) -> Vec<i32> {
    let mut sizes = vec![16, 32, list, 2 * list];
    sizes.sort_unstable();
    sizes.dedup();
    sizes
}

/// None without art.
pub(super) fn past_art(i: Interface, r: &Remembered, list: i32) -> Option<Vec<IconSource>> {
    Some(art_sources(i, r.art()?, &list_sizes(list)))
}

/// Never read or drawn from an SVG on the loop: one not ready yet shows the stand-in until
/// [`customize_icon_landed`] refills the row.
pub(super) fn past_icon(icons: &mut IconCache, name: Option<&str>, list: i32) -> Vec<IconSource> {
    let name = name.unwrap_or(crate::icon::STAND_IN);
    list_sizes(list)
        .into_iter()
        .filter_map(|px| crate::icon::unread(icons, name, px))
        .map(|c| IconSource::from(std::sync::Arc::unwrap_or_clone(c)))
        .collect()
}
