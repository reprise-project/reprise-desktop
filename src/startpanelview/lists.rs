//! The program, tree, jump and place rows, and the app icons they wear.

use std::path::{Path, PathBuf};

use reprisefs::apps::{AppEntry, Group};
use reprisekit::startpanel::{
    Mode, PROGRAM_ICON, PlaceRow, ProgramRow, ResultGroup, ResultRow, SMALL_ICON, Shape, Spot,
    StartPanel, TreeRow,
};

use crate::compositor::State;
use crate::config::MenuEntry;
use crate::raster::Canvas;

use super::PICTURE;

/// The type whose default program is the web browser the pinned rows start with.
const BROWSER_TYPE: &str = "x-scheme-handler/http";

pub(super) fn tree_rows(groups: &[Group]) -> (Vec<TreeRow>, Vec<Option<usize>>) {
    let mut rows = Vec::new();
    let mut map = Vec::new();
    for g in groups {
        rows.push(TreeRow::Folder {
            name: g.name.clone(),
            open: false,
            icon: None,
        });
        map.push(None);
        for (&i, name) in g.apps.iter().zip(&g.names) {
            rows.push(TreeRow::App {
                name: name.clone(),
                icon: None,
                depth: 1,
            });
            map.push(Some(i));
        }
    }
    (rows, map)
}

/// The `count` frequent rows: the most launched, topped up with the starters not pinned. Returns
/// them and how many of them were launched.
pub(super) fn frequent_rows(
    launched: Vec<usize>,
    starters: &[usize],
    pinned: &[usize],
    count: usize,
) -> (Vec<usize>, usize) {
    let n = launched.len();
    let mut rows = launched;
    for &i in starters {
        if rows.len() >= count {
            break;
        }
        if !pinned.contains(&i) && !rows.contains(&i) {
            rows.push(i);
        }
    }
    (rows, n)
}

/// An app's icon for a panel row, its file never read on the loop ([`crate::icon::unread`]).
pub(super) fn app_icon(
    icons: &mut crate::icontheme::IconCache,
    a: &AppEntry,
    px: i32,
) -> Option<Canvas> {
    unread(icons, a.listed_icon(), px)
}

pub(super) fn unread(
    icons: &mut crate::icontheme::IconCache,
    name: &str,
    px: i32,
) -> Option<Canvas> {
    crate::icon::unread(icons, name, px).map(std::sync::Arc::unwrap_or_clone)
}

/// Whether `icon` is a blank stand-in for an icon still decoding.
fn blank(icon: &Option<Canvas>) -> bool {
    icon.as_ref()
        .is_some_and(|c| c.pixels.iter().all(|&p| p == 0))
}

/// Whether any icon `m` shows is a blank stand-in.
fn shows_stand_in(m: &StartPanel) -> bool {
    let tree = m.tree.iter().map(|r| match r {
        TreeRow::Folder { icon, .. } | TreeRow::App { icon, .. } => icon,
    });
    let results = m.results.iter().flat_map(|g| &g.rows).map(|r| &r.icon);
    (m.pinned.iter().chain(&m.frequent).map(|r| &r.icon))
        .chain(m.places.iter().map(|r| &r.picture))
        .chain(m.jump.iter().flat_map(|g| &g.rows).map(|r| &r.icon))
        .chain(tree)
        .chain(results)
        .chain(std::iter::once(&m.user_picture))
        .any(blank)
}

/// The device px at `scale` of `m`'s place rows' pictures: Glass's and Onyx's are the user
/// picture's size, Blue's 24 px icons that grow with the text.
pub(super) fn place_px(m: &StartPanel, scale: i32) -> i32 {
    match m.shape {
        Shape::Glass | Shape::Onyx => PICTURE * scale,
        Shape::Blue => m.icon_px(reprisekit::blue::startpanel::PLACE_ICON_PX, scale),
    }
}

/// Gives each app row of `rows` (whose apps `map` holds) the icon `icon` finds for its app.
pub(super) fn refill_tree(
    rows: &mut [TreeRow],
    map: &[Option<usize>],
    mut icon: impl FnMut(usize) -> Option<Canvas>,
) {
    for (row, app) in rows.iter_mut().zip(map) {
        if let (TreeRow::App { icon: worn, .. }, Some(i)) = (row, app) {
            *worn = icon(*i);
        }
    }
}

/// App `a`'s jump list ([`crate::taskbar::jump_sections`]) with its `files`, the first `pinned`
/// of them pinned, each row wearing [`crate::taskbar::jump_icon`].
fn jump_sections(
    icons: &mut crate::icontheme::IconCache,
    a: &AppEntry,
    (files, pinned): (&[PathBuf], usize),
    px: i32,
) -> Vec<ResultGroup> {
    let sections = crate::taskbar::jump_sections(files, pinned, crate::taskbar::jump_tasks(a));
    (sections.into_iter())
        .map(|section| ResultGroup {
            title: section.title,
            rows: (section.rows.iter())
                .map(|(name, row)| ResultRow {
                    name: name.clone(),
                    icon: crate::taskbar::jump_icon(Some(a), row)
                        .and_then(|n| unread(icons, n, px)),
                    detail: String::new(),
                })
                .collect(),
        })
        .collect()
}

/// Whether app `a`'s row opens a jump list: it has recent `files` or tasks, and the menu is
/// Glass's, the only one with jump lists.
fn has_jump(shape: Shape, a: &AppEntry, files: &[PathBuf]) -> bool {
    shape == Shape::Glass && (!files.is_empty() || !crate::taskbar::jump_tasks(a).is_empty())
}

pub(super) fn jump_file(jumps: &[(Vec<PathBuf>, usize)], mode: Mode, k: usize) -> Option<&Path> {
    let Mode::Jump(i) = mode else {
        return None;
    };
    jumps.get(i)?.0.get(k).map(PathBuf::as_path)
}

/// The desktop action jump row `k` runs, indexing [`crate::taskbar::jump_tasks`]: the rows after
/// the files.
pub(super) fn jump_task(jumps: &[(Vec<PathBuf>, usize)], mode: Mode, k: usize) -> Option<usize> {
    let Mode::Jump(i) = mode else {
        return None;
    };
    k.checked_sub(jumps.get(i)?.0.len())
}

/// The tree's scroll, lit and hot rows index the old rows and are dropped.
pub(super) fn replace_tree(model: &mut StartPanel, rows: Vec<TreeRow>) {
    model.tree = rows;
    model.tree_top = 0;
    if model.mode() == Mode::Programs {
        model.set_mode(Mode::Programs);
    }
}

impl State {
    /// The panel's places for the document folders the last check left, with their pictures
    /// `px` device px ([`place_px`]), and `startmenu::places()` or `blue_places()` without its
    /// rules.
    pub(super) fn start_places(
        &mut self,
        shape: Shape,
        px: i32,
        user: &str,
    ) -> (Vec<PlaceRow>, Vec<MenuEntry>) {
        let dirs = self.recent.document_dirs();
        let recent = self.config.recent_files;
        let shown = &self.config.startmenu_places;
        let entries = match shape {
            Shape::Glass | Shape::Onyx => crate::startmenu::places(recent, &dirs, shown),
            Shape::Blue => crate::startmenu::blue_places(recent, &dirs, shown),
        };
        let mut rows = Vec::new();
        let mut places = Vec::new();
        let mut rule = false;
        for e in entries {
            let MenuEntry::Item { label, icon, .. } = &e else {
                rule = true;
                continue;
            };
            rows.push(PlaceRow {
                label: crate::startmenu::expand_label(label, user),
                picture: icon.as_deref().and_then(|n| unread(&mut self.icons, n, px)),
                rule_before: rule && !rows.is_empty(),
                submenu: e.opens_submenu(),
                context: crate::startmenu::PlaceMenu::of(&e, &dirs).is_some(),
            });
            places.push(e);
            rule = false;
        }
        (rows, places)
    }

    /// Relists the open panel's places from the last check of the document folders, in place.
    /// A Recent Items popup moves with its row, and closes if the row is gone.
    pub(crate) fn relist_start_places(&mut self) {
        let Some(output) = self.start_panel.as_ref().map(|v| v.output.clone()) else {
            return;
        };
        let scale = self.draw_scale_at(Some(&output)).max(1);
        let Some((shape, px)) =
            (self.start_panel.as_ref()).map(|v| (v.model.shape, place_px(&v.model, scale)))
        else {
            return;
        };
        let (rows, places) = self.start_places(shape, px, &crate::lock::shown_name());
        let Some(v) = self.start_panel.as_mut() else {
            return;
        };
        // A label may hold the user's name.
        let labels = |rows: &[reprisekit::startpanel::PlaceRow]| -> Vec<String> {
            rows.iter().map(|r| r.label.clone()).collect()
        };
        if v.places == places && labels(&v.model.places) == labels(&rows) {
            return;
        }
        let old = std::mem::replace(&mut v.places, places);
        let new = &v.places;
        v.model.relist_places(rows, |i| {
            reprisekit::selection::follow(&old, new, i, |_| true)
        });
        let popup = matches!(
            self.menus.first().map(|m| &m.kind),
            Some(crate::menuview::MenuKind::Documents { dirs: false, .. })
        );
        let anchor = old
            .iter()
            .find(|e| e.opens_submenu())
            .and_then(|e| new.iter().position(|n| n == e));
        self.redraw_start_panel();
        if popup {
            match anchor.and_then(|i| self.start_spot_rect(Spot::Place(i))) {
                Some(row) => self.move_start_popup(row),
                None => self.close_menu(),
            }
        }
        let p = self.pointer_location();
        let spot = self.start_panel_hit(p.x, p.y);
        self.start_panel_pointer(spot);
    }

    pub(super) fn list_start_programs(&mut self) {
        let Some(scale) = self.start_panel_scale() else {
            return;
        };
        let browser = (self.mime_lists.get()).default_app(BROWSER_TYPE, &self.app_index);
        self.launches.browser = browser
            .map(|i| &self.app_index[i])
            .filter(|a| a.shown)
            .map(|a| a.id.clone());
        let State {
            start_panel,
            launches,
            app_index,
            app_files,
            icons,
            config,
            recent,
            jump_pins,
            ..
        } = self;
        let Some(v) = start_panel.as_mut() else {
            return;
        };
        let pinned = launches.pinned(app_index);
        let count = config.startmenu_programs as usize;
        let (frequent, launched) = frequent_rows(
            launches.frequent(app_index, count),
            &crate::launches::starters(app_index, &config.terminal),
            &pinned,
            count,
        );
        let programs: Vec<usize> = pinned.iter().chain(&frequent).copied().collect();
        let lists = v.model.shape == Shape::Glass;
        // Blue's and Onyx's pinned rows carry a grey second line.
        let subtitled = !lists;
        v.jumps = programs
            .iter()
            .map(|&i| match !lists {
                true => (Vec::new(), 0),
                false => crate::jumppins::files_for(
                    jump_pins,
                    recent,
                    config.recent_files,
                    &app_index[i],
                ),
            })
            .collect();
        let px = v.model.icon_px(PROGRAM_ICON, scale);
        let names = reprisefs::apps::shown_names(app_index, &programs);
        let rows = programs.iter().zip(&v.jumps).zip(names);
        let mut rows = rows.enumerate().map(|(k, ((&i, jumps), name))| {
            let a = &app_index[i];
            let pin = k < pinned.len();
            ProgramRow {
                name,
                icon: app_icon(icons, a, px),
                jump: has_jump(v.model.shape, a, &jumps.0),
                new_pin: pin && v.new_pins.contains(&a.id),
                detail: (subtitled && pin)
                    .then(|| app_files.get(&a.id)?.subtitle.clone())
                    .flatten(),
            }
        });
        v.model.pinned = rows.by_ref().take(pinned.len()).collect();
        v.model.frequent = rows.collect();
        v.programs = programs;
        v.launched = launched;
        // A jump list or a lit row indexes the old rows.
        if matches!(v.model.mode(), Mode::Home | Mode::Jump(_)) {
            v.model.set_mode(Mode::Home);
        }
    }

    pub(super) fn list_start_jump(&mut self, i: usize) {
        let Some(scale) = self.start_panel_scale() else {
            return;
        };
        let State {
            start_panel,
            icons,
            app_index,
            ..
        } = self;
        let Some(v) = start_panel.as_mut() else {
            return;
        };
        let px = v.model.icon_px(SMALL_ICON, scale);
        let app = v.programs.get(i).and_then(|&a| app_index.get(a));
        (v.model.jump, v.model.jump_files) = match (app, v.jumps.get(i)) {
            (Some(a), Some((files, pinned))) => {
                (jump_sections(icons, a, (files, *pinned), px), files.len())
            }
            _ => (Vec::new(), 0),
        };
    }

    pub(super) fn list_start_tree(&mut self) {
        let Some(scale) = self.start_panel_scale() else {
            return;
        };
        let State {
            start_panel,
            app_index,
            icons,
            ..
        } = self;
        let Some(v) = start_panel.as_mut() else {
            return;
        };
        let (mut rows, map) = tree_rows(&reprisefs::apps::group(app_index));
        let px = v.model.icon_px(SMALL_ICON, scale);
        let folder = unread(icons, "folder", px);
        for row in &mut rows {
            if let TreeRow::Folder { icon, .. } = row {
                *icon = folder.clone();
            }
        }
        refill_tree(&mut rows, &map, |i| app_icon(icons, &app_index[i], px));
        replace_tree(&mut v.model, rows);
        v.tree_apps = map;
    }

    /// Icons `keys` (icon files or theme names) landed: if the open panel shows a blank stand-in
    /// ([`crate::icon::stand_in`]), a file landed, or names `repick` turned out not to decode,
    /// every icon it shows is looked up again (file rows pick their names again), and the panel
    /// draws again if one changed.
    pub(crate) fn start_panel_icons_landed(&mut self, keys: &[&str], repick: bool) {
        let Some(scale) = self.start_panel_scale() else {
            return;
        };
        let file = repick || keys.iter().any(|k| k.starts_with('/'));
        if !file && !(self.start_panel.as_ref()).is_some_and(|v| shows_stand_in(&v.model)) {
            return;
        }
        let before = self.start_panel.as_ref().map(|v| v.model.clone());
        self.refill_start_icons(scale, file);
        if self.start_panel.as_ref().map(|v| &v.model) != before.as_ref() {
            self.redraw_start_panel();
        }
    }

    /// Looks every icon the open panel shows up again at its text size; `file` also lists the
    /// search results again, so their file rows pick their icon names again.
    pub(super) fn refill_start_icons(&mut self, scale: i32, file: bool) {
        let State {
            start_panel,
            app_index,
            icons,
            ..
        } = self;
        let Some(v) = start_panel.as_mut() else {
            return;
        };
        let px = v.model.icon_px(PROGRAM_ICON, scale);
        let rows = v.model.pinned.iter_mut().chain(&mut v.model.frequent);
        for (row, &i) in rows.zip(&v.programs) {
            row.icon = app_icon(icons, &app_index[i], px);
        }
        let px = v.model.icon_px(SMALL_ICON, scale);
        let folder = (v.model.tree.iter())
            .any(|r| matches!(r, TreeRow::Folder { .. }))
            .then(|| unread(icons, "folder", px))
            .flatten();
        for row in &mut v.model.tree {
            if let TreeRow::Folder { icon, .. } = row {
                icon.clone_from(&folder);
            }
        }
        refill_tree(&mut v.model.tree, &v.tree_apps, |i| {
            app_icon(icons, &app_index[i], px)
        });
        let px = place_px(&v.model, scale);
        for (row, e) in v.model.places.iter_mut().zip(&v.places) {
            if let MenuEntry::Item { icon, .. } = e {
                row.picture = icon.as_deref().and_then(|n| unread(icons, n, px));
            }
        }
        if let Mode::Jump(i) = v.model.mode()
            && let Some((files, pinned)) = v.jumps.get(i)
            && let Some(a) = v.programs.get(i).and_then(|&a| app_index.get(a))
        {
            let px = v.model.icon_px(SMALL_ICON, scale);
            v.model.jump = jump_sections(icons, a, (files, *pinned), px);
        }
        let picture = self.start_user_picture(PICTURE * scale);
        let Some(v) = self.start_panel.as_mut() else {
            return;
        };
        v.model.user_picture = picture;
        let mut results = (v.model.results.iter()).flat_map(|g| &g.rows);
        if v.model.mode() == Mode::Search && (file || results.any(|r| blank(&r.icon))) {
            self.start_panel_show_results();
        }
    }

    /// The app index was rescanned: list the programs again, so a row
    /// never points into an index that is gone. An open tree is rebuilt
    /// closed, and anything else drops its stale tree.
    pub fn start_panel_index_changed(&mut self) {
        if self.start_panel.is_some() {
            self.list_start_programs();
            let mode = self.start_panel.as_ref().map(|v| v.model.mode());
            // The search rows index the old app index: rank the text again.
            if mode == Some(Mode::Search) {
                self.start_panel_query_changed();
            }
            if mode == Some(Mode::Programs) {
                self.list_start_tree();
            } else if let Some(v) = self.start_panel.as_mut() {
                v.model.tree.clear();
                v.tree_apps.clear();
            }
            self.redraw_start_panel();
        }
    }

    /// Relists the open panel's jump lists from the last recent read and check, the one shown
    /// in place.
    pub(crate) fn relist_start_jumps(&mut self) {
        let Some(scale) = self.start_panel_scale() else {
            return;
        };
        let State {
            start_panel,
            app_index,
            icons,
            config,
            recent,
            jump_pins,
            ..
        } = self;
        let Some(v) = start_panel.as_mut() else {
            return;
        };
        let mut changed = false;
        let shape = v.model.shape;
        for (k, &app) in v.programs.iter().enumerate() {
            let Some(e) = app_index.get(app) else {
                continue;
            };
            let fresh = match shape {
                Shape::Glass => {
                    crate::jumppins::files_for(jump_pins, recent, config.recent_files, e)
                }
                Shape::Onyx | Shape::Blue => (Vec::new(), 0),
            };
            let Some(old) = v.jumps.get_mut(k) else {
                break;
            };
            if *old == fresh {
                continue;
            }
            changed = true;
            let (old_files, files) = (&old.0, &fresh.0);
            if v.model.mode() == Mode::Jump(k) {
                let px = v.model.icon_px(SMALL_ICON, scale);
                let rows = jump_sections(icons, e, (files, fresh.1), px);
                v.model.jump_files = files.len();
                v.model
                    .relist_jump(rows, |i| match i.checked_sub(old_files.len()) {
                        None => reprisekit::selection::follow(old_files, files, i, |_| true),
                        Some(task) => Some(files.len() + task),
                    });
            }
            let row = match k.checked_sub(v.model.pinned.len()) {
                None => v.model.pinned.get_mut(k),
                Some(f) => v.model.frequent.get_mut(f),
            };
            if let Some(row) = row {
                row.jump = has_jump(shape, e, &fresh.0);
            }
            *old = fresh;
        }
        if changed {
            crate::tooltip::hover_start_panel(self, None);
            self.redraw_start_panel();
        }
    }
}
