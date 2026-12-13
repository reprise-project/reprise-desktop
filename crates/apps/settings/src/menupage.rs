//! The Start Menu page: the menu's style, then what that style lets you change. The Classic
//! style shows its banner and the menu as a tree with Add, Rename, Remove and Move buttons;
//! buttons edit the pending menu and the tree in step, and Apply writes it as
//! [`crate::startmenu::write`] does. A filled folder's fixed rows (Control Panel's Settings
//! pages) are listed under it, the hidden ones marked; on one of them Remove reads Hide or Show
//! and the other buttons grey. The Blue and Glass styles show their places, the power
//! button, the number of frequent programs and Clear Recent Items. The page is rebuilt when the
//! style crosses between them ([`follow`]); the Quick Launch group under it stays.

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{Control, Form, Item};
use reprisekit::controls::menu::expand_label;
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::propsheet::PropSheet;
use reprisekit::controls::treeview::{self, Node, Style, TreeView};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{escape_mnemonic, split_mnemonic};

use crate::model::{STARTMENU_POWERS, STARTMENU_STYLES, Settings};
use crate::pages::{Area, GROUP_GAP, GX, X, choice, edit, spin};
use crate::registry::Page;
use crate::startmenu::{self, Entry, Target};
use reprisekit::tr;

pub const TREE: &str = "sm_tree";
pub const ADD: &str = "sm_add";
pub const FOLDER: &str = "sm_folder";
pub const RENAME: &str = "sm_rename";
pub const REMOVE: &str = "sm_remove";
pub const UP: &str = "sm_up";
pub const DOWN: &str = "sm_down";
pub const POWER: &str = "startmenu_power";
pub const PROGRAMS: &str = "startmenu_programs";
pub const CLEAR_RECENT: &str = "sm_clear_recent";
/// The Blue and Glass places' check boxes, each with the `startmenu_places` name it stands for.
pub const PLACES: [(&str, &str); 7] = [
    ("sm_place_documents", "documents"),
    ("sm_place_pictures", "pictures"),
    ("sm_place_music", "music"),
    ("sm_place_computer", "computer"),
    ("sm_place_control_panel", "control-panel"),
    ("sm_place_printers", "printers"),
    ("sm_place_run", "run"),
];

pub fn tree_rect(a: Area) -> Rect {
    Rect::new(X, 100, a.w - BUTTON_W - 8, 168 + a.dh)
}
const BUTTON_STEP: i32 = BUTTON_H + 4;
const PLACE_PITCH: i32 = 18;

pub fn new_folder_text() -> String {
    tr!("menupage-new-folder")
}
fn separator() -> String {
    tr!("menupage-separator")
}
fn root() -> String {
    tr!("menupage-start-menu")
}
fn hidden(label: &str) -> String {
    tr!("menupage-hidden-row", label = label)
}

fn place_label(name: &str) -> String {
    match name {
        "documents" => tr!("menupage-place-documents"),
        "pictures" => tr!("menupage-place-pictures"),
        "music" => tr!("menupage-place-music"),
        "computer" => tr!("menupage-place-computer"),
        "control-panel" => tr!("menupage-place-control-panel"),
        "printers" => tr!("menupage-place-printers"),
        _ => tr!("menupage-place-run"),
    }
}

/// The page for the Classic style's menu (`classic`) or the Blue and Glass menus'.
pub fn page(a: Area, classic: bool) -> Form {
    let style = choice(
        "startmenu_style",
        X + 114,
        44,
        a.combo(Area::MIN.w - 114),
        STARTMENU_STYLES,
    );
    let below_style = style.rect.bottom() + GROUP_GAP;
    let mut items = vec![
        Item::label_at(
            "startmenu_style_label",
            X,
            48,
            110,
            &tr!("menupage-start-menu-style"),
        ),
        style,
    ];
    if classic {
        items.extend(classic_items(a));
    } else {
        items.extend(panel_items(a, below_style));
    }
    items.extend(crate::quickpage::items(a));
    Form::new(items)
}

fn classic_items(a: Area) -> Vec<Item> {
    let tree_rect = tree_rect(a);
    let mut items = vec![
        Item::label_at("banner_label", X, 74, 110, &tr!("menupage-banner")),
        edit("startmenu_banner", X + 114, 70, a.w - 114),
        Item::new(TREE, tree_rect, Control::Tree(tree(&[]))).named(tr!("menupage-start-menu-2")),
    ];
    let buttons = [
        (ADD, &tr!("menupage-add")),
        (FOLDER, &tr!("menupage-new-folder-2")),
        (RENAME, &tr!("menupage-rename")),
        (REMOVE, &tr!("menupage-remove")),
        (UP, &tr!("menupage-move-up")),
        (DOWN, &tr!("menupage-move-down")),
    ];
    for (i, (id, text)) in buttons.into_iter().enumerate() {
        let r = Rect::new(
            a.right() - BUTTON_W,
            tree_rect.y + i as i32 * BUTTON_STEP,
            BUTTON_W,
            BUTTON_H,
        );
        items.push(Item::button(id, r, text, true, false));
    }
    items
}

/// The places group in two columns from `top`, then the power button, the program count and
/// Clear Recent Items, all above the Quick Launch group.
fn panel_items(a: Area, top: i32) -> Vec<Item> {
    let rows = PLACES.len().div_ceil(2) as i32;
    let mut items = vec![Item::group(
        "sm_places",
        Rect::new(X, top, a.w, 24 + rows * PLACE_PITCH),
        &tr!("menupage-places"),
    )];
    for (i, (id, name)) in PLACES.into_iter().enumerate() {
        let (col, row) = (i as i32 / rows, i as i32 % rows);
        let x = GX + col * a.gw() / 2;
        items.push(Item::check(
            id,
            x,
            top + 20 + row * PLACE_PITCH,
            &place_label(name),
        ));
    }
    let y = top + 24 + rows * PLACE_PITCH + 8;
    items.extend([
        Item::label_at(
            "startmenu_power_label",
            X,
            y + 4,
            110,
            &tr!("menupage-power-button"),
        ),
        choice(POWER, X + 114, y, 120, STARTMENU_POWERS),
    ]);
    items.extend(spin(
        "startmenu_programs_label",
        PROGRAMS,
        X,
        y + 30,
        200,
        &tr!("menupage-frequent-programs"),
        (0, repriseconf::config::STARTMENU_PROGRAMS_MAX as i32),
    ));
    let w = BUTTON_W + 50;
    items.push(Item::button(
        CLEAR_RECENT,
        Rect::new(X, y + 54, w, BUTTON_H),
        &tr!("menupage-clear-recent-items"),
        true,
        false,
    ));
    items
}

/// Rebuild the page when it was built for the other kind of Start menu than `s`'s style, keeping
/// the Quick Launch list and the focus; then grey the power button under Blue, which has none.
pub fn follow(sheet: &mut PropSheet, s: &Settings) {
    let at = Page::StartMenu.index();
    let classic = s.startmenu_style == "classic";
    if sheet.pages[at].item(TREE).is_some() != classic {
        let mut new = page(Area::of(sheet), classic);
        let old = &sheet.pages[at];
        for it in &mut new.items {
            let kept = [
                crate::quickpage::LIST,
                crate::quickpage::ADD,
                crate::quickpage::REMOVE,
                crate::quickpage::UP,
                crate::quickpage::DOWN,
            ];
            if let Some(o) = kept.contains(&it.id).then(|| old.item(it.id)).flatten() {
                it.control = o.control.clone();
            }
        }
        let focused = old.focus().and_then(|f| old.items.get(f)).map(|i| i.id);
        sheet.set_page(at, new);
        let form = &mut sheet.pages[at];
        crate::pages::write_form(form, s);
        fill(form, &s.startmenu);
        if let Some(f) = focused.filter(|f| form.item(f).is_some()) {
            form.focus_id(f);
        }
    }
    let form = &mut sheet.pages[at];
    for id in ["startmenu_power_label", POWER] {
        form.set_enabled(id, s.startmenu_style == "glass");
    }
}

/// Whether the page shows the Classic menu's tree.
pub fn has_tree(form: &Form) -> bool {
    form.item(TREE).is_some()
}

pub fn shown(e: &Entry) -> String {
    shown_as(e, &user_name())
}

/// The tree's text for `e` with `{user}` filled in; the entry's label keeps the placeholder.
pub fn shown_as(e: &Entry, user: &str) -> String {
    match e.label() {
        Some(l) => split_mnemonic(&expand_label(l, &escape_mnemonic(user))).0,
        None => separator(),
    }
}

fn user_name() -> String {
    reprisefs::sysinfo::own_name()
        .unwrap_or_default()
        .to_string()
}

fn nodes(entries: &[Entry]) -> Vec<Node> {
    entries.iter().map(node).collect()
}

fn node(e: &Entry) -> Node {
    let kids = match e.items() {
        Some(v) => nodes(v),
        None => fixed_nodes(e),
    };
    Node {
        has_children: !kids.is_empty(),
        children: kids,
        ..Node::new(&shown(e), false)
    }
}

fn fixed_node(f: &Entry, on: bool) -> Node {
    let label = match on {
        true => shown(f),
        false => hidden(&shown(f)),
    };
    Node::new(&label, false)
}

fn fixed_nodes(e: &Entry) -> Vec<Node> {
    (startmenu::fixed_rows(e).iter())
        .map(|(f, on)| fixed_node(f, *on))
        .collect()
}

fn tree(entries: &[Entry]) -> TreeView {
    let root = Node {
        has_children: true,
        expanded: true,
        children: nodes(entries),
        ..Node::new(&root(), true)
    };
    TreeView::new(vec![root], Style::Classic)
}

fn tv(form: &Form) -> Option<&TreeView> {
    match form.item(TREE).map(|i| &i.control) {
        Some(Control::Tree(tv)) => Some(tv),
        _ => None,
    }
}

fn tv_mut(form: &mut Form) -> Option<&mut TreeView> {
    match form.item_mut(TREE).map(|i| &mut i.control) {
        Some(Control::Tree(tv)) => Some(tv),
        _ => None,
    }
}

pub fn fill(form: &mut Form, entries: &[Entry]) {
    if let Some(t) = tv_mut(form) {
        *t = tree(entries);
    }
    sync(form, entries);
}

pub fn selected(form: &Form) -> Option<Vec<usize>> {
    let sel = tv(form)?.selected.as_ref()?;
    Some(sel.get(1..)?.to_vec())
}

/// The picked row when it is a fixed row of a filled folder: the folder's path and the row's
/// place in [`startmenu::fixed_rows`].
fn fixed_pick(form: &Form, entries: &[Entry]) -> Option<(Vec<usize>, usize)> {
    let p = selected(form)?;
    let (&k, parent) = p.split_last()?;
    let rows = startmenu::fixed_rows(startmenu::get(entries, parent)?);
    (k < rows.len()).then(|| (parent.to_vec(), k))
}

pub fn sync(form: &mut Form, entries: &[Entry]) {
    if let Some((parent, k)) = fixed_pick(form, entries) {
        let on = startmenu::get(entries, &parent)
            .map(startmenu::fixed_rows)
            .is_some_and(|rows| rows[k].1);
        let text = match on {
            true => tr!("menupage-hide"),
            false => tr!("menupage-show"),
        };
        form.set_text(REMOVE, &text);
        for id in [RENAME, UP, DOWN] {
            form.set_enabled(id, false);
        }
        form.set_enabled(REMOVE, true);
        return;
    }
    form.set_text(REMOVE, &tr!("menupage-remove"));
    let sel = selected(form);
    let row = sel.as_deref().filter(|p| !p.is_empty());
    let e = row.and_then(|p| startmenu::get(entries, p));
    let (i, n) = match row.and_then(|p| p.split_last()) {
        Some((&i, parent)) => {
            let n = match parent {
                [] => entries.len(),
                p => startmenu::get(entries, p)
                    .and_then(Entry::items)
                    .map_or(0, Vec::len),
            };
            (i, n)
        }
        None => (0, 0),
    };
    form.set_enabled(RENAME, e.is_some_and(|e| e.label().is_some()));
    form.set_enabled(REMOVE, e.is_some());
    form.set_enabled(UP, e.is_some() && i > 0);
    form.set_enabled(DOWN, e.is_some() && i + 1 < n);
}

fn at_root(p: &[usize]) -> Vec<usize> {
    let mut out = vec![0];
    out.extend_from_slice(p);
    out
}

fn pick(form: &mut Form, p: &[usize], cm: &ControlMetrics) {
    let rect = form.rect(TREE).unwrap_or(tree_rect(Area::MIN));
    let cm = cm.grown(form.units());
    if let Some(t) = tv_mut(form) {
        t.selected = Some(at_root(p));
        let lay = treeview::layout_without_text(t, rect, &cm);
        t.follow(&lay);
    }
}

fn refresh(form: &mut Form, entries: &[Entry], p: &[usize]) {
    let Some(e) = startmenu::get(entries, p) else {
        return;
    };
    let label = shown(e);
    let n = e.items().map_or(0, Vec::len);
    let fixed = e.items().is_none().then(|| fixed_nodes(e));
    if let Some(node) = tv_mut(form).and_then(|t| t.node_mut(&at_root(p))) {
        node.label = label;
        if let Some(fixed) = fixed {
            for (old, new) in node.children.iter_mut().zip(fixed) {
                old.label = new.label;
            }
            return;
        }
        node.has_children = n > 0;
        if n == 0 {
            node.expanded = false;
        }
    }
}

pub fn shift(form: &mut Form, entries: &mut Vec<Entry>, by: isize, cm: &ControlMetrics) -> bool {
    let Some(p) = selected(form).filter(|p| !p.is_empty()) else {
        return false;
    };
    let Some(to) = startmenu::shift(entries, &p, by) else {
        return false;
    };
    if let Some(t) = tv_mut(form) {
        startmenu::shift(&mut t.roots[0].children, &p, by);
    }
    pick(form, &to, cm);
    sync(form, entries);
    true
}

/// Remove on a fixed row: hide it, or show it again.
fn toggle_fixed(form: &mut Form, entries: &mut [Entry], parent: &[usize], k: usize) -> bool {
    let Some(e) = startmenu::get(entries, parent) else {
        return false;
    };
    let Some((f, on)) = startmenu::fixed_rows(e).into_iter().nth(k) else {
        return false;
    };
    if !startmenu::show_page(entries, f.id().unwrap_or_default(), !on) {
        return false;
    }
    refresh_pages(form, entries, &mut Vec::new());
    sync(form, entries);
    true
}

/// Refreshes every Control Panel row's page labels: a page change applies to them all.
fn refresh_pages(form: &mut Form, entries: &[Entry], at: &mut Vec<usize>) {
    let level = match at.as_slice() {
        [] => entries,
        p => startmenu::get(entries, p)
            .and_then(Entry::items)
            .map_or(&[][..], Vec::as_slice),
    };
    for (i, e) in level.iter().enumerate() {
        at.push(i);
        if e.fixed().is_some() {
            refresh(form, entries, at);
        }
        if e.items().is_some() {
            refresh_pages(form, entries, at);
        }
        at.pop();
    }
}

pub fn remove(form: &mut Form, entries: &mut Vec<Entry>, cm: &ControlMetrics) -> bool {
    if let Some((parent, k)) = fixed_pick(form, entries) {
        return toggle_fixed(form, entries, &parent, k);
    }
    let Some(p) = selected(form).filter(|p| !p.is_empty()) else {
        return false;
    };
    if startmenu::take(entries, &p).is_none() {
        return false;
    }
    if let Some(t) = tv_mut(form) {
        startmenu::take(&mut t.roots[0].children, &p);
    }
    let (&i, parent) = p.split_last().unwrap_or((&0, &[]));
    let left = match parent {
        [] => entries.len(),
        pp => startmenu::get(entries, pp)
            .and_then(Entry::items)
            .map_or(0, Vec::len),
    };
    if !parent.is_empty() {
        refresh(form, entries, parent);
    }
    let mut next = parent.to_vec();
    if left > 0 {
        next.push(i.min(left - 1));
    }
    pick(form, &next, cm);
    sync(form, entries);
    true
}

pub fn insert(
    form: &mut Form,
    entries: &mut Vec<Entry>,
    e: Entry,
    cm: &ControlMetrics,
) -> Option<Vec<usize>> {
    let picked = match fixed_pick(form, entries) {
        Some((parent, _)) => Some(parent),
        None => selected(form),
    };
    let p = startmenu::insertion(entries, picked.as_deref());
    let n = node(&e);
    startmenu::put(entries, &p, e)?;
    if let Some(t) = tv_mut(form) {
        startmenu::put(&mut t.roots[0].children, &p, n);
    }
    let parent = &p[..p.len() - 1];
    if !parent.is_empty() {
        refresh(form, entries, parent);
        if let Some(node) = tv_mut(form).and_then(|t| t.node_mut(&at_root(parent))) {
            node.expanded = true;
        }
    }
    pick(form, &p, cm);
    sync(form, entries);
    Some(p)
}

pub fn new_folder(form: &mut Form, entries: &mut Vec<Entry>, cm: &ControlMetrics) -> bool {
    let e = Entry::item(&new_folder_text(), "", Target::Folder(Vec::new()));
    insert(form, entries, e, cm).is_some()
}

pub fn rename(form: &mut Form, entries: &mut Vec<Entry>, to: &str) -> bool {
    let Some(p) = selected(form).filter(|p| !p.is_empty()) else {
        return false;
    };
    if !startmenu::rename(entries, &p, to) {
        return false;
    }
    refresh(form, entries, &p);
    true
}

pub fn selected_label(form: &Form, entries: &[Entry]) -> Option<String> {
    let p = selected(form)?;
    startmenu::get(entries, &p)?.label().map(str::to_string)
}

fn icon_name(e: &Entry) -> Option<String> {
    let fallback = match e {
        Entry::Separator { .. } => return None,
        e if e.is_folder() => "folder",
        _ => "application-x-executable",
    };
    Some(e.icon().unwrap_or(fallback).to_string())
}

pub fn set_icons(form: &mut Form, entries: &[Entry], get: &mut dyn FnMut(&str) -> Option<Canvas>) {
    fn walk(nodes: &mut [Node], entries: &[Entry], get: &mut dyn FnMut(&str) -> Option<Canvas>) {
        for (n, e) in nodes.iter_mut().zip(entries) {
            n.icon = icon_name(e).and_then(|name| get(&name));
            match e.items() {
                Some(kids) => walk(&mut n.children, kids, get),
                None => {
                    let fixed: Vec<Entry> = (startmenu::fixed_rows(e).into_iter())
                        .map(|(f, _)| f)
                        .collect();
                    walk(&mut n.children, &fixed, get);
                }
            }
        }
    }
    if let Some(t) = tv_mut(form) {
        let root = &mut t.roots[0];
        root.icon = get("folder");
        root.open_icon = get("folder-open").or_else(|| root.icon.clone());
        walk(&mut root.children, entries, get);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startmenu::default_menu;

    const CM: ControlMetrics = ControlMetrics::CLASSIC;

    #[test]
    fn a_programs_ampersand_shows_as_typed() {
        let e = Entry::program("Software & Updates", "", "x".into());
        assert_eq!(shown(&e), "Software & Updates");
    }

    fn labels(form: &Form, parent: &[usize]) -> Vec<String> {
        let t = tv(form).unwrap();
        let n = t.node(&at_root(parent)).unwrap();
        n.children.iter().map(|c| c.label.clone()).collect()
    }

    fn open(menu: &[Entry]) -> Form {
        let mut f = page(Area::MIN, true);
        fill(&mut f, menu);
        f
    }

    fn select(f: &mut Form, p: &[usize]) {
        pick(f, p, &CM);
        let m = default_menu();
        sync(f, &m);
    }

    #[test]
    fn the_tree_shows_the_menu_under_its_root_without_access_marks() {
        let f = open(&default_menu());
        assert_eq!(
            labels(&f, &[]),
            [
                "Programs".to_string(),
                "Documents".into(),
                "Settings".into(),
                "Search".into(),
                "Help and Support".into(),
                "Run...".into(),
                "(Separator)".into(),
                format!("Log Off {}...", user_name()),
                "Turn Off Computer...".into(),
            ]
        );
        let t = tv(&f).unwrap();
        assert_eq!(t.roots[0].label, "Start Menu");
        assert!(t.roots[0].expanded);
        assert!(t.node(&[0, 2]).unwrap().has_children, "Settings opens");
        assert!(
            !t.node(&[0, 0]).unwrap().has_children,
            "Programs is filled at open"
        );
    }

    #[test]
    fn log_off_shows_the_user_name_and_keeps_the_placeholder_in_the_menu() {
        let m = default_menu();
        assert_eq!(shown_as(&m[7], "New Person"), "Log Off New Person...");
        assert_eq!(
            shown_as(&m[7], "a&b"),
            "Log Off a&b...",
            "an & in the name is text"
        );
        assert_eq!(
            m[7].label(),
            Some("&Log Off {user}..."),
            "the written label keeps {{user}}"
        );
    }

    #[test]
    fn the_buttons_follow_the_picked_row() {
        let mut f = open(&default_menu());
        let on = |f: &Form, id| match f.item(id).map(|i| &i.control) {
            Some(Control::Button { enabled, .. }) => *enabled,
            _ => panic!("{id} is a button"),
        };
        sync(&mut f, &default_menu());
        for id in [RENAME, REMOVE, UP, DOWN] {
            assert!(!on(&f, id), "{id} greys with nothing picked");
        }
        assert!(on(&f, ADD) && on(&f, FOLDER));
        select(&mut f, &[]);
        assert!(!on(&f, REMOVE), "the root stays");
        select(&mut f, &[0]);
        assert!(on(&f, RENAME) && on(&f, REMOVE) && on(&f, DOWN));
        assert!(!on(&f, UP), "the first row cannot go higher");
        select(&mut f, &[6]);
        assert!(!on(&f, RENAME), "a separator has no name");
        select(&mut f, &[3, 1]);
        assert!(on(&f, UP) && !on(&f, DOWN), "the last row of Search");
    }

    #[test]
    fn a_move_carries_an_open_folder_with_it() {
        let mut m = default_menu();
        let mut f = open(&m);
        tv_mut(&mut f).unwrap().node_mut(&[0, 2]).unwrap().expanded = true;
        pick(&mut f, &[2], &CM);
        assert!(shift(&mut f, &mut m, 1, &CM));
        assert_eq!(selected(&f), Some(vec![3]));
        assert_eq!(labels(&f, &[])[3], "Settings");
        assert!(tv(&f).unwrap().node(&[0, 3]).unwrap().expanded);
        assert_eq!(
            startmenu::get(&m, &[3]).and_then(Entry::label),
            Some("&Settings")
        );
        assert_eq!(
            labels(&f, &[3]),
            [
                "Control Panel",
                "(Separator)",
                "Network Connections",
                "Printers",
                "Taskbar and Start Menu"
            ]
        );
    }

    #[test]
    fn remove_picks_the_next_row_and_an_emptied_folder_closes() {
        let mut m = default_menu();
        let mut f = open(&m);
        pick(&mut f, &[3, 1], &CM);
        assert!(remove(&mut f, &mut m, &CM));
        assert_eq!(selected(&f), Some(vec![3, 0]), "the row before, being last");
        assert!(remove(&mut f, &mut m, &CM));
        assert_eq!(selected(&f), Some(vec![3]), "the emptied folder");
        assert!(!tv(&f).unwrap().node(&[0, 3]).unwrap().has_children);
        assert_eq!(
            startmenu::get(&m, &[3]).and_then(Entry::items),
            Some(&Vec::new())
        );
    }

    #[test]
    fn a_new_folder_opens_its_parent_and_takes_rows_and_a_rename() {
        let mut m = default_menu();
        let mut f = open(&m);
        pick(&mut f, &[4], &CM);
        assert!(new_folder(&mut f, &mut m, &CM));
        assert_eq!(selected(&f), Some(vec![5]));
        let e = Entry::item("&Editor", "", Target::Command("gedit".into()));
        assert_eq!(insert(&mut f, &mut m, e, &CM), Some(vec![5, 0]));
        let t = tv(&f).unwrap();
        assert!(t.node(&[0, 5]).unwrap().expanded && t.node(&[0, 5]).unwrap().has_children);
        assert_eq!(labels(&f, &[5]), ["Editor"]);
        pick(&mut f, &[5], &CM);
        assert_eq!(
            selected_label(&f, &m).as_deref(),
            Some(new_folder_text().as_str())
        );
        assert!(rename(&mut f, &mut m, "&Tools"));
        assert_eq!(labels(&f, &[])[5], "Tools");
        assert_eq!(
            startmenu::get(&m, &[5]).and_then(Entry::label),
            Some("&Tools")
        );
    }

    #[test]
    fn with_nothing_picked_a_row_goes_above_log_off_and_turn_off() {
        let mut m = default_menu();
        let mut f = open(&m);
        let e = Entry::item("Last", "", Target::Command("x".into()));
        assert_eq!(insert(&mut f, &mut m, e, &CM), Some(vec![6]));
        assert_eq!(labels(&f, &[])[5..7], ["Run...", "Last"]);
        assert_eq!(selected(&f), Some(vec![6]));
    }

    fn button(f: &Form, id: &str) -> (String, bool) {
        match f.item(id).map(|i| &i.control) {
            Some(Control::Button { label, enabled, .. }) => (label.clone(), *enabled),
            _ => panic!("{id} is a button"),
        }
    }

    #[test]
    fn control_panel_lists_its_pages_and_remove_hides_and_shows_one() {
        let mut m = default_menu();
        let mut f = open(&m);
        let pages = labels(&f, &[2, 0]);
        assert_eq!(pages.len(), 8);
        assert_eq!(pages[5], "Mouse");
        assert!(tv(&f).unwrap().node(&[0, 2, 0]).unwrap().has_children);
        pick(&mut f, &[2, 0, 5], &CM);
        sync(&mut f, &m);
        assert_eq!(button(&f, REMOVE), ("&Hide".into(), true));
        for id in [RENAME, UP, DOWN] {
            assert!(!button(&f, id).1, "{id} greys on a page row");
        }
        assert!(remove(&mut f, &mut m, &CM));
        assert_eq!(labels(&f, &[2, 0])[5], "Mouse (hidden)");
        assert_eq!(selected(&f), Some(vec![2, 0, 5]), "the row stays picked");
        assert_eq!(button(&f, REMOVE), ("S&how".into(), true));
        let cp = startmenu::get(&m, &[2, 0]).unwrap();
        assert_eq!(cp.fixed().map(Vec::len), Some(7));
        assert!(remove(&mut f, &mut m, &CM));
        assert_eq!(labels(&f, &[2, 0])[5], "Mouse");
        assert_eq!(m, default_menu());
        pick(&mut f, &[2, 1], &CM);
        sync(&mut f, &m);
        assert_eq!(button(&f, REMOVE).0, "&Remove", "a row of the menu's own");
    }

    #[test]
    fn a_row_added_on_a_page_row_goes_after_control_panel() {
        let mut m = default_menu();
        let mut f = open(&m);
        pick(&mut f, &[2, 0, 3], &CM);
        let e = Entry::item("Mine", "", Target::Command("x".into()));
        assert_eq!(insert(&mut f, &mut m, e, &CM), Some(vec![2, 1]));
        assert_eq!(labels(&f, &[2])[..2], ["Control Panel", "Mine"]);
    }

    #[test]
    fn the_tree_runs_beside_a_column_of_six_buttons() {
        let f = page(Area::MIN, true);
        assert_eq!(tree_rect(Area::MIN), Rect::new(20, 100, 275, 168));
        let tops: Vec<(i32, i32)> = [ADD, FOLDER, RENAME, REMOVE, UP, DOWN]
            .iter()
            .map(|id| {
                let r = f.item(id).unwrap().rect;
                (r.x, r.y)
            })
            .collect();
        assert_eq!(
            tops,
            [
                (303, 100),
                (303, 127),
                (303, 154),
                (303, 181),
                (303, 208),
                (303, 235)
            ]
        );
    }

    #[test]
    fn the_places_and_quick_launch_headings_keep_the_group_gap() {
        let f = page(Area::MIN, false);
        let rect = |id| f.item(id).unwrap().rect;
        let gap = |above: Rect, below: Rect| below.y - above.bottom();
        assert!(
            gap(rect("startmenu_style"), rect("sm_places")) >= GROUP_GAP,
            "the Places heading starts {GROUP_GAP} px under the style combo"
        );
        assert!(
            gap(rect(CLEAR_RECENT), rect("ql_group")) >= GROUP_GAP,
            "the Quick Launch heading starts {GROUP_GAP} px under Clear Recent Items"
        );
    }

    #[test]
    fn the_picked_row_is_highlighted_at_its_depth() {
        use reprisekit::controls::form;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let mut f = open(&default_menu());
        select(&mut f, &[2]);
        let mut c = Canvas::new(400, 340);
        c.fill_rect(c.bounds(), theme.colors.button_face);
        form::draw(
            &mut c,
            &text,
            &theme.paint(),
            &f,
            false,
            theme.fonts.size_px,
        );
        let cs = &theme.colors;
        let body = tree_rect(Area::MIN).inset(2);
        assert_eq!(
            c.get(tree_rect(Area::MIN).x, tree_rect(Area::MIN).y),
            cs.button_shadow.argb(),
            "the sunken edge"
        );
        assert_eq!(c.get(body.x + 1, body.bottom() - 2), cs.window.argb());
        let lit = |row: i32| {
            let y = body.y + row * treeview::ROW_H + treeview::ROW_H / 2;
            (body.x..body.right())
                .filter(|&x| c.get(x, y) == cs.hilight.argb())
                .min()
        };
        assert_eq!(lit(0), None, "the root");
        assert_eq!(lit(2), None, "Documents");
        assert_eq!(
            lit(3),
            Some(body.x + 2 * treeview::INDENT + treeview::ICON_PX)
        );
        assert_eq!(lit(4), None, "Search");
    }
}
