//! The application launcher on the scene: one `reprisekit::controls::launcher` panel centred on the output the input that opened it came from (`State::input_output`), on the menu layer, fed every key press while open. On every change of the typed text it works out the calculator's answer (`search::calc_row`), ranks the Start menu's app index (`State::app_index`, by `search::rank_apps`: by name, keyword and desktop file id, each named by `reprisefs::apps::shown_names`) and finds settings pages (`search::rank_settings`), above the programs when `search::settings_first` puts them there. Enter on the answer copies it; a program starts as from the Start menu; a settings row opens the settings program on its page.
//! From two typed characters it also finds files through `search::FileSearch`, by name in the home folder and, with `[launcher] contents` on, by contents through localsearch, unless `[launcher] search_files` is off, and asks the programs' search providers turned on (`search::providers`); Enter opens a program's result in it, Ctrl+Enter the program's own search.
//! Unless `[launcher] windows` is off it finds open windows on every desktop by title or program name (`search::rank_windows`); Enter brings one up as its task button would.
//! The panel's tree in `layers.menu` is tagged `SceneOwner::Launcher` and holds the glass tree (its `Backdrop` under a glass look), then the buffer, which takes the pointer on the panel only: its shadow lets the pointer through.
//! A right press or the menu key on a program or file row opens its context menu (`open_launcher_context`); picking a row of it closes the panel.
//! `Action::Launcher` (Super+Space by default) opens it and its own bind closes it; `KeyRoute::Launcher` hands it every other press. Locking closes it.

use reprisekit::tr;
use std::path::Path;

use reprisekit::controls::launcher::{self, Event, Hit, Key, Launcher, Pick, Row, Section};
use reprisekit::look::panel;
use reprisescene::{BufferId, Input, TreeId};
use smithay::output::Output;
use smithay::utils::Rectangle;

use crate::compositor::{SceneOwner, State};
use crate::dialogview::DialogKey;
use crate::glass::{Backdrop, Pane, PaneShape};
use crate::input::Interaction;
use crate::keys;
use crate::menuview::{MenuFrom, MenuKind};
use crate::output::upload_scaled;
use crate::raster::Rect;
use crate::search::providers::Open;
use crate::search::{
    FileSearch, Picked, SearchOwner, Setting, WindowName, calc_icon, calc_row, file_row_icon,
    found_settings, name_tier, only_loose, rank_apps, rank_windows, settings_first, windows_first,
};
use crate::window::WindowId;

pub struct LauncherView {
    pub model: Launcher,
    matches: Vec<usize>,
    /// The windows the window rows show, in order.
    windows: Vec<WindowId>,
    /// The answer the calculator's row copies, while it is shown.
    answer: Option<String>,
    settings: Vec<Setting>,
    /// The file search; its sections are parallel to the model's found sections.
    pub search: FileSearch,
    area: Rect,
    at: (i32, i32),
    /// The output it opened on; None with no output.
    output: Option<Output>,
    pub(crate) tree: TreeId,
    glass_tree: TreeId,
    backdrop: Backdrop,
    buffer: BufferId,
    /// The last draw showed a stand-in for the picked row's big icon, so a landing draws again.
    picked_waits: bool,
}

/// The launcher's key for a press the filter caught: Enter (Ctrl+Enter
/// for a file row's folder), Escape, the arrows, the menu key or
/// Shift+F10, or an edit key for the field; None for a key it does not use.
fn key_of(k: &DialogKey) -> Option<Key> {
    let mods = k.mods & !(keys::MOD_CAPS | keys::MOD_MOD2);
    let ctrl = mods & keys::MOD_CTRL != 0;
    let special = k.syms.iter().find_map(|&sym| match sym {
        keys::KEY_Menu => Some(Key::Menu),
        keys::KEY_F10 if mods == keys::MOD_SHIFT => Some(Key::Menu),
        keys::KEY_Return | keys::KEY_KP_Enter if ctrl => Some(Key::CtrlEnter),
        keys::KEY_Return | keys::KEY_KP_Enter => Some(Key::Enter),
        keys::KEY_Escape => Some(Key::Escape),
        keys::KEY_Up | keys::KEY_KP_Up => Some(Key::Up),
        keys::KEY_Down | keys::KEY_KP_Down => Some(Key::Down),
        _ => None,
    });
    special.or_else(|| k.edit.clone().map(Key::Char))
}

pub fn open_on(state: &State) -> Option<Output> {
    state.launcher.as_ref()?.output.clone()
}

/// The panel's top: a fifth of the way down the work area, so the field keeps its place while
/// the list below it grows and shrinks.
fn panel_top(area: Rect) -> i32 {
    area.y + area.height / 5
}

/// The panel's top-left, centred across the work area under [`panel_top`].
fn panel_origin(area: Rect, width: i32) -> (i32, i32) {
    let x = area.x + (area.width - width) / 2;
    (x.max(area.x), panel_top(area))
}

impl State {
    pub fn toggle_launcher(&mut self) {
        if self.launcher.is_some() {
            self.close_launcher();
            return;
        }
        let out = self
            .input_output()
            .or_else(|| self.scene.outputs().first().cloned());
        let area = self.usable_area(out.as_ref());
        if area.width <= 0 {
            return;
        }
        let tree = self.scene.tree_create(self.layers.menu);
        self.scene.set_data(tree, Some(SceneOwner::Launcher));
        crate::glass::leave_out(&mut self.scene, tree);
        if let Some(o) = &out {
            crate::output::keep_on(&mut self.scene, tree, o);
        }
        let glass_tree = self.scene.tree_create(tree);
        let buffer = self.scene.buffer_create(tree);
        let mut model = Launcher::new();
        model.fit((area.width, area.bottom() - panel_top(area)));
        self.panels.wheel = Default::default();
        self.launcher = Some(LauncherView {
            model,
            matches: Vec::new(),
            windows: Vec::new(),
            answer: None,
            settings: Vec::new(),
            search: self.new_search(),
            area,
            at: (area.x, area.y),
            output: out,
            tree,
            glass_tree,
            backdrop: Backdrop::new(&self.glass),
            buffer,
            picked_waits: false,
        });
        self.restart_caret();
        self.redraw_launcher();
    }

    pub fn close_launcher(&mut self) {
        let Some(mut v) = self.launcher.take() else {
            return;
        };
        v.search.stop(&self.handle);
        v.backdrop
            .set(&mut self.scene, &self.glass, v.glass_tree, None);
        self.destroy_redrawn(v.tree);
        // A dialog's field under it gets the blink back.
        if self.editor().is_some() {
            self.restart_caret();
        } else {
            self.stop_caret();
        }
        crate::access::touch(self);
    }

    pub fn launcher_key(&mut self, k: &DialogKey) {
        let Some(key) = key_of(k) else {
            return;
        };
        // Copy and Cut offer the field's selection; Paste asks for the
        // clipboard's text, which lands in `launcher_paste`.
        if let Key::Char(e) = &key {
            self.clip_edit_key(e);
        }
        let menu = key == Key::Menu;
        let Some(v) = self.launcher.as_mut() else {
            return;
        };
        let event = v.model.key(key);
        self.restart_caret();
        // Without a row's menu to open, the menu key opens the field's.
        if menu && event == Event::None && self.open_edit_menu(None) {
            return;
        }
        self.apply_launcher(event);
    }

    pub fn launcher_paste(&mut self, text: &str) {
        let Some(v) = self.launcher.as_mut() else {
            return;
        };
        let event = v.model.paste(text);
        self.apply_launcher(event);
    }

    /// Text dropped on the field becomes the query (`dialogdrop`); `true` when it went in.
    pub fn launcher_dropped(&mut self, text: &str) -> bool {
        let Some(v) = self.launcher.as_mut() else {
            return false;
        };
        let event = v.model.drop_query(text);
        let took = event == Event::QueryChanged;
        self.apply_launcher(event);
        took
    }

    pub fn launcher_hit(&self, lx: f64, ly: f64) -> Hit {
        let Some(v) = self.launcher.as_ref() else {
            return Hit::Panel;
        };
        let (x, y) = (lx.floor() as i32 - v.at.0, ly.floor() as i32 - v.at.1);
        launcher::hit(&v.model, x, y, &self.config.theme)
    }

    pub fn launcher_clicked(&mut self, hit: Hit) {
        match hit {
            Hit::Row(p) => self.apply_launcher(Event::Launch(p)),
            Hit::Bar(b) => {
                let Some(v) = self.launcher.as_mut() else {
                    return;
                };
                launcher::bar_press(&mut v.model, &self.config.theme, b);
                if v.model.bar_held() {
                    self.interaction = Interaction::PanelBar;
                    self.repeat_panel_bar(|state, now| {
                        let theme = &state.config.theme;
                        let Some(v) = state.launcher.as_mut() else {
                            return false;
                        };
                        if launcher::bar_tick(&mut v.model, theme, now) {
                            state.redraw_launcher();
                        }
                        state.launcher.as_ref().is_some_and(|v| v.model.bar_held())
                    });
                }
                self.redraw_launcher();
            }
            Hit::Field | Hit::Panel => {
                self.restart_caret();
                self.redraw_launcher();
            }
        }
    }

    /// The pointer at layout (`lx`, `ly`) with the list's scrollbar held.
    pub fn launcher_drag(&mut self, lx: f64, ly: f64) {
        let Some(v) = self.launcher.as_mut() else {
            return;
        };
        let (x, y) = (lx.floor() as i32 - v.at.0, ly.floor() as i32 - v.at.1);
        if launcher::bar_drag(&mut v.model, &self.config.theme, x, y) {
            self.redraw_launcher();
        }
    }

    pub fn launcher_release(&mut self) {
        if let Some(v) = self.launcher.as_mut() {
            v.model.bar_release();
        }
    }

    /// The wheel over the panel scrolls a list cut to the work area.
    pub fn launcher_wheel(&mut self, discrete: i32, continuous: f64) {
        let rows = self.panels.wheel.lines(discrete, continuous);
        let Some(v) = self.launcher.as_mut() else {
            return;
        };
        if rows != 0 && launcher::wheel(&mut v.model, &self.config.theme, rows) {
            self.redraw_launcher();
        }
    }

    /// A reader's focus on row `p`: it takes the highlight, and nothing starts.
    pub fn launcher_highlight(&mut self, p: Pick) {
        if let Some(v) = self.launcher.as_mut()
            && v.model.highlight(p)
        {
            self.redraw_launcher();
        }
    }

    /// A right press on the panel: a program or file row opens its menu.
    pub fn launcher_right_clicked(&mut self, hit: Hit) {
        let Hit::Row(p) = hit else {
            return;
        };
        let Some(v) = self.launcher.as_mut() else {
            return;
        };
        let event = v.model.right_press(p);
        self.apply_launcher(event);
    }

    /// Row `pick`'s context menu: a program row's is the Start menu's, a
    /// file row's `filemenu`'s. It opens at the pointer when that is on the
    /// row, else under the row.
    fn open_launcher_context(&mut self, pick: Pick) {
        self.redraw_launcher();
        let Some(v) = self.launcher.as_ref() else {
            return;
        };
        let p = self.pointer_location();
        let at = if self.launcher_hit(p.x, p.y) == Hit::Row(pick) {
            (p.x as i32, p.y as i32)
        } else {
            let line = v.model.list.selected.unwrap_or(0);
            match launcher::row_rect(&v.model, line, &self.config.theme) {
                Some(r) => (v.at.0 + r.x, v.at.1 + r.bottom()),
                None => return,
            }
        };
        let (items, kind) = match pick {
            Pick::App(i) => {
                let Some(&app) = v.matches.get(i) else {
                    return;
                };
                let Some((items, rows)) = self.program_menu_of(app, false) else {
                    return;
                };
                (items, MenuKind::StartPanel { rows })
            }
            Pick::Found(s, i) => match self.found_file_menu(&v.search, s, i) {
                Some(menu) => menu,
                None => return,
            },
            Pick::Calc | Pick::Window(_) | Pick::Setting(_) => return,
        };
        self.close_menu();
        self.push_context_menu(at, items, kind, MenuFrom::Elsewhere);
    }

    /// Row `row` of found section `section`, as Enter on it would.
    pub(crate) fn launcher_open_found(&mut self, section: usize, row: usize) {
        self.apply_launcher(Event::Launch(Pick::Found(section, row)));
    }

    fn apply_launcher(&mut self, event: Event) {
        match event {
            Event::None => self.redraw_launcher(),
            Event::QueryChanged => {
                self.rerank_launcher();
                self.launcher_query_changed();
                self.redraw_launcher();
            }
            Event::Launch(pick) => {
                let Some(v) = self.launcher.as_mut() else {
                    return;
                };
                if let Pick::Found(s, i) = pick
                    && !v.search.open_now(s, i)
                {
                    return;
                }
                let v = &*v;
                let picked = match pick {
                    Pick::Calc => v.answer.clone().map(Picked::Copy),
                    Pick::Setting(i) => v.settings.get(i).copied().map(Picked::Setting),
                    Pick::Window(i) => v.windows.get(i).copied().map(Picked::Window),
                    Pick::App(i) => (v.matches.get(i))
                        .and_then(|&ai| self.app_index.get(ai))
                        .map(|e| Picked::App(Box::new(e.clone()))),
                    Pick::Found(s, i) => v.search.picked(s, i),
                };
                let query = v.model.query().to_string();
                self.close_launcher();
                if let Some(picked) = picked {
                    self.run_search_pick(picked, &query);
                }
            }
            Event::OpenContainer(s, i) => {
                let Some(v) = self.launcher.as_ref() else {
                    return;
                };
                let path = v.search.path(s, i).map(Path::to_path_buf);
                let program = v.search.result(s, i).map(|(p, _)| p.clone());
                let query = v.model.query().to_string();
                self.close_launcher();
                if let Some(path) = path {
                    self.open_file_location(&path);
                } else if let Some(p) = program {
                    self.open_provider(&p, Open::Search, &query);
                }
            }
            Event::Context(pick) => self.open_launcher_context(pick),
            Event::Close => self.close_launcher(),
        }
    }

    fn launcher_row_icon_px(&self) -> i32 {
        launcher::row_icon_px(&self.config.theme) * self.launcher_scale()
    }

    fn launcher_scale(&self) -> i32 {
        let Some(area) = self.launcher.as_ref().map(|v| v.area) else {
            return 1;
        };
        let out = self.output_at(
            (area.x + area.width / 2) as f64,
            (area.y + area.height / 2) as f64,
        );
        self.draw_scale_at(out.as_ref()).max(1)
    }

    /// The app index was rescanned (`appindex`): rank the typed text
    /// against the new one, so `matches` never points into an index that
    /// is gone.
    pub fn launcher_index_changed(&mut self) {
        if self.launcher.is_some() {
            self.rerank_launcher();
            self.redraw_launcher();
        }
    }

    /// Work out the answer, rank the app index and find the settings for
    /// the typed text, and hand the rows to the model. The rows' icons are
    /// loaded at the scale of the panel's output; a scale change
    /// mid-typing is picked up by the next key.
    fn rerank_launcher(&mut self) {
        let px = self.launcher_row_icon_px();
        let candidates = if self.config.launcher_windows {
            self.launcher_window_candidates()
        } else {
            Vec::new()
        };
        let live = crate::loginlink::desk_offers(self);
        let State {
            launcher,
            app_index,
            app_files,
            icons,
            windows,
            ..
        } = self;
        let Some(v) = launcher.as_mut() else {
            return;
        };
        let query = v.model.query().to_string();
        let names: Vec<WindowName> = (candidates.iter())
            .filter_map(|&id| windows.iter().find(|w| w.id == id))
            .map(|w| {
                let app_id = w.entry_app(app_index);
                let app = reprisefs::apps::AppId::new(&app_id)
                    .and_then(|a| reprisefs::apps::entry_for_app_id(app_index, &a, |_| true))
                    .map_or(app_id.clone(), |e| e.name.clone());
                WindowName {
                    title: w.shown_title(),
                    app,
                }
            })
            .collect();
        let found = rank_windows(&query, &names, launcher::MAX_WINDOWS);
        let calc = calc_row(&query);
        v.model.set_calc(calc.as_ref().map(|(name, _)| Row {
            name: name.clone(),
            icon: calc_icon(icons, px),
        }));
        v.answer = calc.map(|(_, answer)| answer);
        let matches = rank_apps(&query, app_index, app_files, launcher::MAX_ROWS);
        let best_app = (matches.first()).and_then(|&i| {
            (app_index[i].search_names())
                .filter_map(|n| name_tier(&query, n))
                .max()
        });
        let first = windows_first(found.first().map(|h| h.1), best_app);
        v.windows = found.iter().map(|&(i, _)| candidates[i]).collect();
        let window_rows = (found.iter())
            .map(|&(i, _)| Row {
                name: names[i].title.clone(),
                icon: (windows.iter().find(|w| w.id == candidates[i]))
                    .and_then(|w| crate::icon::window_icon(icons, app_index, w, px))
                    .map(std::sync::Arc::unwrap_or_clone),
            })
            .collect();
        v.model.set_windows(window_rows, first);
        v.settings = found_settings(&query, app_index, &matches, launcher::MAX_SETTINGS, live);
        let settings = v
            .settings
            .iter()
            .map(|s| launcher::FoundRow {
                name: s.name(app_index),
                detail: s.detail(&query, app_index).unwrap_or_default(),
                icon: s.icon(app_index).and_then(|n| unread(icons, &n, px)),
            })
            .collect();
        let first = settings_first(&query, app_index, &matches, &v.settings);
        v.model.set_settings(settings, first);
        let names = reprisefs::apps::shown_names(app_index, &matches);
        let rows: Vec<launcher::FoundRow> = (matches.iter().zip(names))
            .map(|(&ai, name)| {
                let a = &app_index[ai];
                launcher::FoundRow {
                    name,
                    detail: String::new(),
                    icon: unread(icons, a.listed_icon(), px),
                }
            })
            .collect();
        let loose = only_loose(&query, app_index, app_files, &matches);
        v.model.set_loose(loose);
        v.matches = matches;
        v.model.set_rows(rows);
    }

    /// Icons landed or names turned out to decode at no size: every row looks its icon up again
    /// (a file row picks its name again), and the panel draws again if one changed.
    pub(crate) fn launcher_icons_landed(&mut self) {
        let px = self.launcher_row_icon_px();
        let State {
            launcher,
            app_index,
            icons,
            windows,
            desktop,
            ..
        } = self;
        let Some(v) = launcher.as_mut() else {
            return;
        };
        let windows = (v.windows.iter())
            .map(|id| {
                (windows.iter().find(|w| w.id == *id))
                    .and_then(|w| crate::icon::window_icon(icons, app_index, w, px))
                    .map(std::sync::Arc::unwrap_or_clone)
            })
            .collect();
        let apps = (v.matches.iter())
            .map(|&i| {
                let name = app_index.get(i).map(reprisefs::apps::AppEntry::listed_icon);
                name.and_then(|n| unread(icons, n, px))
            })
            .collect();
        let settings = (v.settings.iter())
            .map(|s| s.icon(app_index).and_then(|n| unread(icons, &n, px)))
            .collect();
        let empty;
        let mime = match desktop.as_ref() {
            Some(d) => &d.mime,
            None => {
                empty = reprisefs::apps::MimeDb::empty();
                &empty
            }
        };
        let found = (v.search.sections())
            .map(|(source, rows)| {
                (rows.iter())
                    .map(|f| v.search.icon(source, f, mime, icons, px))
                    .collect()
            })
            .collect();
        let refill = launcher::Refill {
            calc: (v.answer.as_ref()).and_then(|_| calc_icon(icons, px)),
            windows,
            apps,
            settings,
            found,
        };
        if v.model.refill_icons(refill) || v.picked_waits {
            self.redraw_launcher();
        }
    }

    /// The text changed: [`State::file_query_changed`], and show the found rows it keeps.
    fn launcher_query_changed(&mut self) {
        let Some(v) = self.launcher.as_ref() else {
            return;
        };
        let query = v.model.query().to_string();
        self.file_query_changed(SearchOwner::Launcher, &query, launcher::MAX_FILES);
        self.show_launcher_found();
    }

    /// Hands the model the search's sections as they stand.
    pub(crate) fn show_launcher_found(&mut self) {
        let px = self.launcher_row_icon_px();
        let State {
            launcher,
            icons,
            desktop,
            recent,
            ..
        } = self;
        let Some(v) = launcher.as_mut() else {
            return;
        };
        let empty;
        let mime = match desktop.as_ref() {
            Some(d) => &d.mime,
            None => {
                empty = reprisefs::apps::MimeDb::empty();
                &empty
            }
        };
        let found = (v.search.sections())
            .map(|(source, rows)| Section {
                heading: source.heading().to_string(),
                rows: (rows.iter())
                    .map(|f| v.search.row(source, f, recent.user_dirs(), mime, icons, px))
                    .collect(),
            })
            .collect();
        v.model.set_found(found);
    }

    pub fn redraw_launcher(&mut self) {
        let Some(v) = self.launcher.as_mut() else {
            return;
        };
        launcher::settle(&mut v.model, &self.config.theme);
        let tree = v.tree;
        let was = self.scene.outputs_of(tree);
        let lay = launcher::layout(&v.model, &self.config.theme);
        let at = panel_origin(v.area, lay.width);
        let out = self.output_at(
            (at.0 + lay.width / 2) as f64,
            (at.1 + lay.height / 2) as f64,
        );
        let target = self.target_at(out.as_ref());
        let scale = target.scale();
        let theme = self.config.theme.scaled(scale);
        // The canvas reaches past the panel by the glass shadow, if any.
        let m = panel::margin(&self.config.theme);
        let pane = match self.config.theme.glass() {
            Some(g) if crate::glass::wanted(&self.config) => Some(Pane {
                shapes: vec![PaneShape {
                    rect: Rect::new(0, 0, lay.width, lay.height),
                    corner: g.panel.corner,
                    square_bottom: false,
                    square_top: false,
                    square_left: false,
                    square_right: false,
                }],
                holes: Vec::new(),
            }),
            _ => None,
        };
        let preedit = self.ime_field_preedit(crate::caret::Editor::Launcher);
        let State {
            launcher,
            icons,
            desktop,
            app_index,
            scene,
            glass,
            text,
            caret,
            windows,
            ..
        } = self;
        let Some(v) = launcher.as_mut() else {
            return;
        };
        v.at = at;
        scene.set_position(v.tree, at.0, at.1);
        scene.set_position(v.buffer, -m.left, -m.top);
        scene.set_input(
            v.buffer,
            Input::Rect(Rectangle::new(
                (m.left, m.top).into(),
                (lay.width, lay.height).into(),
            )),
        );
        v.backdrop.set(scene, glass, v.glass_tree, pane);
        let empty;
        let mime = match desktop.as_ref() {
            Some(d) => &d.mime,
            None => {
                empty = reprisefs::apps::MimeDb::empty();
                &empty
            }
        };
        let px = launcher::ICON * scale;
        let waits = icons.waits();
        let icon = picked_icon(v, icons, app_index, mime, windows, px)
            .unwrap_or_else(|| reprisekit::icon::fallback(&theme, px));
        v.picked_waits = icons.waits() != waits;
        let mut canvas = launcher::draw(
            &theme,
            text.for_target(target),
            &v.model,
            Some(&icon),
            caret.on,
            preedit.as_ref(),
        );
        upload_scaled(scene, v.buffer, &canvas, scale);
        let spot = canvas.take_spot();
        let origin = (at.0 - m.left, at.1 - m.top);
        self.ime_field_drawn(crate::caret::Editor::Launcher, spot, origin, scale);
        self.redraw_nodes(was, &[tree.into()]);
        crate::access::touch(self);
    }

    /// The windows the launcher can find, the most recently focused first: those
    /// with a task button on any desktop.
    fn launcher_window_candidates(&self) -> Vec<WindowId> {
        let listed = |w: &crate::window::Window| self.has_task_button(w);
        let recent = self.focus_order.iter().rev().copied();
        let rest = self.windows.iter().map(|w| w.id);
        let mut out: Vec<WindowId> = Vec::new();
        for id in recent.chain(rest) {
            if !out.contains(&id) && self.win(id).is_some_and(listed) {
                out.push(id);
            }
        }
        out
    }

    pub fn launcher_access(&self) -> Option<reprisekit::access::Tree> {
        use reprisekit::access::{ROOT, accesskit::Role};
        let v = self.launcher.as_ref()?;
        let lay = launcher::layout(&v.model, &self.config.theme);
        let rect = Rect::new(v.at.0, v.at.1, lay.width, lay.height);
        let mut tree = crate::access::root(Role::Window, &tr!("start-launcher-name"), rect);
        let px = self.config.theme.fonts.size_px;
        let theme = &self.config.theme;
        let focus = launcher::access(&v.model, &self.text, px, &mut tree, ROOT, theme);
        tree.set_focus(focus);
        Some(tree)
    }
}

/// The big icon beside the field at `px`: the picked row's, else the search glass; None draws
/// the fallback glyph.
fn picked_icon(
    v: &LauncherView,
    icons: &mut crate::icontheme::IconCache,
    app_index: &[reprisefs::apps::AppEntry],
    mime: &reprisefs::apps::MimeDb,
    windows: &[crate::window::Window],
    px: i32,
) -> Option<crate::raster::Canvas> {
    let name = match v.model.picked() {
        Some(Pick::Calc) => return calc_icon(icons, px),
        Some(Pick::Window(i)) => {
            let win = (v.windows.get(i)).and_then(|&id| windows.iter().find(|w| w.id == id));
            let icon = win.and_then(|w| crate::icon::window_icon(icons, app_index, w, px));
            if let Some(icon) = icon {
                return Some(std::sync::Arc::unwrap_or_clone(icon));
            }
            None
        }
        Some(Pick::Setting(i)) => v.settings.get(i).and_then(|s| s.icon(app_index)),
        Some(Pick::App(i)) => (v.matches.get(i))
            .and_then(|&ai| app_index.get(ai))
            .map(|a| a.listed_icon().to_string()),
        Some(Pick::Found(s, i)) => {
            if let Some((p, m)) = v.search.result(s, i) {
                return p.result_icon(m, icons, px);
            }
            if let Some(p) = v.search.path(s, i) {
                return file_row_icon(p, v.search.is_dir(p), mime, icons, px);
            }
            None
        }
        None => None,
    };
    unread(icons, name.as_deref().unwrap_or("system-search"), px)
}

/// Icon `name` for a launcher row, its file never read on the loop ([`crate::icon::unread`]).
fn unread(
    icons: &mut crate::icontheme::IconCache,
    name: &str,
    px: i32,
) -> Option<crate::raster::Canvas> {
    crate::icon::unread(icons, name, px).map(std::sync::Arc::unwrap_or_clone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::CALC_ICONS;
    use reprisekit::textedit::EditKey;

    #[test]
    fn enter_escape_the_arrows_and_the_menu_keys_win_over_the_fields_edit_key() {
        let press = |sym: u32, mods: u32| DialogKey {
            syms: vec![sym],
            mods,
            edit: Some(EditKey::Insert("x".into())),
        };
        assert_eq!(key_of(&press(keys::KEY_Return, 0)), Some(Key::Enter));
        assert_eq!(
            key_of(&press(keys::KEY_KP_Enter, keys::MOD_CTRL)),
            Some(Key::CtrlEnter)
        );
        assert_eq!(key_of(&press(keys::KEY_Escape, 0)), Some(Key::Escape));
        assert_eq!(key_of(&press(keys::KEY_KP_Up, 0)), Some(Key::Up));
        assert_eq!(key_of(&press(keys::KEY_Down, 0)), Some(Key::Down));
        assert_eq!(key_of(&press(keys::KEY_Menu, 0)), Some(Key::Menu));
        assert_eq!(
            key_of(&press(keys::KEY_F10, keys::MOD_SHIFT)),
            Some(Key::Menu)
        );
        assert_eq!(
            key_of(&press(
                keys::KEY_F10,
                keys::MOD_SHIFT | keys::MOD_MOD2 | keys::MOD_CAPS
            )),
            Some(Key::Menu),
            "the lock keys make no difference"
        );
        assert_ne!(key_of(&press(keys::KEY_F10, 0)), Some(Key::Menu));
        assert_eq!(
            key_of(&press(keys::KEY_x, 0)),
            Some(Key::Char(EditKey::Insert("x".into())))
        );
        let shift = DialogKey {
            syms: vec![keys::KEY_Shift_L],
            mods: keys::MOD_SHIFT,
            edit: None,
        };
        assert_eq!(key_of(&shift), None, "a modifier alone does nothing");
    }

    #[test]
    fn the_panel_centres_across_the_usable_area_a_fifth_of_the_way_down() {
        let area = Rect::new(100, 40, 1820, 1040);
        assert_eq!(
            panel_origin(area, launcher::W),
            (100 + (1820 - launcher::W) / 2, 40 + 1040 / 5)
        );
        let small = Rect::new(10, 20, 300, 100);
        assert_eq!(panel_origin(small, 420), (10, 40));
    }

    fn typed(h: &mut crate::harness::Harness, text: &str) {
        let v = h.state.launcher.as_mut().expect("the launcher is open");
        let event = v.model.key(Key::Char(EditKey::Insert(text.into())));
        h.state.apply_launcher(event);
    }

    /// An editor minimized on desktop 2 and a terminal focused on desktop 1.
    fn two_windows(h: &mut crate::harness::Harness) -> (crate::harness::TestClient, WindowId) {
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let editor = h.map_toplevel(&mut c, "org.example.Editor", 300, 200);
        c.side.shells[editor.shell]
            .toplevel
            .set_title("notes.txt - Editor".into());
        c.side.shells[editor.shell].surface.commit();
        let term = h.map_toplevel(&mut c, "org.example.Term", 300, 200);
        h.roundtrip(&mut c);
        h.state.set_minimized(editor.id, true);
        h.state.move_to_desktop(&[editor.id], 1);
        h.state.focus_window(term.id);
        (c, editor.id)
    }

    #[test]
    fn typing_finds_an_open_window_and_enter_brings_it_up_on_its_desktop() {
        let mut h = crate::harness::Harness::new();
        let (_c, editor) = two_windows(&mut h);
        h.state.toggle_launcher();
        typed(&mut h, "notes");
        let v = h.state.launcher.as_ref().unwrap();
        assert_eq!(v.windows, [editor], "found by its title");
        assert_eq!(v.model.picked(), Some(Pick::Window(0)));
        h.state.apply_launcher(Event::Launch(Pick::Window(0)));
        assert!(h.state.launcher.is_none(), "the launcher closes");
        let win = h.state.win(editor).unwrap();
        assert!(!win.minimized, "the window comes back");
        assert_eq!(h.state.desktops.current, 1, "on its own desktop");
        assert_eq!(h.state.focused, Some(editor));
    }

    #[test]
    fn typing_a_sandboxed_x11_programs_name_finds_its_window() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_titled(&mut c, "love", "Level 3", (300, 200)).id;
        let id = "giraffe_giraffe.desktop".parse().unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=Giraffe\nExec=giraffe\n";
        h.state.app_index = vec![reprisefs::apps::parse_desktop(text, &id).unwrap()];
        h.state.win_mut(w).unwrap().x11_sandbox = reprisefs::apps::AppId::new("giraffe_giraffe");
        h.state.toggle_launcher();
        typed(&mut h, "giraffe");
        assert_eq!(h.state.launcher.as_ref().unwrap().windows, [w]);
    }

    #[test]
    fn with_windows_turned_off_the_launcher_lists_none() {
        let mut h = crate::harness::Harness::with_config(crate::config::Config {
            base: repriseconf::config::Config {
                launcher_windows: false,
                ..Default::default()
            },
            ..Default::default()
        });
        let _c = two_windows(&mut h);
        h.state.toggle_launcher();
        typed(&mut h, "notes");
        let v = h.state.launcher.as_ref().unwrap();
        assert!(v.windows.is_empty());
        assert!(
            !v.model
                .list
                .items
                .iter()
                .any(|i| i == &launcher::windows_heading())
        );
    }

    /// `[launcher] contents` decides whether a launcher has a Contents section, read as it opens.
    #[test]
    fn the_contents_section_follows_the_config_from_the_next_launcher_on() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let heads = |h: &crate::harness::Harness| -> Vec<String> {
            let v = h.state.launcher.as_ref().expect("the launcher is open");
            v.search
                .sections()
                .map(|(s, _)| s.heading().into())
                .collect()
        };
        h.state.toggle_launcher();
        typed(&mut h, "notes");
        assert_eq!(heads(&h), ["Files"], "off by default");
        h.state.toggle_launcher();
        let mut on = h.state.config.clone();
        on.base.launcher_contents = true;
        crate::configwatch::reload(&mut h.state, on);
        h.state.toggle_launcher();
        typed(&mut h, "notes");
        assert_eq!(heads(&h), ["Files", "Contents"]);
    }

    #[test]
    fn at_200_percent_text_a_program_rows_icon_is_32_px_in_every_look() {
        use reprisekit::icontheme::{IconCache, IconTheme};
        let root = crate::icon::svg_theme(&["chess-test"], &[]);
        for interface in ["glass", "classic", "blue"] {
            let toml = format!(
                "[appearance]\ninterface = \"{interface}\"\n[accessibility]\ntext_size = 200\n"
            );
            let config = crate::config::Config::parse(&toml).unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            crate::fsjobs::setup(&mut h.state);
            h.output("TEST-1", 1024, 768);
            h.state.icons = IconCache::new(IconTheme::load("test", std::slice::from_ref(&root)));
            h.state.app_index = vec![reprisefs::apps::AppEntry {
                plain_name: None,
                name: "Chess".into(),
                exec_line: "chess".into(),
                terminal: false,
                id: "Chess.desktop".parse().unwrap(),
                icon: Some("chess-test".into()),
                startup_wm_class: None,
                categories: vec!["Game".into()],
                mime_types: Vec::new(),
                shown: true,
                path: None,
                actions: Vec::new(),
                dbus_activatable: false,
                origin: None,
                added_from: None,
            }];
            h.state.toggle_launcher();
            typed(&mut h, "chess");
            crate::icon::land(&mut h);
            let m = &h.state.launcher.as_ref().expect("the launcher").model;
            let icons: Vec<_> = m.icons.iter().flatten().collect();
            assert_eq!(icons.len(), 1, "{interface}: the Chess row's icon");
            assert_eq!((icons[0].width, icons[0].height), (32, 32), "{interface}");
            assert!(
                crate::icon::red(icons[0]),
                "{interface}: the theme's icon landed"
            );
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Programs "Notes 1" to "Notes 8".
    fn notes_apps() -> Vec<reprisefs::apps::AppEntry> {
        (1..=8)
            .map(|i| reprisefs::apps::AppEntry {
                plain_name: None,
                name: format!("Notes {i}"),
                exec_line: "notes".into(),
                terminal: false,
                id: format!("Notes{i}.desktop").parse().unwrap(),
                icon: None,
                startup_wm_class: None,
                categories: Vec::new(),
                mime_types: Vec::new(),
                shown: true,
                path: None,
                actions: Vec::new(),
                dbus_activatable: false,
                origin: None,
                added_from: None,
            })
            .collect()
    }

    #[test]
    fn the_panel_keeps_its_place_as_the_list_grows_and_shrinks() {
        for interface in ["glass", "classic", "blue"] {
            let toml = format!("[appearance]\ninterface = \"{interface}\"\n");
            let config = crate::config::Config::parse(&toml).unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", 1280, 720);
            h.state.update_layout();
            h.state.app_index = notes_apps();
            h.state.toggle_launcher();
            let panel = |h: &crate::harness::Harness| {
                let v = h.state.launcher.as_ref().unwrap();
                let lay = launcher::layout(&v.model, &h.state.config.theme);
                (v.at, lay.height)
            };
            let (opened, empty) = panel(&h);
            typed(&mut h, "notes");
            let (at, eight) = panel(&h);
            assert_eq!(at, opened, "{interface}: with eight rows");
            typed(&mut h, " 3");
            let (at, one) = panel(&h);
            assert_eq!(at, opened, "{interface}: with one row");
            assert!(
                empty < one && one < eight,
                "{interface}: {empty} {one} {eight}"
            );
        }
    }

    /// At 200% text in every look, on 720x450 and 960x540 screens at scale 1 and 2, the panel
    /// opens inside the work area and the last program row scrolls into it.
    #[test]
    fn at_200_percent_the_panel_fits_a_short_screens_work_area() {
        use smithay::output::Scale;
        let apps = notes_apps();
        for interface in ["glass", "classic", "blue"] {
            for (w, h_px) in [(720, 450), (960, 540)] {
                for scale in [1, 2] {
                    let at = format!("{interface} {w}x{h_px} @{scale}");
                    let toml = format!(
                        "[appearance]\ninterface = \"{interface}\"\n[accessibility]\ntext_size = 200\n"
                    );
                    let config = crate::config::Config::parse(&toml).unwrap();
                    let mut h = crate::harness::Harness::with_config(config);
                    let out = h.output("TEST-1", w * scale, h_px * scale);
                    out.change_current_state(None, None, Some(Scale::Integer(scale)), None);
                    h.state.update_layout();
                    h.state.app_index = apps.clone();
                    h.state.toggle_launcher();
                    typed(&mut h, "notes");
                    for _ in 0..7 {
                        let v = h.state.launcher.as_mut().unwrap();
                        let event = v.model.key(Key::Down);
                        h.state.apply_launcher(event);
                    }
                    let v = h.state.launcher.as_ref().unwrap();
                    assert_eq!(v.model.picked(), Some(Pick::App(7)), "{at}");
                    let theme = &h.state.config.theme;
                    let lay = launcher::layout(&v.model, theme);
                    let panel = Rect::new(v.at.0, v.at.1, lay.width, lay.height);
                    let usable = h.state.usable_area(Some(&out));
                    assert_eq!((usable.width, usable.x), (w, 0), "{at}");
                    assert!(
                        panel.x >= usable.x
                            && panel.y >= usable.y
                            && panel.right() <= usable.right()
                            && panel.bottom() <= usable.bottom(),
                        "{at}: {panel:?} in {usable:?}"
                    );
                    let line = v.model.list.selected.unwrap();
                    let row = launcher::row_rect(&v.model, line, theme);
                    assert!(
                        row.is_some_and(|r| r.y >= 0 && r.bottom() <= lay.height),
                        "{at}: the highlight shows, {row:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_pointer_drags_the_lists_thumb_and_lets_go_on_release() {
        use crate::input::Interaction;
        use smithay::output::Scale;
        let apps: Vec<_> = (1..=8)
            .map(|i| reprisefs::apps::AppEntry {
                plain_name: None,
                name: format!("Notes {i}"),
                exec_line: "notes".into(),
                terminal: false,
                id: format!("Notes{i}.desktop").parse().unwrap(),
                icon: None,
                startup_wm_class: None,
                categories: Vec::new(),
                mime_types: Vec::new(),
                shown: true,
                path: None,
                actions: Vec::new(),
                dbus_activatable: false,
                origin: None,
                added_from: None,
            })
            .collect();
        for interface in ["classic", "blue", "glass"] {
            for scale in [1, 2] {
                let at = format!("{interface} @{scale}");
                let toml = format!(
                    "[appearance]\ninterface = \"{interface}\"\n[accessibility]\ntext_size = 200\n"
                );
                let config = crate::config::Config::parse(&toml).unwrap();
                let mut h = crate::harness::Harness::with_config(config);
                let out = h.output("TEST-1", 720 * scale, 450 * scale);
                out.change_current_state(None, None, Some(Scale::Integer(scale)), None);
                h.state.update_layout();
                h.state.app_index = apps.clone();
                // The file search's late answer would replace the rows set below.
                h.state.config.launcher_files = false;
                h.state.toggle_launcher();
                typed(&mut h, "notes");
                let rows = (0..8)
                    .map(|i| launcher::FoundRow {
                        name: format!("notes {i}.txt"),
                        detail: "~/Documents".into(),
                        icon: None,
                    })
                    .collect();
                let v = h.state.launcher.as_mut().unwrap();
                v.model.set_found(vec![Section {
                    heading: "Files".into(),
                    rows,
                }]);
                h.state.redraw_launcher();
                let theme = h.state.config.theme.clone();
                let v = h.state.launcher.as_ref().unwrap();
                let lay = launcher::layout(&v.model, &theme);
                let sb = match lay.bar {
                    Some(sb) => sb,
                    None => {
                        let cm = theme.look.controls_at_100().grown(theme.text);
                        let ll = reprisekit::controls::listbox::layout(
                            &v.model.list,
                            lay.list.unwrap(),
                            &cm,
                        );
                        ll.scrollbar.expect("the list box's scrollbar")
                    }
                };
                let (x, y) = (v.at.0 + sb.x + sb.width / 2, v.at.1 + sb.y + sb.width + 2);
                h.pointer_to(x as f64, y as f64);
                h.button(crate::input::BTN_LEFT, true);
                assert_eq!(h.state.interaction, Interaction::PanelBar, "{at}");
                h.pointer_to((x - 200) as f64, (v_bottom(&h) + 30) as f64);
                let top = h.state.launcher.as_ref().unwrap().model.list.top;
                assert!(top > 0, "{at}: the list followed the thumb");
                h.button(crate::input::BTN_LEFT, false);
                assert_eq!(h.state.interaction, Interaction::Idle, "{at}");
                assert!(!h.state.launcher.as_ref().unwrap().model.bar_held(), "{at}");
                h.pointer_to(x as f64, y as f64);
                assert_eq!(
                    h.state.launcher.as_ref().unwrap().model.list.top,
                    top,
                    "{at}: let go, the list stays"
                );
            }
        }
    }

    /// The launcher panel's bottom edge in layout coordinates.
    fn v_bottom(h: &crate::harness::Harness) -> i32 {
        let v = h.state.launcher.as_ref().unwrap();
        v.at.1 + launcher::layout(&v.model, &h.state.config.theme).height
    }

    /// The calculator row's icon.
    fn calc_row_icon(h: &crate::harness::Harness) -> crate::raster::Canvas {
        let m = &h.state.launcher.as_ref().expect("the launcher").model;
        assert_eq!(m.pick(0), Some(Pick::Calc));
        m.icons[0].clone().expect("the calculator's icon")
    }

    #[test]
    fn a_cold_calculator_icon_lands_on_its_row() {
        let root = crate::icon::svg_theme(&[CALC_ICONS[0]], &[]);
        let mut h = crate::icon::two_outputs("classic", &root);
        h.state.toggle_launcher();
        typed(&mut h, "2+3");
        assert!(
            calc_row_icon(&h).pixels.iter().all(|&p| p == 0),
            "the stand-in is blank"
        );
        crate::icon::land(&mut h);
        assert!(
            crate::icon::red(&calc_row_icon(&h)),
            "the row took the icon"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_calculator_icon_that_never_decodes_gives_way_to_the_accessories_icon() {
        let root = crate::icon::svg_theme(&["applications-accessories"], &[CALC_ICONS[0]]);
        let mut h = crate::icon::two_outputs("classic", &root);
        h.state.toggle_launcher();
        typed(&mut h, "2+3");
        crate::icon::land(&mut h);
        assert!(
            crate::icon::red(&calc_row_icon(&h)),
            "applications-accessories shows once accessories-calculator fails"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_picked_calculator_icon_gives_way_to_the_accessories_icon_and_draws_once_it_lands() {
        let root = crate::icon::svg_theme(&["applications-accessories"], &[CALC_ICONS[0]]);
        let mut h = crate::icon::two_outputs("classic", &root);
        h.state.toggle_launcher();
        typed(&mut h, "2+3");
        let picked = |h: &crate::harness::Harness| {
            let v = h.state.launcher.as_ref().expect("the launcher");
            assert_eq!(v.model.picked(), Some(Pick::Calc));
            v.picked_waits
        };
        assert!(picked(&h), "the big icon shows a stand-in");
        crate::icon::land(&mut h);
        assert!(!picked(&h), "the last draw had the big icon");
        let waits = h.state.icons.waits();
        let big = calc_icon(&mut h.state.icons, launcher::ICON).expect("the big icon");
        assert!(crate::icon::red(&big), "applications-accessories at 32 px");
        assert_eq!(h.state.icons.waits(), waits, "nothing left to wait on");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_launcher_asks_for_frames_only_on_its_output() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        h.pointer_to(500.0, 400.0);
        h.state.toggle_launcher();
        assert!(h.state.launcher.is_some());
        for step in ["redraw", "close"] {
            crate::backend::take_asks();
            match step {
                "redraw" => h.state.redraw_launcher(),
                _ => h.state.close_launcher(),
            }
            let asked = crate::backend::take_asks();
            assert!(!asked.is_empty(), "{step}: the launcher asks for a frame");
            assert!(
                asked.iter().all(|(o, _)| o == "TEST-1"),
                "{step}: only TEST-1, the launcher's output: {asked:?}"
            );
        }
    }
}
