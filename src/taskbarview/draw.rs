use std::{borrow::Cow, collections::HashSet, sync::Arc, time::Instant};

use reprisekit::taskbar::{Attention, BarSpan, ClockText, StateDamage};
use reprisescene::{Input, NodeId, TreeId};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use super::{
    Bar, DrawnBar, SPOT_TICK, StartMix, TaskWindows, app_icon, empty_layout, glow_colour,
    quick_icon, stands_over_menu, start_icon,
};
use crate::{
    compositor::{DeskScene, State},
    glass::{self, Pane, PaneShape},
    input::Interaction,
    output::upload_scaled,
    quicklaunch::QuickItem,
    raster::{Canvas, Rect},
    taskbar::{PopupCell, TaskEntry, TaskbarCounts, TaskbarHit, TaskbarLayout, TaskbarState},
    taskslide,
    window::WindowId,
};

impl State {
    /// The x of the drag's point, else the pointer's ([`State::drag_point`]), inside task button
    /// `i` of `bar`, logical px from the button's left edge, as the last draw laid the row out;
    /// None if `i` is stale.
    pub(super) fn task_pointer_x(&self, bar: &Bar, i: usize) -> Option<i32> {
        let r = bar.layout.tasks.get(i)?;
        let s = self.bar_drawn(&bar.output).shown;
        Some(self.drag_point().x as i32 - s.x - r.x)
    }

    /// Arm the spot tick if `tree`'s spot lags the pointer or was drawn part-faded.
    pub(super) fn spot_moved(&mut self, tree: TreeId) {
        let spot = (self.config.theme.look.style()).is_some_and(|s| s.task_spot().is_some());
        let Some(bar) = self.bar(tree).filter(|_| spot) else {
            return;
        };
        let armed = self.bar_shared.spot_timer.is_some();
        let (drawn, x, fading) = (bar.task_hot_x_drawn, bar.task_hot_x, bar.spot_fading);
        if crate::taskbar::spot_due(drawn, x, fading, armed) != crate::taskbar::SpotStep::Arm {
            return;
        }
        let token = self
            .handle
            .insert_source(Timer::from_duration(SPOT_TICK), |_, _, state| {
                state.spot_tick();
                TimeoutAction::Drop
            });
        match token {
            Ok(t) => self.bar_shared.spot_timer = Some(t),
            Err(e) => log::warn!("spot timer: {}", e.error),
        }
    }

    fn spot_tick(&mut self) {
        self.bar_shared.spot_timer = None;
        let due: Vec<TreeId> = (self.bars.iter())
            .filter(|b| {
                crate::taskbar::spot_due(b.task_hot_x_drawn, b.task_hot_x, b.spot_fading, false)
                    == crate::taskbar::SpotStep::Arm
            })
            .map(|b| b.tree)
            .collect();
        for t in due {
            self.redraw_taskbar(t);
        }
    }

    pub(super) fn held_task(&self, bar: &Bar) -> Option<usize> {
        let Interaction::TaskPress {
            bar: tree,
            key,
            dragging: false,
            ..
        } = self.interaction
        else {
            return None;
        };
        if tree != bar.tree {
            return None;
        }
        let i = crate::taskbar::find_task(&bar.slots, &key)?;
        let p = self.pointer_location();
        (self.bar_hit(bar, p.x, p.y) == TaskbarHit::Task(i)).then_some(i)
    }

    /// Draw `bar` without asking for a frame; whether anything it shows changed. An output out
    /// of the layout has an empty box: its bar hides and forgets its buttons, so neither a stale
    /// bar nor a closed window can be hit.
    pub(super) fn redraw_taskbar_with(&mut self, bar: &mut Bar, tasks: &TaskWindows) -> bool {
        #[cfg(test)]
        {
            bar.draws += 1;
        }
        let waits = self.icons.waits();
        let before = BarLook::of(&self.scene, bar);
        let b = self.layout_box(Some(&bar.output));
        // A bar whose output no longer has one draws nothing until `sync_bars` drops it.
        if b.width <= 0 || !self.has_bar(&bar.output) {
            self.scene.set_enabled(bar.tree, false);
            self.scene.set_enabled(bar.orb_tree, false);
            bar.glass
                .set(&mut self.scene, &self.glass, bar.glass_tree, None);
            bar.slots.clear();
            bar.shown = Default::default();
            bar.start_mix = None;
            bar.drawn = None;
            bar.orb_up = None;
            bar.spot_fading = false;
            bar.task_ghosts.clear();
            bar.task_fades.clear();
            bar.layout = empty_layout();
            return BarLook::of(&self.scene, bar) != before;
        }
        let target = self.target_at(Some(&bar.output));
        let scale = target.scale();
        let p = self.bar_placement(&bar.output);
        let chevron = crate::tray::chevron_shown(self);
        let hide_offer = crate::tray::drag::offers_hide(self, bar);
        let now = crate::animclock::now();
        let reveal = bar.tray_reveal.x(now).max(0);
        let hidden = crate::trayreveal::hidden(self);
        let revealed = crate::trayreveal::cells(
            p.edge.is_side(),
            &self.config.theme.taskbar_shape(),
            hidden,
            reveal,
        );
        let mut tray_icons =
            crate::tray::bar_icons(self, self.config.theme.icon_size() * scale, revealed);
        let base = crate::opaquebar::bar_theme(&self.config, bar.opaque);
        let base = base.as_ref();
        let m = &base.metrics;
        let (locked, bands) = (self.bar_shared.locked, self.bar_shared.bands);
        let show_desktop = self.config.taskbar.show_desktop_button;
        let [time, weekday, date] = crate::taskbar::bar_clock_lines();
        let measure = |s: &str| self.text.measure(s, false, base.fonts.size_px);
        let with_weekday = !p.edge.is_side()
            && (base.taskbar_shape().bar_clock_lines(m, p.thickness))
                .is_some_and(|l| l.weekday.is_some());
        let clock_off =
            (self.config.taskbar.icons_off).contains(&reprisekit::trayart::SystemIcon::Clock);
        let clock_text = (!clock_off).then(|| ClockText {
            time: measure(&time),
            date: match with_weekday {
                true => measure(&date).max(measure(&weekday)),
                false => measure(&date),
            },
        });
        let theme = if scale == 1 {
            Cow::Borrowed(base)
        } else {
            Cow::Owned(base.scaled(scale))
        };
        let px = theme.icon_size();
        let active = self.active_task_window();
        let slide = self.config.effects.task_button_slide && !self.task_dragging(bar.tree);
        let row_source = taskslide::RowSource {
            desktop: self.desktops.current,
            pins: (self.quicklaunch.iter())
                .filter(|_| self.config.taskbar.pinned)
                .map(|q| q.file.clone())
                .collect(),
        };
        let own_cells = crate::tray::builtin::shown(self);
        let calling = (self.tray.as_ref()).map_or_else(Vec::new, |t| t.calling());
        let icons = &mut self.icons;
        let pinned = self.config.taskbar.pinned;
        // No band with Toolbars > Quick Launch unchecked, nor while
        // `pinned` puts the Quick Launch items on the task row, which
        // shows them whatever the band would.
        let quick_icons: Vec<Option<Arc<Canvas>>> = if pinned || !self.bar_shared.quick_shown {
            Vec::new()
        } else {
            self.quicklaunch
                .iter()
                .map(|q| quick_icon(icons, q.entry.icon.as_deref(), px))
                .collect()
        };
        let TaskWindows {
            windows,
            apps,
            places,
            dialogs,
            pager,
        } = tasks;
        let (pin_count, pin_of, pin_icons): (usize, Vec<Option<usize>>, Vec<Option<String>>) =
            if pinned {
                let pins: &[QuickItem] = &self.quicklaunch;
                let index = &self.app_index;
                let terminal = &self.config.terminal;
                let commands = (pins.iter()).map(|p| p.entry.action.program_command(terminal));
                let runs = (self.bar_shared.pin_apps)
                    .of(commands, |c| crate::spawn::command_app(c, index));
                let pin_of = (windows.iter())
                    .map(|&id| {
                        let win = self.windows.iter().find(|w| w.id == id);
                        let a = &win.map(|w| w.entry_app(index)).unwrap_or_default();
                        let id = reprisefs::apps::AppId::new(a)
                            .and_then(|a| reprisefs::apps::entry_for_app_id(index, &a, |_| true));
                        let file = id.map(|e| e.id.as_str());
                        crate::taskbar::pin_for(pins, a, file)
                            .or_else(|| crate::taskbar::action_pin_for(runs, a, file))
                    })
                    .collect();
                let icons = pins.iter().map(|q| q.entry.icon.clone()).collect();
                (pins.len(), pin_of, icons)
            } else {
                (0, Vec::new(), Vec::new())
            };
        let shape = base.taskbar_shape();
        let span = BarSpan {
            edge: p.edge,
            length: if p.edge.is_side() { b.height } else { b.width },
            thickness: p.thickness,
        };
        let mut layout = TaskbarLayout::compute_on(
            m,
            &shape,
            span,
            locked,
            TaskbarCounts {
                quick: quick_icons.len(),
                pager: pager.len(),
                tasks: apps.len() + pin_count + dialogs.len(),
                tray: tray_icons.len() - revealed,
                items: calling.len(),
                live: own_cells.iter().filter(|b| b.live()).count(),
                show_desktop,
                chevron,
                hide_offer,
                hidden,
                reveal,
                meter: self.config.taskbar.network_meter.then(|| {
                    let row = shape.button_row(m);
                    let px = reprisekit::netmeter::font_px(&self.text, base.fonts.size_px, row, 1);
                    reprisekit::netmeter::size(&self.text, px)
                }),
            },
            clock_text,
            bands,
        );
        crate::tray::keep_run(&mut tray_icons, revealed, layout.tray_hidden);
        crate::tray::keep_cells(&mut tray_icons, &calling, &own_cells, &layout);
        let clock = if clock_off || layout.clock.is_empty() {
            String::new()
        } else {
            match layout.clock_lines {
                Some(l) if l.weekday.is_some() => format!("{time}\n{weekday}\n{date}"),
                Some(_) => format!("{time}\n{date}"),
                None => time,
            }
        };
        let mode = self.config.taskbar.buttons;
        let flash_for = std::time::Duration::from_secs(self.config.taskbar.attention_flash.into());
        let now = crate::animclock::now();
        let dialog_tasks: Vec<crate::taskbar::DialogTask> = dialogs
            .iter()
            .map(|d| crate::taskbar::DialogTask {
                id: d.id,
                place: d.place,
            })
            .collect();
        let (slots, shown) = crate::taskbar::lay_slots(
            &mut layout,
            m,
            &shape,
            apps,
            places,
            &pin_of,
            pin_count,
            &dialog_tasks,
            mode,
            |s: &crate::taskbar::Slot| {
                s.windows.iter().any(|&i| active == Some(windows[i]))
                    || (s.dialog).is_some_and(|id| dialogs.iter().any(|d| d.id == id && d.active))
            },
        );
        let task_px = shape.task_icon * scale;
        let task_glow = base.look.style().and_then(|s| s.task_glow);
        let glow_of = |icon: &Option<Arc<Canvas>>| {
            task_glow
                .zip(icon.as_deref())
                .and_then(|(g, ic)| glow_colour(g, ic))
        };
        let index = &self.app_index;
        let wins = &self.windows;
        let win = |i: usize| wins.iter().find(|w| w.id == windows[i]);
        let live = |i: &usize| active == Some(windows[*i]);
        let entries: Vec<TaskEntry> = slots
            .iter()
            .map(|slot| {
                let group = &slot.windows;
                if let Some(d) = slot
                    .dialog
                    .and_then(|id| dialogs.iter().find(|d| d.id == id))
                {
                    let icon =
                        (d.icon.as_deref()).and_then(|n| crate::icon::unread(icons, n, task_px));
                    return crate::taskbar::dialog_entry(&d.title, d.active, icon);
                }
                if group.is_empty() {
                    let name = slot.pin.and_then(|k| pin_icons.get(k));
                    return TaskEntry {
                        title: String::new(),
                        active: false,
                        attention: Attention::None,
                        icon: name.and_then(|n| quick_icon(icons, n.as_deref(), task_px)),
                        glow: None,
                        keep: 0,
                    };
                }
                let icon = match win(group[0]) {
                    Some(w) => crate::icon::window_icon(icons, index, w, task_px),
                    None => app_icon(icons, index, &apps[group[0]], task_px),
                };
                let (title, keep) = if group.len() == 1 {
                    let title = win(group[0]).map(|w| crate::taskbar::task_title(index, w));
                    (title.unwrap_or_default(), 0)
                } else {
                    let windows = group.iter().filter_map(|&i| win(i));
                    let app = crate::taskbar::group_app(index, windows);
                    let name = crate::taskbar::group_name(index, &app);
                    crate::taskbar::group_title(&name, group.len())
                };
                TaskEntry {
                    title,
                    active: group.iter().any(live),
                    attention: (group.iter().filter_map(|&i| win(i)))
                        .filter(|w| w.attention.is_some())
                        .max_by_key(|w| w.attention)
                        .map_or(Attention::None, |w| {
                            crate::attention::phase(w.attention, now, flash_for)
                        }),
                    glow: glow_of(&icon),
                    icon,
                    keep,
                }
            })
            .collect();
        let group = mode == crate::config::TaskbarButtons::Group;
        let row_before = taskslide::Before::of(bar);
        let ring = (self.bar_shared.keys.as_ref())
            .filter(|k| k.bar == bar.tree)
            .and_then(|k| match k.at {
                TaskbarHit::Task(i) => Some((i, bar.slots.clone())),
                _ => None,
            });
        bar.slots = (slots.iter())
            .map(|s| crate::taskbar::Slot {
                windows: s.windows.iter().map(|&i| windows[i]).collect(),
                pin: s.pin,
                run: match (group, s.pin, s.windows.first()) {
                    (true, None, Some(&w)) => apps.get(w).filter(|a| !a.is_empty()).cloned(),
                    _ => None,
                },
                dialog: s.dialog,
            })
            .collect();
        if let Some((i, old)) = ring
            && let Some(j) = crate::taskbar::follow_task(&old, i, &bar.slots)
            && let Some(k) = self.bar_shared.keys.as_mut()
        {
            k.at = TaskbarHit::Task(j);
        }
        bar.shown = shown;
        bar.layout = layout;
        bar.task_row_source = row_source;
        let row_moves = taskslide::row_changed(bar, &self.scene, row_before, now, scale, slide);
        let start_icon = start_icon(&self.config, icons, scale);
        bar.tray_drag = crate::tray::drag::drawn(self, bar);
        bar.tray_drop_hides = crate::tray::drag::hides(self, bar);
        let task_hot = bar
            .task_hot
            .and_then(|key| crate::taskbar::find_task(&bar.slots, &key));
        bar.task_held = self.held_task(bar);
        // An idle pin's slot light has no spot, so moves over it redraw nothing.
        let spot = bar.task_held.or(task_hot).is_some_and(|i| {
            (base.look.style()).is_some_and(|s| {
                reprisekit::style::taskbar::task_draws_spot(s, bar.layout.pinned_idle(i))
            })
        });
        bar.task_hot_x_drawn = bar.task_hot_x.filter(|_| spot);
        let task_spot_fade =
            (spot && !bar.spot_fade.settled(now)).then(|| bar.spot_fade.value(now) as f32);
        bar.spot_fading = task_spot_fade.is_some();
        let motion = taskslide::draw_state(bar, crate::animclock::now(), scale);
        let pid = |w: WindowId| self.client_pid(w).and_then(|p| u32::try_from(p).ok());
        let any_shown = self.launcher_entries.any_shown();
        let owners: HashSet<u32> = match any_shown {
            true => self.windows.iter().filter_map(|w| pid(w.id)).collect(),
            false => HashSet::new(),
        };
        let task_progress = (bar.slots.iter())
            .map(|s| {
                if s.dialog.is_some() {
                    return None;
                }
                if !any_shown {
                    return None;
                }
                s.windows.iter().find_map(|id| {
                    let w = self.windows.iter().find(|w| w.id == *id)?;
                    let entries = &self.launcher_entries;
                    entries.progress(pid(w.id), &w.app_id(), &self.app_index, |p| {
                        owners.contains(&p)
                    })
                })
            })
            .collect();
        let task_badge = if self.config.taskbar.badges && self.launcher_entries.any_badge() {
            (slots.iter())
                .map(|slot| {
                    if slot.dialog.is_some() {
                        return None;
                    }
                    let app = slot.windows.first().map_or("", |&i| apps[i].as_str());
                    self.task_badge(app, slot.pin)
                })
                .collect()
        } else {
            Vec::new()
        };
        let state = TaskbarState {
            start_pressed: bar.start_pressed,
            start_focus: bar.start_pressed && self.menu_keys,
            focus: self.bar_focus(bar),
            start_icon,
            orb_glow: self.config.glass.orb_glow,
            quick_icons,
            quick_hot: bar.quick_hot,
            quick_pressed: bar.quick_pressed,
            quick_drop: bar.quick_drop,
            tray_drag: bar.tray_drag,
            quick_more: PopupCell {
                hot: bar.more_hot == Some(TaskbarHit::QuickMore),
                open: self.quick_more_open(bar.tree),
                held: false,
                ..PopupCell::default()
            },
            pager: pager.clone(),
            pager_hot: bar.pager_hot,
            pager_drop: bar.pager_drop,
            pager_mark: self.config.pager_mark,
            start_hot: bar.start_glow.lit(),
            task_hot,
            task_pressed: bar.task_held,
            task_hot_x: bar.task_hot_x_drawn,
            task_spot_fade,
            task_shift: motion.shift,
            task_fade: motion.fade,
            task_ghosts: motion.ghosts,
            task_float: motion.float,
            task_progress,
            task_badge,
            show_desktop_hot: bar.show_desktop_hot,
            more: PopupCell {
                hot: bar.more_hot == Some(TaskbarHit::More),
                open: self.more_open(bar.tree),
                held: false,
                attention: crate::attention::phase(
                    self.latest_ask(bar.hidden_slots()),
                    now,
                    flash_for,
                ),
            },
            chevron: PopupCell {
                hot: bar.chevron_hot,
                open: self.chevron_open(bar),
                held: bar.chevron_held || bar.tray_drop_hides,
                ..PopupCell::default()
            },
            tasks: entries,
            tray_icons,
            clock,
            meter: crate::netspeed::lines(self),
        };
        let layout = bar.layout.scaled(scale);
        let (text, start_text) = (
            self.text.for_target(target),
            self.start_text.for_target(target),
        );
        // The orb's own buffer: its rows past the bar, and held the whole
        // orb, which then stands over the menu unless a fullscreen window
        // covers the bar.
        let draw_orb = |state: &TaskbarState| {
            layout.start_orb(state.start_pressed).map(|r| {
                let mut c = Canvas::new(r.width as u32, r.height as u32);
                reprisekit::look::draw_start_above(&mut c, &theme, &layout, state);
                c
            })
        };
        let whole = Rect::new(0, 0, layout.width.max(1), layout.height);
        let redraw = |canvas: &mut Canvas, state: &TaskbarState, r: Rect| {
            reprisekit::look::redraw_taskbar_within(
                canvas, &theme, text, start_text, &layout, state, r,
            );
        };
        // `r` of the bar, on a canvas of its size.
        let paint = |state: &TaskbarState, r: Rect| {
            let mut canvas = Canvas::new(whole.width as u32, whole.height as u32);
            redraw(&mut canvas, state, r);
            if r == whole {
                canvas
            } else {
                canvas.copy_rect(r)
            }
        };
        let held = state.start_pressed;
        let fading =
            !bar.start_glow.settled(crate::animclock::now()) && base.look.style().is_some();
        // A fade leaves Start's cell between its two pictures, whatever `bar.drawn` says.
        let faded = bar.start_mix.take().is_some();
        let mut state = state;
        if fading {
            state.start_hot = false;
        }
        let (orb, damage) = match bar.drawn.take() {
            Some(d)
                if d.target == target
                    && (d.layout.width, d.layout.height) == (layout.width, layout.height) =>
            {
                let mut change = d.state.damage(&state, &d.layout, &layout);
                // Mid-fade, `redraw_start` draws Start.
                change.start = !fading && (faded || change.start);
                let damage = reprisekit::look::taskbar_damage(&theme, text, &layout, change);
                #[cfg(test)]
                bar.drawn_parts.push(damage);
                let orb = match change.start {
                    true => draw_orb(&state).map(|c| (c, true)),
                    false => d.orb.map(|c| (c, false)),
                };
                (orb, damage)
            }
            _ => (draw_orb(&state).map(|c| (c, true)), Some(whole)),
        };
        let part = damage.map(|r| (paint(&state, r), r));
        let start = StateDamage {
            start: true,
            cells: None,
        };
        if fading && let Some(at) = reprisekit::look::taskbar_damage(&theme, text, &layout, start) {
            let dark = (paint(&state, at), draw_orb(&state));
            state.start_hot = true;
            let lit = (paint(&state, at), draw_orb(&state));
            state.start_hot = false;
            bar.start_mix = Some(StartMix {
                dark,
                lit,
                at,
                held,
                target,
            });
        }
        let orb_up = orb.as_ref().map(|(c, fresh)| (c, *fresh));
        let up = self.upload_bar(
            bar,
            part.as_ref().map(|(c, r)| (c, *r)),
            orb_up,
            held,
            scale,
        );
        bar.orb_up = up.orb_up;
        bar.drawn = Some(DrawnBar {
            state,
            layout,
            target,
            orb: orb.map(|(c, _)| c),
        });
        if fading {
            self.redraw_start(bar, crate::animclock::now());
        }
        let painted = up.painted || fading;
        if row_moves {
            self.animate(crate::animclock::Anim::TaskSlide);
        }
        crate::trayreveal::follow_layout(self, bar, now);
        bar.tray_reveal_drawn = bar.tray_reveal.x(now);
        self.scene.set_enabled(bar.tree, true);
        self.lay_bar(bar);
        self.note_icon_waits(waits, crate::icon::IconWaiter::Bar(bar.tree));
        painted || BarLook::of(&self.scene, bar) != before
    }

    /// `lay_bar`, then a frame on the bar's output.
    pub(crate) fn place_bar(&mut self, bar: &mut Bar) {
        self.lay_bar(bar);
        crate::backend::schedule(self, &bar.output);
    }

    /// Place `bar`'s nodes and glass for its slide and hide state.
    fn lay_bar(&mut self, bar: &mut Bar) {
        let p = self.bar_drawn(&bar.output);
        let rows = self.shown_rows(bar);
        let orb = crate::barplace::orb_opacity(self.bar_hide.drawn(&bar.output));
        let scale = bar.buffer_scale;
        let wanted = glass::wanted(&self.config) && !bar.opaque;
        let scene = &mut self.scene;
        scene.set_position(bar.tree, p.shown.x, p.shown.y);
        scene.set_position(bar.orb_tree, p.shown.x, p.shown.y);
        scene.set_position(bar.buffer, rows.x, rows.y);
        let whole = rows == Rect::new(0, 0, bar.layout.width, bar.layout.height);
        let source = (!whole).then(|| {
            smithay::utils::Rectangle::new(
                (f64::from(rows.x * scale), f64::from(rows.y * scale)).into(),
                (
                    f64::from(rows.width * scale),
                    f64::from(rows.height * scale),
                )
                    .into(),
            )
        });
        scene.buffer_set_source_box(bar.buffer, source);
        scene.buffer_set_dest_size(bar.buffer, Some((rows.width, rows.height).into()));
        scene.set_enabled(bar.buffer, !rows.is_empty());
        let up = bar.orb_up.filter(|_| orb.is_some());
        scene.set_enabled(bar.start_above, up.is_some());
        scene.set_opacity(bar.start_above, orb.unwrap_or(0.0));
        scene.set_enabled(bar.orb_tree, up == Some(true));
        let pane = (wanted && !rows.is_empty()).then(|| Pane {
            shapes: vec![PaneShape {
                rect: rows,
                corner: &[],
                square_bottom: false,
                square_top: false,
                square_left: false,
                square_right: false,
            }],
            holes: Vec::new(),
        });
        bar.glass
            .set_surface(reprisekit::glass::tint::Surface::Taskbar);
        bar.glass
            .set(&mut self.scene, &self.glass, bar.glass_tree, pane);
    }

    /// The rows of `bar` its output shows, bar-local logical px: fewer while it slides or
    /// hides.
    fn shown_rows(&self, bar: &Bar) -> Rect {
        let p = self.bar_drawn(&bar.output);
        crate::barplace::on_output(&p, self.layout_box(Some(&bar.output)))
    }

    /// Shows Start's cell and orb as far as `bar`'s glow has faded at `now`; the last frame is
    /// the bar's picture at rest.
    fn redraw_start(&mut self, bar: &mut Bar, now: Instant) {
        let Some(m) = &bar.start_mix else { return };
        let l = bar.start_glow.level(now);
        let mix = |dark: &Canvas, lit: &Canvas| {
            let mut c = dark.clone();
            c.mix(lit, c.bounds(), l);
            c
        };
        let cell = mix(&m.dark.0, &m.lit.0);
        let orb = (m.dark.1.as_ref().zip(m.lit.1.as_ref())).map(|(d, h)| mix(d, h));
        let (at, held, scale) = (m.at, m.held, m.target.scale());
        let orb_up = orb.as_ref().map(|c| (c, true));
        bar.orb_up = self
            .upload_bar(bar, Some((&cell, at)), orb_up, held, scale)
            .orb_up;
        self.place_bar(bar);
        if bar.start_glow.settled(now) {
            bar.start_mix = None;
            if let Some(d) = bar.drawn.as_mut() {
                d.state.start_hot = l >= 0.5;
                d.orb = orb;
            }
        }
    }

    pub fn start_fade_step(&mut self, tree: TreeId, now: Instant) -> bool {
        self.with_bar(tree, |s, bar| {
            s.redraw_start(bar, now);
            let fading = bar.start_mix.is_some();
            // A step that changes no pixel still asks the next frame.
            if fading {
                crate::backend::schedule(s, &bar.output);
            }
            fading
        })
        .unwrap_or(false)
    }

    /// Show `orb` and `part`, the picture of one rect of the bar in device pixels, on `bar`'s
    /// buffers. The rest of the bar stays as shown, and so does an orb that is not fresh.
    fn upload_bar(
        &mut self,
        bar: &mut Bar,
        part: Option<(&Canvas, Rect)>,
        orb: Option<(&Canvas, bool)>,
        held: bool,
        scale: i32,
    ) -> Upload {
        let covered = self.under_fullscreen(bar);
        let rows = self.shown_rows(bar);
        let scene = &mut self.scene;
        // `lay_bar` sizes the buffer to the rows it shows.
        // Pixels changed only in rows a hidden bar keeps off its output ask no frame: the slide
        // that brings them on asks for its own.
        let mut painted = part.is_some_and(|(canvas, r)| {
            let (w, h) = (canvas.width as i32, canvas.height as i32);
            let whole = (bar.layout.width * scale, bar.layout.height * scale);
            let changed = match (w, h) == whole {
                true => scene.buffer_set_canvas(bar.buffer, &canvas.pixels, w, h),
                false => {
                    let at = (r.x, r.y).into();
                    scene.buffer_patch_canvas(bar.buffer, at, &canvas.pixels, w)
                }
            };
            changed.overlaps(smithay::utils::Rectangle::new(
                (rows.x * scale, rows.y * scale).into(),
                (rows.width * scale, rows.height * scale).into(),
            ))
        });
        bar.buffer_scale = scale;
        let l = &bar.layout;
        let over_menu = stands_over_menu(l, held, covered);
        let parent = if over_menu { bar.orb_tree } else { bar.tree };
        if scene.parent(bar.start_above) != Some(parent) {
            scene.reparent(bar.start_above, parent);
        }
        let pictured = l.start_orb(held).is_some() && orb.is_some();
        match (l.start_orb(held), orb) {
            (Some(r), Some((c, fresh))) => {
                if fresh {
                    painted |= upload_scaled(scene, bar.start_above, c, scale);
                }
                scene.set_position(bar.start_above, r.x, r.y);
                scene.set_enabled(bar.start_above, true);
                // Only Start takes the pointer, so a click beside the disc or on its
                // glow reaches what lies beneath.
                let layout = l.clone();
                scene.set_input(
                    bar.start_above,
                    Input::Test(Box::new(move |p| {
                        let (x, y) = (p.x.floor() as i32 + r.x, p.y.floor() as i32 + r.y);
                        layout.hit(x, y) == TaskbarHit::Start
                    })),
                );
            }
            _ => scene.set_enabled(bar.start_above, false),
        }
        scene.set_enabled(bar.orb_tree, over_menu);
        Upload {
            orb_up: pictured.then_some(over_menu),
            painted,
        }
    }
}

/// What `upload_bar` did: where the orb went (`Bar::orb_up`) and whether the bar's or the
/// orb's pixels changed.
struct Upload {
    orb_up: Option<bool>,
    painted: bool,
}

/// What a bar's nodes show apart from their pixels: places, flags, opacity, the orb's parent,
/// the buffer's size and scale, and the glass node. The glass pane is the buffer's rows.
#[derive(PartialEq)]
struct BarLook {
    nodes: Vec<NodeLook>,
    orb_parent: Option<TreeId>,
    sizes: [Option<(i32, i32)>; 2],
    buffer_scale: i32,
    glass: Vec<NodeId>,
}

/// A node's place, enabled flag and opacity.
type NodeLook = (Option<(i32, i32)>, bool, Option<f32>);

impl BarLook {
    fn of(scene: &DeskScene, bar: &Bar) -> BarLook {
        let nodes: [NodeId; 5] = [
            bar.tree.into(),
            bar.orb_tree.into(),
            bar.glass_tree.into(),
            bar.buffer.into(),
            bar.start_above.into(),
        ];
        let size = |b| scene.buffer_size(b).map(|s| (s.w, s.h));
        BarLook {
            nodes: (nodes.iter())
                .map(|&n| {
                    let at = scene.position(n).map(|p| (p.x, p.y));
                    (at, scene.enabled(n), scene.opacity(n))
                })
                .collect(),
            orb_parent: scene.parent(bar.start_above),
            sizes: [size(bar.buffer), size(bar.start_above)],
            buffer_scale: bar.buffer_scale,
            glass: scene.children(bar.glass_tree).to_vec(),
        }
    }
}
