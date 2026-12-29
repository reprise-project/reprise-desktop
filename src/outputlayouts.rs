//! Saved arrangements per set of connected monitors (`repriseconf::displays`): looked up when the
//! set changes, saved after a reload that changed `[[outputs]]`. An account's first session under
//! reprise-login, with no `displays.toml` and no `[[outputs]]`, takes the login screen's layout
//! (`FIRST_LAYOUT`) as its first one, when it names the connected monitors on their connectors.

use repriseconf::displays::{self, Layout, Layouts, Monitor, MonitorLayout, Plug};
use repriseconf::projection::{self, Home};
use repriselogin::machine::firstlayout::{self, FirstOutput, MAX_FIRST_LAYOUT};
use smithay::output::Output;

use crate::{
    backend::{Enable, HeadState},
    compositor::State,
    config::{OutputConfig, Transform, output_entry, primary_output},
    greeter::login_scale,
    output::{
        HeadRequest, ModeInfo, config_transform, panel_turn, pick_mode, transform, want_matches,
    },
};

pub struct SavedLayouts {
    /// The connected monitors' ids with their connectors, as last looked up.
    set: Vec<(String, String)>,
    /// The saved layout in force, by connector; None while `[[outputs]]` and automatic placement
    /// decide.
    active: Option<Vec<(String, MonitorLayout)>>,
    /// The connected set's primary connector as its layout saves it; None while `[[outputs]]`
    /// decides. A reload of `[[outputs]]` keeps it unless the reload moved `primary`.
    primary: Option<String>,
    /// The first connector to stand as the primary with neither naming one: it is the primary
    /// again after it left the layout and came back.
    stood_first: Option<String>,
    /// The `[[outputs]]` fingerprint the file carries when no one else changed it: the config's
    /// at start, then each save's or refusal's.
    seen: Option<String>,
    /// Connectors whose `[[outputs]]` mode was refused: each later `[[outputs]]` change tries them
    /// again and saves no layout while one stays refused.
    refused: Vec<String>,
    /// Where layouts are saved (displays.toml).
    pub path: std::path::PathBuf,
    /// The file did not answer when the connected set was last looked up: the lookup runs again
    /// once the state folder lands, unless a layout was saved meanwhile.
    pub(crate) owed: bool,
    /// A save came while no monitor was on yet: it runs once a queued enable is through
    /// ([`State::reenable`]).
    unsaved: bool,
    /// The places come from different arrangements, or one that came on was asked at none: gaps
    /// and overlaps are closed up as the monitors are shown.
    pub(crate) loose: bool,
    /// The login screen's layout, for a first start.
    pub first: std::path::PathBuf,
    /// An account's first session under reprise-login, which has saved no layout and taken none
    /// from `first` yet.
    pub(crate) may_seed: bool,
}

impl Default for SavedLayouts {
    fn default() -> SavedLayouts {
        SavedLayouts {
            set: Vec::new(),
            active: None,
            primary: None,
            stood_first: None,
            seen: None,
            refused: Vec::new(),
            path: displays::path(),
            owed: false,
            unsaved: false,
            loose: false,
            first: first_file(),
            may_seed: false,
        }
    }
}

impl SavedLayouts {
    pub fn get(&self, connector: &str) -> Option<&MonitorLayout> {
        let active = self.active.as_ref()?;
        active.iter().find(|(c, _)| c == connector).map(|(_, m)| m)
    }

    /// `connector` was asked on: the layout in force no longer holds it off. The save that
    /// follows comes too late for a panel the closed lid takes out and puts back meanwhile.
    pub fn asked_on(&mut self, connector: &str) {
        let mut active = self.active.iter_mut().flatten();
        if let Some((_, m)) = active.find(|(c, _)| c == connector) {
            m.enabled = true;
        }
    }

    pub fn primary(&self) -> Option<&str> {
        self.primary.as_deref()
    }
}

fn first_file() -> std::path::PathBuf {
    #[cfg(test)]
    return crate::harness::scratch().join("no-login-displays.toml");
    #[cfg(not(test))]
    firstlayout::FIRST_LAYOUT.into()
}

/// `heads`' monitor `ids` paired with their connectors, sorted: two monitors that swapped
/// connectors make another set, whose saved layout maps by connector anew.
fn connected_set(heads: &[HeadState], ids: &[String]) -> Vec<(String, String)> {
    let mut set: Vec<_> =
        (ids.iter().cloned()).zip(heads.iter().map(|h| h.output.name())).collect();
    set.sort();
    set
}

/// The ids of `heads`' monitors, in their order.
fn ids_of(heads: &[HeadState]) -> Vec<String> {
    let outputs: Vec<&Output> = heads.iter().map(|h| &h.output).collect();
    monitor_ids(&outputs)
}

/// `outputs`' monitor ids (`displays::monitor_ids`), in their order.
pub fn monitor_ids(outputs: &[&Output]) -> Vec<String> {
    let props: Vec<_> = (outputs.iter()).map(|o| (o.name(), o.physical_properties())).collect();
    let monitors: Vec<Monitor> = (props.iter())
        .map(|(name, p)| Monitor {
            connector: name,
            make: &p.make,
            model: &p.model,
            serial: &p.serial_number,
        })
        .collect();
    displays::monitor_ids(&monitors)
}

pub fn plug(output: &Output) -> Plug {
    (monitor_ids(&[output]).remove(0), output.name())
}

/// The one of `outputs` that counts for `output`'s monitor.
pub fn entry_of<'a>(outputs: &'a [OutputConfig], output: &Output) -> Option<&'a OutputConfig> {
    let (id, connector) = plug(output);
    output_entry(outputs, &connector, &id)
}

/// `first` as a layout, when it names each of the `connected` monitors (connector, monitor id,
/// modes, panel turn) on its connector, in a size that it offers, and nothing else.
pub fn seeded(
    first: &[FirstOutput],
    connected: &[(String, String, Vec<ModeInfo>, Transform)],
) -> Option<Layout> {
    if connected.is_empty() || first.len() != connected.len() {
        return None;
    }
    let mut monitors = Vec::new();
    for (connector, id, modes, turn) in connected {
        let f = (first.iter()).find(|f| f.output.name == *connector && f.monitor == *id)?;
        // `LoginMode` holds sides of at most 16384 and refreshes of at most 1000 Hz.
        let asked = f.output.mode.map(|m| repriseconf::config::OutputMode {
            width: m.width as i32,
            height: m.height as i32,
            refresh_mhz: m.refresh_mhz.map(|r| r as i32),
        });
        let i = match &asked {
            Some(m) => m.pick(modes)?,
            None => pick_mode(modes, None)?,
        };
        let mode = &modes[i];
        // The login screen's layout also says "normal" of a transform that nobody set.
        let transform = match f.output.transform {
            Transform::Normal => *turn,
            t => t,
        };
        let sideways = transform as u32 % 2 == 1;
        let side = if sideways { mode.height } else { mode.width };
        let width = (side as f32 / f.output.scale()).round() as i32;
        let m = MonitorLayout {
            enabled: true,
            mode: Some(repriseconf::config::OutputMode {
                width: mode.width,
                height: mode.height,
                refresh_mhz: Some(mode.refresh_mhz),
            }),
            position: f.output.position.unwrap_or_default(),
            scale: f.output.scale(),
            transform,
            primary: f.output.primary,
        };
        monitors.push((id.clone(), m, width, f.output.position.is_none()));
    }
    let mut right = (monitors.iter())
        .filter(|(.., auto)| !auto)
        .map(|(_, m, width, _)| m.position.0 + width)
        .max()
        .unwrap_or(0);
    for (_, m, width, auto) in &mut monitors {
        if *auto {
            m.position = (right, 0);
            right += *width;
        }
    }
    Some(Layout::new(monitors.into_iter().map(|(id, m, ..)| (id, m)).collect()))
}

/// `layout`'s monitors by connector, given the connected `connectors` and their `ids` alike.
pub fn by_connector(
    connectors: &[String],
    ids: &[String],
    layout: &Layout,
) -> Vec<(String, MonitorLayout)> {
    (connectors.iter().zip(ids))
        .filter_map(|(c, id)| {
            let (_, m) = layout.monitors.iter().find(|(i, _)| i == id)?;
            Some((c.clone(), m.clone()))
        })
        .collect()
}

/// What `apply_head` runs for a monitor saved as `m`; a mode is asked only when it differs from
/// `current` or the monitor is not `driven`.
pub fn head_request(
    m: &MonitorLayout,
    modes: &[ModeInfo],
    current: Option<usize>,
    driven: bool,
) -> HeadRequest {
    let mode = pick_mode(modes, m.mode.as_ref());
    let other = (mode.map(|i| &modes[i])).filter(|i| m.mode.is_some_and(|w| !want_matches(i, &w)));
    HeadRequest {
        enabled: m.enabled,
        mode: mode.filter(|&i| !driven || Some(i) != current),
        position: Some(m.position),
        transform: transform(m.transform),
        scale: f64::from(other.map_or(m.scale, |i| login_scale(i, false, m.scale))),
        adaptive_sync: None,
    }
}

/// What a connector scan plugged and unplugged. Its events only record here, and
/// [`State::connectors_changed`] lays out once after the last, so no layout is tried on a head
/// the same scan takes away.
#[must_use]
#[derive(Debug, Default)]
pub struct ConnectorChanges {
    publish: bool,
    relayout: bool,
    plugged: Vec<Output>,
}

impl ConnectorChanges {
    /// A monitor parked out of the layout.
    pub fn parked(&mut self) {
        self.publish = true;
    }

    /// A monitor gone from its connector.
    pub fn unplugged(&mut self) {
        self.publish = true;
        self.relayout = true;
    }

    /// A monitor that joins the layout.
    pub fn plugged(&mut self, output: Output) {
        self.relayout = true;
        self.plugged.push(output);
    }
}

impl State {
    /// One layout pass for a scan's `changes`: the connected set's saved layout, else each
    /// plugged monitor placed from `[[outputs]]`. A scan never leaves a connected computer without
    /// a monitor in the layout: monitors that were off come on when it takes the last one shown.
    pub fn connectors_changed(&mut self, changes: ConnectorChanges) {
        if changes.publish {
            crate::outputmgmt::publish(self);
        }
        if !changes.relayout {
            return;
        }
        if !self.monitors_changed() {
            for output in &changes.plugged {
                self.set_in_layout(output, true);
            }
            // The unplug laid out while the set it left still counted as arranged.
            if changes.plugged.is_empty() {
                self.update_layout();
            }
        }
        self.light_a_monitor();
    }

    /// `output`'s display is free for the enable queued on it, and a layout that waited for it is
    /// saved. When the device refuses it and no monitor is on, another comes on, which is no layout
    /// anybody picked.
    pub(crate) fn reenable(&mut self, output: &Output) {
        self.set_in_layout(output, true);
        let on = self.scene.outputs().contains(output);
        self.light_a_monitor();
        if on && std::mem::take(&mut self.saved_layouts.unsaved) {
            self.save_layout();
        }
    }

    /// With no monitor in the layout or on its way there, put in the built-in panel, else every
    /// monitor, one the saved layout holds off too.
    fn light_a_monitor(&mut self) {
        let heads = crate::backend::heads(self);
        // A queued enable the layout in force holds off is dropped when its turn comes.
        let coming = |s: &State| {
            heads.iter().any(|h| {
                let held_off = s.saved_layout_of(&h.output).is_some_and(|m| !m.enabled);
                s.scene.outputs().contains(&h.output)
                    || (crate::backend::enable_queued(s, &h.output) && !held_off)
            })
        };
        if heads.is_empty() || coming(self) {
            return;
        }
        log::info!("monitors: none shows the desktop, turning on one that was off");
        // Nobody picked what comes on here.
        self.saved_layouts.unsaved = false;
        crate::power::follow_lid(self);
        if !coming(self) {
            for h in &heads {
                self.saved_layouts.asked_on(&h.output.name());
                self.set_in_layout(&h.output, true);
            }
        }
    }

    /// When the connected set changed and has a saved layout, run it on every monitor and lay
    /// out; a mode the busy display refuses is tried again once it is idle. False otherwise: the
    /// caller places a new monitor from `[[outputs]]`.
    pub fn monitors_changed(&mut self) -> bool {
        let heads = crate::backend::heads(self);
        let ids = ids_of(&heads);
        let set = connected_set(&heads, &ids);
        if set == self.saved_layouts.set {
            return false;
        }
        self.saved_layouts.set = set;
        self.saved_layouts.unsaved = false;
        let seen = (self.saved_layouts.seen)
            .get_or_insert_with(|| displays::outputs_fingerprint(&self.config.outputs))
            .clone();
        let text = crate::startread::file_within(self.saved_layouts.path.clone());
        self.saved_layouts.owed = text.is_none();
        let answered = text.is_some();
        let layouts = Layouts::parse(&text.unwrap_or_default());
        let connectors: Vec<String> = heads.iter().map(|h| h.output.name()).collect();
        let found = layouts.find(&ids, &seen);
        let seed = (found.is_none() && answered).then(|| self.first_layout(&heads, &ids)).flatten();
        if let Some(layout) = &seed {
            log::info!("monitors {connectors:?}: the login screen's layout, for a first start");
            self.save_seed(layout.clone(), seen.clone());
        }
        let active = (found.or(seed.as_ref())).map(|l| by_connector(&connectors, &ids, l));
        self.saved_layouts.active = active.clone();
        self.saved_layouts.loose = active.is_none();
        self.saved_layouts.primary =
            (active.iter().flatten()).find(|(_, m)| m.primary).map(|(c, _)| c.clone());
        let Some(active) = active else {
            log::info!("monitors {connectors:?}: no saved layout");
            return false;
        };
        log::info!("monitors {connectors:?}: their saved layout");
        #[cfg(test)]
        self.test_layouts.push(self.saved_layouts.set.clone());
        for head in &heads {
            let name = head.output.name();
            let Some((_, m)) = active.iter().find(|(c, _)| *c == name) else {
                continue;
            };
            let req = head_request(m, &head.modes, head.current, head.enabled);
            if !req.enabled {
                crate::power::lid_forgets(self, &name);
            }
            let applied = self.try_head(&head.output, &req);
            if applied == Enable::Driven {
                continue;
            }
            match req.mode.filter(|_| head.enabled && req.enabled) {
                // A head lit just before this runs its first modeset still: busy until it lands.
                Some(i) => crate::backend::retry_mode(self, &head.output, i),
                None if applied == Enable::Queued => {
                    log::debug!("output {name}: the saved layout waits for its display");
                }
                None => log::warn!("output {name}: the saved layout was refused"),
            }
        }
        for head in &heads {
            let on = self.saved_layouts.get(&head.output.name()).is_some_and(|m| m.enabled);
            if on && !self.scene.outputs().contains(&head.output) {
                self.set_in_layout(&head.output, true);
            }
        }
        self.update_layout();
        crate::autorotate::outputs_changed(self);
        true
    }

    /// The login screen's layout for `heads`, while this session may take it (`may_seed`): no
    /// `displays.toml` at all, no `[[outputs]]`, and a session's own state (not the login
    /// screen's).
    fn first_layout(&mut self, heads: &[HeadState], ids: &[String]) -> Option<Layout> {
        if !self.saved_layouts.may_seed
            || !self.config.outputs.is_empty()
            || self.host == crate::compositor::Host::Greeter
        {
            return None;
        }
        if !crate::startread::absent_within(self.saved_layouts.path.clone()) {
            self.saved_layouts.may_seed = false;
            return None;
        }
        let path = &self.saved_layouts.first;
        let text = read_capped(path)?;
        let Some(first) = firstlayout::parse(&text) else {
            log::warn!("{}: not a layout; left out", path.display());
            return None;
        };
        let connected: Vec<_> = (heads.iter().zip(ids))
            .map(|(h, id)| {
                let turn = config_transform(panel_turn(&h.output));
                (h.output.name(), id.clone(), h.modes.clone(), turn)
            })
            .collect();
        seeded(&first, &connected)
    }

    /// Writes `layout` as the connected set's first saved one.
    fn save_seed(&mut self, layout: Layout, seen: String) {
        self.saved_layouts.may_seed = false;
        let path = self.saved_layouts.path.clone();
        crate::state::run_in_order(move || {
            let saved = repriseconf::edit_or_reset(&path, |old| {
                let mut l = Layouts::parse(old);
                l.put(layout, &seen, &seen);
                Ok::<_, std::convert::Infallible>(l.render())
            });
            if let Err(e) = saved {
                log::warn!("{}: {e}", path.display());
            }
        });
    }

    /// The state folder answered: the connected set's saved layout, skipped while it did not,
    /// runs now. A display change on trial is left alone: its end saves a layout, which settles
    /// the owed one.
    pub fn layouts_landed(&mut self) {
        if self.outputs_mgmt.trial.on_trial() {
            return;
        }
        if std::mem::take(&mut self.saved_layouts.owed) {
            self.saved_layouts.set.clear();
            // The primary the owed layout names is no new pick.
            if let Some(view) = self.desktop.as_mut() {
                view.laid_under = None;
            }
            self.monitors_changed();
        }
    }

    /// Each of `heads`' home for the display switcher (`projection::homes`): its place in the
    /// connected set's saved side-by-side arrangement, else its `[[outputs]]` entry.
    pub fn display_homes(&self, heads: &[HeadState]) -> Vec<Home> {
        let ids = ids_of(heads);
        let connectors: Vec<String> = heads.iter().map(|h| h.output.name()).collect();
        let seen = (self.saved_layouts.seen.clone())
            .unwrap_or_else(|| displays::outputs_fingerprint(&self.config.outputs));
        let text = crate::startread::file_within(self.saved_layouts.path.clone());
        let layouts = Layouts::parse(&text.unwrap_or_default());
        let extended = (layouts.find(&ids, &seen)).and_then(Layout::extended).unwrap_or_default();
        projection::homes(extended, &ids, &connectors, &self.config.outputs)
    }

    /// The saved layout's settings for `output`, when one is in force.
    pub fn saved_layout_of(&self, output: &Output) -> Option<&MonitorLayout> {
        self.saved_layouts.get(&output.name())
    }

    pub fn saved_primary(&self) -> Option<&str> {
        self.saved_layouts.primary()
    }

    /// The connector of the computer's primary output, in the layout or not: the saved layout's,
    /// else the one `[[outputs]]` names, else the first that stood as one.
    pub(crate) fn primary_name(&self) -> Option<&str> {
        (self.saved_primary())
            .or_else(|| primary_output(&self.config.outputs, &self.saved_layouts.set))
            .or(self.saved_layouts.stood_first.as_deref())
    }

    /// The outputs are placed: notes the primary while nothing names one (`primary_name`).
    pub(crate) fn note_primary(&mut self) {
        if self.primary_name().is_none() {
            self.saved_layouts.stood_first = self.console_primary().map(|o| o.name());
        }
    }

    /// The connected set as last looked up: monitor ids with their connectors.
    pub(crate) fn connected_monitors(&self) -> &[(String, String)] {
        &self.saved_layouts.set
    }

    /// `[[outputs]]` changed and was applied: it decides until the arrangement it leaves is saved
    /// for the connected monitors, once the reload has laid out. The saved primary stays unless
    /// the reload `moved_primary`.
    pub fn outputs_reloaded(&mut self, moved_primary: bool) {
        self.saved_layouts.active = None;
        if moved_primary {
            self.saved_layouts.primary = None;
        }
        self.saved_layouts.refused.clear();
        self.handle.insert_idle(|state| state.save_layout());
    }

    /// As `outputs_reloaded`, but the mode `[[outputs]]` pins for `connectors` was refused. The
    /// connected set's layout is dropped instead of saved, so the next start tries the pin; the
    /// other sets' layouts move to the new `[[outputs]]` as a save would move them. On trial the
    /// drop waits for the trial's end, in place of its save (`save_layout_after_trial`).
    pub fn outputs_refused(&mut self, connectors: Vec<String>, moved_primary: bool) {
        self.saved_layouts.active = None;
        if moved_primary {
            self.saved_layouts.primary = None;
        }
        self.saved_layouts.refused = connectors;
        if self.outputs_mgmt.trial.on_trial() {
            log::info!("monitors: a display change is on trial, the refused pin is written after");
            return;
        }
        self.drop_set_layout();
    }

    /// What a trial's end saves: the connected set's layout, or, while an `[[outputs]]` pin
    /// stays `refused` from before the end, the drop `outputs_refused` held back.
    pub(crate) fn save_layout_after_trial(&mut self, refused: bool) {
        if refused {
            self.drop_set_layout();
        } else {
            self.save_layout();
        }
    }

    /// Whether an `[[outputs]]` pin is refused now.
    pub(crate) fn pin_refused(&self) -> bool {
        !self.saved_layouts.refused.is_empty()
    }

    fn drop_set_layout(&mut self) {
        self.saved_layouts.owed = false;
        self.saved_layouts.may_seed = false;
        let mut set = ids_of(&crate::backend::heads(self));
        set.sort();
        let now = displays::outputs_fingerprint(&self.config.outputs);
        let expected =
            (self.saved_layouts.seen.replace(now.clone())).unwrap_or_else(|| now.clone());
        let path = self.saved_layouts.path.clone();
        crate::state::run_in_order(move || {
            let saved = repriseconf::edit_or_reset(&path, |old| {
                let mut l = Layouts::parse(old);
                l.saved_under(&expected, &now);
                l.list.retain(|layout| !layout.monitors.iter().map(|(id, _)| id).eq(set.iter()));
                Ok::<_, std::convert::Infallible>(l.render())
            });
            if let Err(e) = saved {
                log::warn!("{}: {e}", path.display());
            }
        });
    }

    /// Whether the last `[[outputs]]` change had `connector`'s mode refused; the next one tries
    /// it again.
    pub fn mode_refused(&self, connector: &str) -> bool {
        self.saved_layouts.refused.iter().any(|c| c == connector)
    }

    /// Output management or a saved layout set `connector`'s mode: no longer retried as refused.
    pub fn mode_set(&mut self, connector: &str) {
        self.saved_layouts.refused.retain(|c| c != connector);
    }

    /// Make shown output `name` the primary one and save it in the connected set's layout:
    /// Settings' "Use as the primary display". False when no output shown has that name.
    pub fn set_primary(&mut self, name: &str) -> bool {
        let shown = (self.scene.outputs().iter())
            .filter(|o| !crate::virtualout::is_remote(o))
            .any(|o| o.name() == name);
        if !shown {
            return false;
        }
        self.saved_layouts.primary = Some(name.to_string());
        self.save_layout();
        self.update_layout();
        true
    }

    /// Save what the connected monitors run as their set's layout. Nothing while a display change
    /// is on trial (`outputtrial`): its end saves what it keeps or puts back. The primary saved
    /// is the connected monitor the saved layout or `[[outputs]]` names, on or off, so the one
    /// standing in while it is off is never saved in its place.
    pub(crate) fn save_layout(&mut self) {
        if self.outputs_mgmt.trial.on_trial() {
            log::info!("monitors: a display change is on trial, no layout saved");
            return;
        }
        let heads = crate::backend::heads(self);
        if !heads.iter().any(|h| h.enabled) {
            self.saved_layouts.unsaved = true;
            return;
        }
        self.saved_layouts.unsaved = false;
        let named = self.primary_name();
        let primary = (heads.iter())
            .map(|h| &h.output)
            .find(|o| named == Some(o.name().as_str()))
            .cloned()
            .or_else(|| self.console_primary());
        let ids = ids_of(&heads);
        let on_screen: Vec<Output> = (self.scene.outputs().iter())
            .filter(|o| !crate::virtualout::is_remote(o))
            .cloned()
            .collect();
        let mut places = crate::output::chosen_places(&on_screen);
        // The gap that the closed lid leaves is not what anybody arranged.
        let lid_open = self.places_with_lid_open();
        if !lid_open.is_empty() {
            places = lid_open.into_iter().map(|(o, at)| (o.name(), at)).collect();
        }
        let monitors: Vec<(String, MonitorLayout)> = (heads.iter().zip(&ids))
            .map(|(h, id)| {
                let o = &h.output;
                let name = o.name();
                // A panel the closed lid holds out comes back when it opens: saved on.
                let lid_held = !h.enabled && crate::power::lid_took(self, &name);
                let on = h.enabled || lid_held;
                // An output off keeps the mode and the place saved for it: it comes back in them.
                let mode = (h.current.and_then(|i| h.modes.get(i)))
                    .filter(|_| on)
                    .map(|m| repriseconf::config::OutputMode {
                        width: m.width,
                        height: m.height,
                        refresh_mhz: Some(m.refresh_mhz),
                    })
                    .or_else(|| self.saved_layouts.get(&name).and_then(|m| m.mode));
                let at = o.current_location();
                let position = if on {
                    (places.iter()).find(|(n, _)| *n == name).map_or((at.x, at.y), |(_, p)| *p)
                } else {
                    self.saved_layouts.get(&name).map_or((0, 0), |m| m.position)
                };
                let m = MonitorLayout {
                    enabled: on,
                    mode,
                    position,
                    scale: o.current_scale().fractional_scale() as f32,
                    transform: config_transform(crate::output::chosen_transform(o)),
                    primary: primary.as_ref() == Some(o),
                };
                (id.clone(), m)
            })
            .collect();
        let layout = Layout::new(monitors);
        let connectors: Vec<String> = heads.iter().map(|h| h.output.name()).collect();
        self.saved_layouts.primary =
            (heads.iter()).find(|h| primary.as_ref() == Some(&h.output)).map(|h| h.output.name());
        let expected = (self.saved_layouts.seen.take())
            .unwrap_or_else(|| displays::outputs_fingerprint(&self.config.outputs));
        let now = displays::outputs_fingerprint(&self.config.outputs);
        self.saved_layouts.seen = Some(now.clone());
        self.saved_layouts.active = Some(by_connector(&connectors, &ids, &layout));
        self.saved_layouts.owed = false;
        self.saved_layouts.may_seed = false;
        self.saved_layouts.set = connected_set(&heads, &ids);
        log::info!("monitors {connectors:?}: layout saved");
        let path = self.saved_layouts.path.clone();
        crate::state::run_in_order(move || {
            let saved = repriseconf::edit_or_reset(&path, |old| {
                let mut l = Layouts::parse(old);
                l.put(layout, &expected, &now);
                Ok::<_, std::convert::Infallible>(l.render())
            });
            if let Err(e) = saved {
                log::warn!("{}: {e}", path.display());
            }
        });
    }
}

/// `path`'s text, when it is there and at most `MAX_FIRST_LAYOUT` bytes.
fn read_capped(path: &std::path::Path) -> Option<String> {
    let read = reprisefs::ops::read_regular(path, MAX_FIRST_LAYOUT)
        .and_then(|bytes| String::from_utf8(bytes).map_err(std::io::Error::other));
    match read {
        Ok(text) => Some(text),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("{}: {e}", path.display());
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::Host;
    use crate::config::{OutputMode, Transform as T};
    use smithay::backend::input::{Switch, SwitchState};
    use smithay::utils::Transform;

    fn mode(width: i32, height: i32, refresh_mhz: i32, preferred: bool) -> ModeInfo {
        ModeInfo { width, height, refresh_mhz, preferred }
    }

    fn modes() -> Vec<ModeInfo> {
        vec![
            mode(2560, 1440, 59_951, true),
            mode(2560, 1440, 143_912, false),
            mode(1920, 1080, 60_000, false),
        ]
    }

    fn saved(m: &str, x: i32) -> MonitorLayout {
        MonitorLayout {
            enabled: true,
            mode: Some(OutputMode::parse(m).unwrap()),
            position: (x, 0),
            scale: 1.25,
            transform: T::Rotate90,
            primary: false,
        }
    }

    #[test]
    fn a_saved_monitor_asks_its_mode_place_scale_and_turn() {
        let r = head_request(&saved("2560x1440@143.912", 1920), &modes(), Some(0), true);
        assert_eq!(
            r,
            HeadRequest {
                mode: Some(1),
                transform: Transform::_90,
                ..crate::harness::head_at((1920, 0), 1.25)
            }
        );
        for (what, mode, scale, current, driven, asked) in [
            ("in the saved mode", "2560x1440@59.951", 3.0, 0, true, (None, 3.0)),
            ("parked", "2560x1440@59.951", 3.0, 0, false, (Some(0), 3.0)),
            ("a mode it lacks", "3840x2160@60", 1.5, 2, true, (Some(0), 1.5)),
            ("a mode it lacks, too small", "3840x2160@60", 3.0, 2, true, (Some(0), 1.0)),
        ] {
            let m = MonitorLayout { scale, ..saved(mode, 0) };
            let r = head_request(&m, &modes(), Some(current), driven);
            assert_eq!((r.mode, r.scale), asked, "{what}");
        }
        let off = MonitorLayout { enabled: false, mode: None, ..saved("1920x1080", 0) };
        assert!(!head_request(&off, &modes(), Some(0), true).enabled);
    }

    #[test]
    fn the_saved_layout_maps_to_the_connectors_the_monitors_are_on_now() {
        let layout = Layout::new(vec![
            ("Dell|U2720Q|A".into(), saved("1920x1080", 0)),
            ("BOE|0x0BCA|".into(), saved("1920x1080", 1920)),
        ]);
        let got = by_connector(
            &["eDP-1".into(), "DP-7".into()],
            &["BOE|0x0BCA|".into(), "Dell|U2720Q|A".into()],
            &layout,
        );
        let at: Vec<(&str, (i32, i32))> =
            got.iter().map(|(c, m)| (c.as_str(), m.position)).collect();
        assert_eq!(at, [("eDP-1", (1920, 0)), ("DP-7", (0, 0))]);
    }

    /// A harness with head DP-9 running 1280x800 that also lists 1920x1080.
    fn one_head() -> (crate::harness::Harness, Output) {
        let mut h = crate::harness::Harness::new();
        let out = h.head("DP-9", 1280, 800);
        out.add_mode(smithay::output::Mode { size: (1920, 1080).into(), refresh: 60_000 });
        assert!(!h.state.monitors_changed(), "nothing saved yet");
        (h, out)
    }

    /// Reload `[[outputs]]` pinning DP-9 to 1920x1080, which is refused (the harness has no
    /// device to set it on).
    fn refuse(h: &mut crate::harness::Harness) {
        let old = h.state.config.clone();
        h.state.config.outputs.push(crate::config::OutputConfig {
            name: "DP-9".into(),
            scale: Some(1.0),
            mode: Some(OutputMode::parse("1920x1080@60").unwrap()),
            ..Default::default()
        });
        assert!(!h.state.apply_output_config(&old), "the mode is refused");
        h.dispatch();
        crate::state::flush();
    }

    /// [`one_head`] after [`refuse`].
    fn refused() -> (crate::harness::Harness, Output) {
        let (mut h, out) = one_head();
        refuse(&mut h);
        (h, out)
    }

    /// Whether displays.toml holds a layout for `h`'s monitors under its `[[outputs]]`.
    fn saved_under_outputs(h: &crate::harness::Harness) -> bool {
        let ids = ids_of(&crate::backend::heads(&h.state));
        let now = displays::outputs_fingerprint(&h.state.config.outputs);
        let text = std::fs::read_to_string(&h.state.saved_layouts.path).unwrap_or_default();
        Layouts::parse(&text).find(&ids, &now).is_some()
    }

    /// The transform displays.toml holds for `h`'s first monitor.
    fn saved_transform(h: &crate::harness::Harness) -> Option<T> {
        crate::state::flush();
        let ids = ids_of(&crate::backend::heads(&h.state));
        let now = displays::outputs_fingerprint(&h.state.config.outputs);
        let text = std::fs::read_to_string(&h.state.saved_layouts.path).unwrap_or_default();
        let layouts = Layouts::parse(&text);
        Some(layouts.find(&ids, &now)?.monitors.first()?.1.transform)
    }

    #[test]
    fn a_panel_auto_rotation_turned_saves_the_transform_it_had_until_the_lock() {
        let mut h = crate::harness::Harness::new();
        let panel = h.head("eDP-1", 1280, 800);
        h.state.turn_panels(Transform::_90);
        assert_eq!(panel.current_transform(), Transform::_90);
        h.state.save_layout();
        assert_eq!(saved_transform(&h), Some(T::Normal));

        let req = HeadRequest { position: None, ..crate::harness::head_at((0, 0), 1.0) };
        assert!(h.state.apply_head(&panel, &req));
        assert_eq!(
            panel.current_transform(),
            Transform::Normal,
            "asking the chosen transform forgets the turn"
        );
        h.state.turn_panels(Transform::_90);
        let turn = HeadRequest { transform: Transform::_90, ..req };
        assert!(h.state.apply_head(&panel, &turn));
        assert_eq!(
            panel.current_transform(),
            Transform::_90,
            "asking the turn output management publishes keeps it"
        );

        h.state.config.auto_rotate = false;
        crate::autorotate::config_changed(&mut h.state);
        assert_eq!(saved_transform(&h), Some(T::Rotate90));
    }

    #[test]
    fn a_layout_saved_while_the_panel_is_turned_places_its_neighbour_beside_it_upright() {
        let mut h = crate::harness::Harness::new();
        let panel = h.head("eDP-1", 1280, 800);
        let dp = h.head("DP-1", 1920, 1080);
        h.state.turn_panels(Transform::_90);
        crate::output::set_placement(&panel, Some((0, 0).into()));
        crate::output::set_placement(&dp, Some((800, 0).into()));
        h.state.update_layout();
        assert_eq!(dp.current_location(), (800, 0).into());
        h.state.save_layout();
        crate::state::flush();

        let heads = crate::backend::heads(&h.state);
        let ids = ids_of(&heads);
        let connectors: Vec<String> = heads.iter().map(|h| h.output.name()).collect();
        let now = displays::outputs_fingerprint(&h.state.config.outputs);
        let text = std::fs::read_to_string(&h.state.saved_layouts.path).unwrap_or_default();
        let layouts = Layouts::parse(&text);
        let saved = by_connector(&connectors, &ids, layouts.find(&ids, &now).unwrap());
        let at = |name: &str| saved.iter().find(|(c, _)| c == name).unwrap().1.position;
        assert_eq!(at("DP-1"), (1280, 0), "DP-1 sits beside the upright panel");
        let tiles = [("eDP-1", (1280, 800)), ("DP-1", (1920, 1080))].map(|(name, size)| {
            reprisekit::controls::arrange::Tile {
                number: 0,
                name: name.into(),
                pos: at(name),
                size,
            }
        });
        assert!(reprisekit::controls::arrange::whole(&tiles));
        assert_eq!(panel.current_transform(), Transform::_90);
    }

    #[test]
    fn a_layout_skipped_while_the_state_folder_did_not_answer_runs_once_it_lands() {
        let (mut h, out) = one_head();
        h.state.saved_layouts.owed = true;
        let ids = ids_of(&crate::backend::heads(&h.state));
        let start = displays::outputs_fingerprint(&[]);
        let mut layouts = Layouts::parse("");
        layouts.put(Layout::new(vec![(ids[0].clone(), saved("1280x800@60", 0))]), &start, &start);
        std::fs::write(&h.state.saved_layouts.path, layouts.render()).unwrap();
        h.state.layouts_landed();
        assert_eq!(h.state.saved_layout_of(&out).map(|m| m.transform), Some(T::Rotate90));
        assert!(!h.state.saved_layouts.owed);
    }

    #[test]
    fn a_layouts_file_that_does_not_read_owes_its_replay() {
        let (mut h, _) = one_head();
        let dir = crate::harness::scratch_dir("displays-folder");
        h.state.saved_layouts.path = dir;
        h.state.saved_layouts.set.clear();
        assert!(!h.state.monitors_changed());
        assert!(h.state.saved_layouts.owed);
    }

    #[test]
    fn a_replug_after_a_refused_mode_leaves_the_monitors_to_outputs() {
        let (mut h, out) = refused();
        let ids = ids_of(&crate::backend::heads(&h.state));
        let before = displays::outputs_fingerprint(&[]);
        let mut layouts = Layouts::parse("");
        let m = saved("1280x800@60", 500);
        layouts.put(Layout::new(vec![(ids[0].clone(), m)]), &before, &before);
        std::fs::write(&h.state.saved_layouts.path, layouts.render()).unwrap();
        h.state.saved_layouts.set.clear();
        assert!(
            !h.state.monitors_changed(),
            "the layout from before [[outputs]] changed is not taken"
        );
        assert_eq!(h.state.saved_layout_of(&out), None);
    }

    #[test]
    fn a_later_reload_saves_nothing_while_the_pinned_mode_stays_refused() {
        let (mut h, out) = refused();
        assert_eq!(h.state.saved_layout_of(&out), None);
        assert!(!saved_under_outputs(&h), "no layout under the new [[outputs]]");
        let old = h.state.config.clone();
        h.state.config.outputs[0].position = Some((10, 0));
        h.state.apply_output_config(&old);
        h.dispatch();
        crate::state::flush();
        assert_eq!(h.state.saved_layout_of(&out), None);
        assert!(!saved_under_outputs(&h), "no layout under the newest [[outputs]]");
    }

    #[test]
    fn a_reload_that_drops_a_refused_mode_saves_the_layout() {
        let (mut h, out) = refused();
        let old = h.state.config.clone();
        h.state.config.outputs[0].mode = None;
        h.state.apply_output_config(&old);
        h.dispatch();
        crate::state::flush();
        assert!(h.state.saved_layout_of(&out).is_some());
        assert!(saved_under_outputs(&h), "the layout under the newest [[outputs]]");
    }

    #[test]
    fn a_mode_output_management_sets_is_not_replaced_by_the_refused_pin() {
        let (mut h, out) = refused();
        let req = |enabled| HeadRequest {
            enabled,
            mode: Some(0),
            position: None,
            ..crate::harness::head_at((0, 0), 1.0)
        };
        assert!(h.state.apply_head(&out, &req(false)), "turned off");
        h.dispatch();
        assert!(h.state.apply_head(&out, &req(true)), "turned on in 1280x800");
        assert!(!h.state.mode_refused("DP-9"));
    }

    #[test]
    fn a_saved_mode_the_busy_display_refuses_is_set_once_it_is_idle() {
        let mut h = crate::harness::Harness::new();
        let a = h.head("DP-1", 1920, 1080);
        a.add_mode(smithay::output::Mode { size: (2560, 1440).into(), refresh: 60_000 });
        let b = h.head("DP-2", 1920, 1080);
        let ids = ids_of(&crate::backend::heads(&h.state));
        let start = displays::outputs_fingerprint(&[]);
        let mut layouts = Layouts::parse("");
        let flat = |m, x| MonitorLayout { scale: 1.0, transform: T::Normal, ..saved(m, x) };
        let monitors = vec![
            (ids[0].clone(), flat("2560x1440@60", 0)),
            (ids[1].clone(), flat("1920x1080@60", 2560)),
        ];
        layouts.put(Layout::new(monitors), &start, &start);
        std::fs::write(&h.state.saved_layouts.path, layouts.render()).unwrap();
        h.state.test_modes = crate::backend::fake::Modes::Busy;
        h.state.saved_layouts.set.clear();
        assert!(h.state.monitors_changed(), "the saved layout is taken");
        let width = |o: &Output| reprisescene::output_rect(o).size.w;
        assert_eq!(width(&a), 1920, "refused while busy");
        crate::backend::fake::idle(&mut h.state);
        assert_eq!(width(&a), 2560);
        assert_eq!(b.current_location().x, 2560, "no gap between the two");
    }

    #[test]
    fn a_refused_mode_keeps_the_layouts_of_other_monitor_sets() {
        let (mut h, _) = one_head();
        let start = displays::outputs_fingerprint(&[]);
        let dock = displays::monitor_ids(&["DP-9", "DP-5"].map(|connector| Monitor {
            connector,
            make: "Reprise",
            model: "Test",
            serial: "0",
        }));
        let mut layouts = Layouts::parse("");
        let docked = (dock.iter().zip([0, 1280]))
            .map(|(id, x)| (id.clone(), saved("1280x800@60", x)))
            .collect();
        layouts.put(Layout::new(docked), &start, &start);
        std::fs::write(&h.state.saved_layouts.path, layouts.render()).unwrap();
        refuse(&mut h);
        let old = h.state.config.clone();
        h.state.config.outputs[0].mode = None;
        h.state.apply_output_config(&old);
        h.dispatch();
        crate::state::flush();
        assert!(saved_under_outputs(&h), "DP-9 alone saved");
        let dp5 = h.head("DP-5", 1280, 800);
        assert!(h.state.monitors_changed(), "the docked layout is restored");
        assert_eq!(h.state.saved_layout_of(&dp5).map(|m| m.position), Some((1280, 0)));
    }

    /// A monitor whose EDID carries `serial`, parked on connector `name` as a scan's plug
    /// leaves it.
    fn plugged(h: &mut crate::harness::Harness, name: &str, serial: &str) -> Output {
        plugged_panel(h, name, serial, (1920, 1080), (0, 0))
    }

    /// [`plugged`], a monitor `mm` large that prefers `mode`.
    fn plugged_panel(
        h: &mut crate::harness::Harness,
        name: &str,
        serial: &str,
        mode: (i32, i32),
        mm: (i32, i32),
    ) -> Output {
        let o = Output::new(
            name.into(),
            smithay::output::PhysicalProperties {
                size: mm.into(),
                subpixel: smithay::output::Subpixel::Unknown,
                make: "Reprise".into(),
                model: "Test".into(),
                serial_number: serial.into(),
            },
        );
        o.set_preferred(smithay::output::Mode { size: mode.into(), refresh: 60_000 });
        let _global = o.create_global::<State>(&h.state.dh);
        h.state.test_heads.push(o.clone());
        o
    }

    /// A driven monitor whose EDID carries `serial` on connector `name`.
    fn driven(h: &mut crate::harness::Harness, name: &str, serial: &str) -> Output {
        let o = h.monitor(name, serial, 1920, 1080);
        h.state.test_heads.push(o.clone());
        o
    }

    /// A scan's unplug of the driven `o`.
    fn unplug(h: &mut crate::harness::Harness, o: &Output, changes: &mut ConnectorChanges) {
        h.state.leave_layout(o);
        h.state.test_heads.retain(|t| t != o);
        changes.unplugged();
    }

    /// Saves each of `layouts`, a list of (connector, serial, x, scale) monitors.
    fn save_layouts(h: &crate::harness::Harness, layouts: &[&[(&str, &str, i32, f32)]]) {
        let start = displays::outputs_fingerprint(&h.state.config.outputs);
        let mut all = Layouts::parse("");
        for monitors in layouts {
            let named: Vec<Monitor> = (monitors.iter())
                .map(|&(connector, serial, _, _)| Monitor {
                    connector,
                    make: "Reprise",
                    model: "Test",
                    serial,
                })
                .collect();
            let ids = displays::monitor_ids(&named);
            let placed = (ids.into_iter().zip(monitors.iter()))
                .map(|(id, &(_, _, x, scale))| {
                    let m =
                        MonitorLayout { scale, transform: T::Normal, ..saved("1920x1080@60", x) };
                    (id, m)
                })
                .collect();
            all.put(Layout::new(placed), &start, &start);
        }
        std::fs::write(&h.state.saved_layouts.path, all.render()).unwrap();
    }

    fn set_of(h: &crate::harness::Harness) -> Vec<(String, String)> {
        let heads = crate::backend::heads(&h.state);
        connected_set(&heads, &ids_of(&heads))
    }

    /// Where each output is shown, copies left out, in the order they came.
    fn shown(h: &crate::harness::Harness) -> Vec<(String, (i32, i32))> {
        (h.state.own_outputs().iter())
            .map(|o| (o.name(), reprisescene::output_rect(o).loc.into()))
            .collect()
    }

    /// A reload that leaves `outputs` as the file's `[[outputs]]`.
    fn reload_outputs(h: &mut crate::harness::Harness, outputs: &str) {
        let config = crate::config::Config::parse(outputs).unwrap();
        crate::configwatch::reload(&mut h.state, config);
        h.until("the scale warm ends", |s| s.scale_warm.is_none());
        h.dispatch();
        crate::state::flush();
    }

    fn plug_scan(h: &mut crate::harness::Harness, name: &str, serial: &str) -> Output {
        let o = plugged(h, name, serial);
        join_scan(h, &o);
        o
    }

    /// The layout pass of a scan that found `o` plugged in.
    fn join_scan(h: &mut crate::harness::Harness, o: &Output) {
        let mut changes = ConnectorChanges::default();
        changes.plugged(o.clone());
        h.state.connectors_changed(changes);
        h.dispatch();
    }

    const LEFT: &str = "[[outputs]]\nname = \"DP-2\"\nposition = [-1920, 0]\n";

    #[test]
    fn a_screen_the_file_places_below_0_lies_beside_the_ones_shown() {
        let one: &[_] = &[("DP-1", "A", 0, 1.0)];
        let two: &[_] = &[("DP-1", "A", 0, 1.0), ("DP-3", "C", 1920, 1.0)];
        for (what, others, keys, at) in [
            ("left", one, "position = [-1920, 0]", &[(1920, 0)][..]),
            ("above", one, "position = [0, -1080]", &[(0, 1080)]),
            ("turned", one, "position = [-1080, -840]\ntransform = \"90\"", &[(1080, 840)]),
            ("scaled", one, "position = [-960, 0]\nscale = 2\nmode = \"1920x1080\"", &[(960, 0)]),
            ("the third", two, "position = [-1920, 0]", &[(1920, 0), (3840, 0)]),
        ] {
            let text = format!("[[outputs]]\nname = \"DP-2\"\n{keys}\n");
            for plug in [false, true] {
                let what = format!("{what}, {}", if plug { "plugged in" } else { "a reload" });
                let mut h = crate::harness::Harness::with_toml(if plug { &text } else { "" });
                for (name, serial, ..) in others {
                    driven(&mut h, name, serial);
                }
                let right = ("DP-2", "B", 1920 * others.len() as i32, 1.0);
                match plug {
                    true => save_layouts(&h, &[others]),
                    false => {
                        driven(&mut h, "DP-2", "B");
                        save_layouts(&h, &[&[others, &[right]].concat()]);
                    }
                }
                h.state.saved_layouts.set.clear();
                assert!(h.state.monitors_changed(), "{what}: the saved layout is taken");
                match plug {
                    true => drop(plug_scan(&mut h, "DP-2", "B")),
                    false => reload_outputs(&mut h, &text),
                }
                let want: Vec<_> = (others.iter().zip(at))
                    .map(|((name, ..), at)| (name.to_string(), *at))
                    .chain([("DP-2".to_string(), (0, 0))])
                    .collect();
                assert_eq!(shown(&h), want, "{what}");
                h.state.save_layout();
                crate::state::flush();
                h.state.saved_layouts.set.clear();
                assert!(h.state.monitors_changed(), "{what}: the next start");
                assert_eq!(shown(&h), want, "{what}: the next start");
            }
        }
    }

    /// DP-2 left of DP-1, by the file `outputs`, which placed it as it was plugged in.
    fn left_by_the_file(outputs: &str) -> (crate::harness::Harness, Output) {
        let mut h = crate::harness::Harness::with_toml(outputs);
        driven(&mut h, "DP-1", "A");
        save_layouts(&h, &[&[("DP-1", "A", 0, 1.0)]]);
        h.state.saved_layouts.set.clear();
        h.state.monitors_changed();
        let left = plug_scan(&mut h, "DP-2", "B");
        assert_eq!(at_of(&h), [("DP-1", 1920), ("DP-2", 0)].map(|(n, x)| (n.to_string(), x)));
        (h, left)
    }

    /// [`shown`], each one's x.
    fn at_of(h: &crate::harness::Harness) -> Vec<(String, i32)> {
        shown(h).into_iter().map(|(name, at)| (name, at.0)).collect()
    }

    #[test]
    fn a_screen_shown_further_right_for_one_below_0_goes_back_without_it() {
        let right = "[[outputs]]\nname = \"DP-5\"\nposition = [1920, 0]\n";
        let named = |x: [(&str, i32); 2]| x.map(|(n, x)| (n.to_string(), x));
        let (mut h, left) = left_by_the_file(&format!("{LEFT}{right}"));
        // The next start, which never saw DP-1 alone.
        save_layouts(&h, &[]);
        h.state.save_layout();
        crate::state::flush();
        h.state.saved_layouts.set.clear();
        assert!(h.state.monitors_changed());
        unplug_scan(&mut h, &left);
        plug_scan(&mut h, "DP-5", "E");
        assert_eq!(at_of(&h), named([("DP-1", 0), ("DP-5", 1920)]), "another on its other side");

        let (mut h, _) = left_by_the_file(LEFT);
        reload_outputs(&mut h, &LEFT.replace("-1920", "1920"));
        assert_eq!(at_of(&h), named([("DP-1", 0), ("DP-2", 1920)]), "taken to the right");
    }

    #[test]
    fn a_panel_that_a_shut_lid_holds_out_is_saved_at_its_place() {
        let mut h = crate::harness::Harness::new();
        driven(&mut h, "eDP-1", "P");
        let left = driven(&mut h, "DP-2", "B");
        save_layouts(&h, &[&[("eDP-1", "P", 0, 1.0), ("DP-2", "B", -1920, 1.0)]]);
        h.state.saved_layouts.set.clear();
        assert!(h.state.monitors_changed());
        crate::power::switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
        h.dispatch();
        assert_eq!(h.state.scene.outputs(), [left]);
        h.state.save_layout();
        crate::state::flush();
        let places: Vec<_> = on_file(&h).into_iter().map(|(c, m)| (c, m.position.0)).collect();
        assert_eq!(places, [("DP-2", -1920), ("eDP-1", 0)].map(|(n, x)| (n.to_string(), x)));
    }

    #[test]
    fn a_shut_lid_between_two_monitors_leaves_no_gap_and_the_panel_comes_back_between() {
        let lid = |h: &mut crate::harness::Harness, to: SwitchState| {
            crate::power::switch_toggled(&mut h.state, Some(Switch::Lid), to);
            h.dispatch();
        };
        let named = |at: &[(&str, i32)]| at.iter().map(|&(n, x)| (n.to_string(), x)).collect();
        let sorted = |h: &crate::harness::Harness| {
            let mut at = at_of(h);
            at.sort();
            at
        };
        let shown = [(0, 1.0), (1920, 1.0)];
        // Narrower by more than the panel is wide.
        let large = [(0, 4.0), (480, 1.0)];
        // What is asked for DP-1 and DP-2 while the lid is shut, then where the three are.
        for (what, asks, open) in [
            ("nothing", vec![], [0, 3200, 1920]),
            ("what is shown", vec![shown], [0, 3200, 1920]),
            ("the left one at 400%", vec![large], [0, 1760, 480]),
            ("400%, then put back", vec![large, shown], [0, 3200, 1920]),
            ("the two swapped", vec![[(1920, 1.0), (0, 1.0)]], [1920, 0, -1280]),
            ("one over the other", vec![[(0, 1.0), (0, 1.0)]], [0, 0, 1920]),
        ] {
            for arranged in [false, true] {
                let what = format!("{what}, arranged {arranged}");
                let mut h = crate::harness::Harness::new();
                driven(&mut h, "DP-1", "A");
                let panel = h.monitor("eDP-1", "P", 1280, 800);
                h.state.test_heads.push(panel);
                driven(&mut h, "DP-2", "B");
                let three = [("DP-1", "A", 0, 1.0), ("eDP-1", "P", 1920, 1.0)];
                let three = [three.as_slice(), &[("DP-2", "B", 3200, 1.0)]].concat();
                let all: &[&[_]] = &[&three];
                save_layouts(&h, if arranged { all } else { &[] });
                h.state.saved_layouts.set.clear();
                assert_eq!(h.state.monitors_changed(), arranged);
                h.state.update_layout();

                lid(&mut h, SwitchState::On);
                let two: Vec<(String, i32)> = named(&[("DP-1", 0), ("DP-2", 1920)]);
                assert_eq!(sorted(&h), two, "{what}: shut");
                for ask in &asks {
                    let both = ["DP-1", "DP-2"].into_iter().zip(ask).map(|(name, &(x, scale))| {
                        (name.to_string(), crate::harness::head_at((x, 0), scale))
                    });
                    assert!(crate::outputmgmt::apply(&mut h.state, both.collect()));
                    h.dispatch();
                    let at: Vec<_> = (h.state.scene.outputs().iter())
                        .map(|o| (o.name(), o.current_location().x))
                        .collect();
                    let want: Vec<_> = named(&[("DP-1", ask[0].0), ("DP-2", ask[1].0)]);
                    assert_eq!(at, want, "{what}: as asked");
                    // Settings writes what it applied.
                    let entry = |(name, (x, scale)): (&str, &(i32, f64))| {
                        format!(
                            "[[outputs]]\nname = \"{name}\"\nposition = [{x}, 0]\nscale = {scale}\n"
                        )
                    };
                    let file: String = ["DP-1", "DP-2"].into_iter().zip(ask).map(entry).collect();
                    reload_outputs(&mut h, &file);
                }
                h.state.save_layout();
                crate::state::flush();
                let [left, right, panel] = open;
                let mut want: Vec<_> = named(&[("DP-1", left), ("DP-2", right), ("eDP-1", panel)]);
                let file: Vec<_> =
                    on_file(&h).into_iter().map(|(c, m)| (c, m.position.0)).collect();
                assert_eq!(file, want, "{what}: saved");
                lid(&mut h, SwitchState::Off);
                if left == right {
                    // A copy is not among the screens that `shown` lists.
                    want.remove(1);
                }
                // Shown further right while one is below 0.
                want.iter_mut().for_each(|(_, x)| *x -= panel.min(0));
                assert_eq!(sorted(&h), want, "{what}: open");
            }
        }
    }

    #[test]
    fn a_laptop_keeps_its_side_of_the_monitors_changed_with_the_lid_shut() {
        let at = |name: &str, at, scale| (name.to_string(), crate::harness::head_at(at, scale));
        let off = |name: &str| {
            let req = crate::harness::head_at((0, 0), 1.0);
            (name.to_string(), HeadRequest { enabled: false, ..req })
        };
        let over = vec![at("DP-1", (0, 0), 1.0), at("eDP-1", (100, 1080), 1.0)];
        let last =
            vec![at("DP-1", (0, 0), 2.0), at("DP-2", (960, 0), 4.0), at("eDP-1", (1440, 0), 1.0)];
        let upper =
            vec![at("DP-1", (0, 0), 2.0), at("DP-2", (0, 540), 2.0), at("eDP-1", (960, 0), 4.0)];
        for (what, names, arranged, asked, want) in [
            (
                "under one made smaller",
                vec!["DP-1", "eDP-1"],
                over,
                vec![at("DP-1", (0, 0), 2.0)],
                vec![("DP-1", (0, 0)), ("eDP-1", (100, 540))],
            ),
            (
                "left of one, as nobody arranged them",
                vec!["eDP-1", "DP-1"],
                vec![],
                vec![at("DP-1", (0, 0), 2.0)],
                vec![("DP-1", (1920, 0)), ("eDP-1", (0, 0))],
            ),
            (
                "between two, the left one turned off",
                vec!["DP-1", "eDP-1", "DP-2"],
                vec![],
                vec![at("DP-2", (1920, 0), 1.0), off("DP-1")],
                vec![("DP-2", (1920, 0)), ("eDP-1", (0, 0))],
            ),
            (
                "left of two that are swapped",
                vec!["eDP-1", "DP-1", "DP-2"],
                vec![],
                vec![at("DP-1", (1920, 0), 1.0), at("DP-2", (0, 0), 1.0)],
                vec![("DP-1", (3840, 0)), ("DP-2", (1920, 0)), ("eDP-1", (0, 0))],
            ),
            (
                "right of two, the left one larger by more than the other is wide",
                vec!["DP-1", "DP-2", "eDP-1"],
                last,
                vec![at("DP-1", (0, 0), 1.0), at("DP-2", (1920, 0), 4.0)],
                vec![("DP-1", (0, 0)), ("DP-2", (1920, 0)), ("eDP-1", (2400, 0))],
            ),
            (
                "beside the upper of two, the lower one made larger",
                vec!["DP-1", "DP-2", "eDP-1"],
                upper,
                vec![at("DP-1", (0, 0), 2.0), at("DP-2", (0, 540), 1.0)],
                vec![("DP-1", (0, 0)), ("DP-2", (0, 540)), ("eDP-1", (960, 0))],
            ),
            (
                "left of two, one made smaller by a tool that moves nothing",
                vec!["eDP-1", "DP-1", "DP-2"],
                vec![],
                vec![at("DP-1", (0, 0), 2.0), at("DP-2", (1920, 0), 1.0)],
                vec![("DP-1", (1920, 0)), ("DP-2", (2880, 0)), ("eDP-1", (0, 0))],
            ),
        ] {
            let mut h = crate::harness::Harness::new();
            for name in names {
                driven(&mut h, name, name);
            }
            assert!(crate::outputmgmt::apply(&mut h.state, arranged), "{what}");
            h.dispatch();
            crate::power::switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
            h.dispatch();
            assert!(crate::outputmgmt::apply(&mut h.state, asked), "{what}");
            h.dispatch();
            crate::power::switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::Off);
            h.dispatch();
            let mut shown = shown(&h);
            shown.sort();
            let shown: Vec<_> = shown.iter().map(|(n, at)| (n.as_str(), *at)).collect();
            assert_eq!(shown, want, "{what}");
        }
    }

    #[test]
    fn an_edited_place_puts_a_screen_that_a_tool_moved_at_its_own_again() {
        let first = "[[outputs]]\nname = \"DP-1\"\nposition = [0, 0]\n";
        let (mut h, _) = left_by_the_file(&format!("{first}{LEFT}"));
        // A tool has them swap sides before the file is edited.
        let swap = [("DP-1", (-1920, 0)), ("DP-2", (0, 0))]
            .map(|(name, at)| (name.to_string(), crate::harness::head_at(at, 1.0)));
        assert!(crate::outputmgmt::apply(&mut h.state, swap.to_vec()));
        let want = [("DP-1", 0), ("DP-2", 1920)].map(|(n, x)| (n.to_string(), x));
        assert_eq!(at_of(&h), want);
        reload_outputs(&mut h, &format!("{first}{}", LEFT.replace("-1920", "1920")));
        assert_eq!(at_of(&h), want);
    }

    #[test]
    fn a_dense_screen_starts_at_200_percent_while_nothing_sets_its_scale() {
        let scale = |o: &Output| o.current_scale().fractional_scale();
        let dense = |h: &mut crate::harness::Harness| {
            let o = plugged_panel(h, "eDP-1", "A", (2880, 1800), (302, 189));
            h.state.set_in_layout(&o, true);
            o
        };
        let entry = |scale: &str| {
            let text = format!("[[outputs]]\nname = \"eDP-1\"\n{scale}");
            crate::config::Config::parse(&text).unwrap()
        };
        for host in [Host::Session, Host::Greeter] {
            let config = crate::config::Config::default();
            let mut h = crate::harness::Harness::with_host(config, host);
            assert_eq!(scale(&dense(&mut h)), 2.0);
        }
        let mut h = crate::harness::Harness::with_config(entry("wallpaper = \"/a.png\"\n"));
        assert_eq!(scale(&dense(&mut h)), 2.0, "an entry with only a picture");
        let mut h = crate::harness::Harness::with_config(entry("scale = 1\n"));
        assert_eq!(scale(&dense(&mut h)), 1.0, "100% set in the config");

        let mut h = crate::harness::Harness::new();
        let o = dense(&mut h);
        save_layouts(&h, &[&[("eDP-1", "A", 0, 1.0)]]);
        h.state.saved_layouts.set.clear();
        h.state.monitors_changed();
        assert_eq!(scale(&o), 1.0, "a saved 100%");
    }

    #[test]
    fn an_entrys_scale_that_does_not_fit_the_monitor_at_its_connector_is_left_out() {
        for (keys, mode, starts_at) in [
            ("mode = \"3840x2160@60\"\nscale = 2", (3840, 2160), 2.0),
            ("mode = \"3840x2160@60\"\nscale = 2", (1920, 1080), 1.0),
            ("mode = \"1920x1080@60\"\nscale = 2", (1920, 1080), 2.0),
            ("scale = 2", (3840, 2160), 2.0),
            ("scale = 2", (1920, 1080), 1.0),
        ] {
            let text = format!("[[outputs]]\nname = \"DP-1\"\n{keys}\n");
            let mut h = crate::harness::Harness::with_toml(&text);
            let o = plugged_panel(&mut h, "DP-1", "A", mode, (0, 0));
            h.state.set_in_layout(&o, true);
            assert_eq!(o.current_scale().fractional_scale(), starts_at, "{keys} on {mode:?}");

            for (what, before, scale) in [
                ("an edit", String::new(), 1.0),
                ("its mode is added", text.replace("mode = ", "# "), 1.0),
                ("as Settings applied it", String::new(), 2.0),
            ] {
                if before == text {
                    continue;
                }
                let mut h = crate::harness::Harness::with_toml(&before);
                let o = plugged_panel(&mut h, "DP-1", "A", mode, (0, 0));
                h.state.set_in_layout(&o, true);
                let ran = crate::harness::head_at((0, 0), scale);
                assert!(h.state.apply_head(&o, &ran));
                reload_outputs(&mut h, &text);
                let now = o.current_scale().fractional_scale();
                assert_eq!(now, starts_at.max(scale), "{keys} on {mode:?}, {what}");
            }
        }
    }

    #[test]
    fn a_panel_mounted_turned_stands_upright_while_nothing_names_a_transform() {
        for (keys, turn) in [
            ("scale = 1", Transform::_270),
            ("transform = \"normal\"", Transform::Normal),
            ("transform = \"90\"", Transform::_90),
        ] {
            let text = format!("[[outputs]]\nname = \"eDP-1\"\n{keys}\n");
            let config = crate::config::Config::parse(&text).unwrap();
            for host in [Host::Session, Host::Greeter] {
                let mut h = crate::harness::Harness::with_host(config.clone(), host);
                let o = plugged_panel(&mut h, "eDP-1", "A", (800, 1280), (100, 160));
                crate::output::set_panel_turn(&o, Transform::_270);
                h.state.set_in_layout(&o, true);
                assert_eq!(o.current_transform(), turn, "{keys}");
                let old = std::mem::take(&mut h.state.config);
                h.state.apply_output_config(&old);
                assert_eq!(o.current_transform(), Transform::_270, "{keys} taken out again");
            }
        }
    }

    #[test]
    fn screens_placed_without_a_scale_stay_side_by_side_at_100_percent() {
        let mut h = crate::harness::Harness::with_toml(
            "[[outputs]]\nname = \"eDP-1\"\nposition = [0, 0]\n\n\
                    [[outputs]]\nname = \"HDMI-A-1\"\nposition = [2880, 0]\n",
        );
        let panel = plugged_panel(&mut h, "eDP-1", "A", (2880, 1800), (302, 189));
        let monitor = plugged(&mut h, "HDMI-A-1", "B");
        h.state.set_in_layout(&panel, true);
        h.state.set_in_layout(&monitor, true);
        let rect = |o: &Output| reprisescene::output_rect(o);
        assert_eq!(rect(&panel).size.w, rect(&monitor).loc.x);
    }

    #[test]
    fn a_reload_that_writes_what_a_dense_screen_runs_leaves_it_at_200_percent() {
        let mut h = crate::harness::Harness::new();
        let o = plugged_panel(&mut h, "eDP-1", "A", (2880, 1800), (302, 189));
        h.state.set_in_layout(&o, true);
        for (keys, scale) in [
            ("wallpaper = \"/a.png\"", 2.0),
            ("position = [0, 0]\nscale = 2", 2.0),
            ("position = [0, 0]\nscale = 1", 1.0),
        ] {
            let text = format!("[[outputs]]\nname = \"eDP-1\"\n{keys}\n");
            let config = crate::config::Config::parse(&text).unwrap();
            let old = std::mem::replace(&mut h.state.config, config);
            h.state.apply_output_config(&old);
            assert_eq!(o.current_scale().fractional_scale(), scale, "{keys}");
        }
    }

    #[test]
    fn another_monitor_on_a_connector_takes_its_own_saved_layout_in_one_pass() {
        let mut h = crate::harness::Harness::new();
        let a = driven(&mut h, "DP-1", "A");
        save_layouts(&h, &[&[("DP-1", "A", 0, 1.0)], &[("DP-1", "B", 0, 1.5)]]);
        h.state.saved_layouts.set.clear();
        assert!(h.state.monitors_changed(), "A's layout is taken");
        h.state.test_layouts.clear();
        let mut changes = ConnectorChanges::default();
        unplug(&mut h, &a, &mut changes);
        let b = plugged(&mut h, "DP-1", "B");
        changes.plugged(b.clone());
        h.state.connectors_changed(changes);
        assert_eq!(h.state.test_layouts, [set_of(&h)], "one layout, B's");
        let names: Vec<String> =
            (crate::backend::heads(&h.state).iter()).map(|h| h.output.name()).collect();
        assert_eq!(names, ["DP-1"]);
        assert!(h.state.scene.outputs().contains(&b));
        assert!(!h.state.scene.outputs().contains(&a));
        assert_eq!(b.current_scale().fractional_scale(), 1.5, "B's saved scale");
        assert!(h.state.test_mode_retries.is_empty());
    }

    #[test]
    fn monitors_that_swap_connectors_in_one_scan_keep_their_saved_places() {
        let mut h = crate::harness::Harness::new();
        let a = driven(&mut h, "DP-1", "A");
        let b = driven(&mut h, "DP-2", "B");
        save_layouts(&h, &[&[("DP-1", "A", 0, 1.0), ("DP-2", "B", 1920, 1.0)]]);
        h.state.saved_layouts.set.clear();
        assert!(h.state.monitors_changed(), "the layout is taken");
        assert_eq!(b.current_location().x, 1920);
        h.state.test_layouts.clear();
        let mut changes = ConnectorChanges::default();
        unplug(&mut h, &a, &mut changes);
        unplug(&mut h, &b, &mut changes);
        let b_on_1 = plugged(&mut h, "DP-1", "B");
        let a_on_2 = plugged(&mut h, "DP-2", "A");
        changes.plugged(b_on_1.clone());
        changes.plugged(a_on_2.clone());
        h.state.connectors_changed(changes);
        assert_eq!(h.state.test_layouts, [set_of(&h)], "one layout, the final set's");
        assert_eq!(a_on_2.current_location().x, 0, "A stays left on DP-2");
        assert_eq!(b_on_1.current_location().x, 1920, "B stays right on DP-1");
        assert!(h.state.test_mode_retries.is_empty());
    }

    /// The desktop shown on `only` alone, which is head `k`.
    fn show_only(h: &mut crate::harness::Harness, k: usize, only: &Output) {
        h.state.project(repriseconf::projection::Projection::Only(k));
        h.dispatch();
        crate::state::flush();
        assert_eq!(h.state.scene.outputs(), std::slice::from_ref(only));
    }

    /// A scan that finds `o` unplugged, with its layout pass.
    fn unplug_scan(h: &mut crate::harness::Harness, o: &Output) {
        let mut changes = ConnectorChanges::default();
        unplug(h, o, &mut changes);
        h.state.connectors_changed(changes);
        h.dispatch();
    }

    #[test]
    fn a_screen_with_no_saved_layout_comes_back_on_the_side_it_left() {
        let screens = [("DP-1", "A"), ("DP-2", "B"), ("DP-3", "C")];
        for (name, serial) in screens {
            let mut h = crate::harness::Harness::new();
            let outputs = screens.map(|(name, serial)| driven(&mut h, name, serial));
            let places = |h: &crate::harness::Harness| {
                let mut at = at_of(h);
                at.sort();
                at
            };
            let was = places(&h);
            unplug_scan(&mut h, outputs.iter().find(|o| o.name() == name).unwrap());
            assert_eq!(h.state.own_outputs().len(), 2);
            plug_scan(&mut h, name, serial);
            assert_eq!(places(&h), was, "{name}");
        }
    }

    #[test]
    fn another_monitor_takes_the_place_of_the_one_before_and_moves_the_rest() {
        let mut h = crate::harness::Harness::new();
        let mut left = driven(&mut h, "DP-1", "A");
        let right = driven(&mut h, "DP-2", "B");
        crate::output::set_placement(&left, Some((0, 0).into()));
        crate::output::set_placement(&right, Some((1920, 0).into()));
        // Alone, the other one has a layout of its own, at the corner that the left one leaves.
        save_layouts(&h, &[&[("DP-2", "B", 0, 1.0)]]);
        h.state.update_layout();
        for (serial, width, at) in [("C", 1280, (0, 1280)), ("D", 3440, (0, 3440))] {
            unplug_scan(&mut h, &left);
            left = plugged_panel(&mut h, "DP-1", serial, (width, 1080), (0, 0));
            join_scan(&mut h, &left);
            let shown = (left.current_location().x, right.current_location().x);
            assert_eq!(shown, at, "{width} wide");
        }

        let [a, b, c] = [("DP-1", "A"), ("DP-2", "B"), ("DP-3", "C")];
        let at = |(name, serial), x| (name, serial, x, 1.0);
        let row = vec![at(a, 0), at(b, 1920), at(c, 3840)];
        for (what, before, without, width, want) in [
            ("between two", row.clone(), vec![at(a, 0), at(c, 1920)], 1920, vec![0, 1920, 3840]),
            ("a wide one there", row, vec![at(a, 0), at(c, 1920)], 2560, vec![0, 1920, 4480]),
            ("a copy", vec![at(a, 0), at(b, 0)], vec![at(a, 0)], 1920, vec![0, 1920]),
        ] {
            let mut h = crate::harness::Harness::new();
            save_layouts(&h, &[&before, &without]);
            let plugs: Vec<Output> =
                before.iter().map(|&(name, serial, ..)| plug_scan(&mut h, name, serial)).collect();
            unplug_scan(&mut h, &plugs[1]);
            let other = plugged_panel(&mut h, "DP-2", "D", (width, 1080), (0, 0));
            join_scan(&mut h, &other);
            let mut at = at_of(&h);
            at.sort();
            let xs: Vec<i32> = at.into_iter().map(|(_, x)| x).collect();
            assert_eq!(xs, want, "{what}");
        }
    }

    #[test]
    fn monitors_nobody_arranged_together_touch_and_stand_apart_only_when_asked() {
        let at =
            |name: &str, x: i32| format!("[[outputs]]\nname = \"{name}\"\nposition = [{x}, 0]\n");
        let mut h = crate::harness::Harness::new();
        let three = [("DP-1", "A", 0, 1.0), ("DP-2", "B", 1920, 1.0), ("DP-3", "C", 3840, 1.0)];
        save_layouts(&h, &[&three]);
        let [_, middle, _] = three.map(|(n, s, ..)| plug_scan(&mut h, n, s));
        let xs = |h: &crate::harness::Harness| {
            let mut at = at_of(h);
            at.sort();
            at.into_iter().map(|(_, x)| x).collect::<Vec<_>>()
        };
        assert_eq!(xs(&h), [0, 1920, 3840]);
        unplug_scan(&mut h, &middle);
        assert_eq!(xs(&h), [0, 1920], "the one between them went");
        let apart = [("DP-1", 0), ("DP-3", 3000)]
            .map(|(n, x)| (n.to_string(), crate::harness::head_at((x, 0), 1.0)));
        assert!(crate::outputmgmt::apply(&mut h.state, apart.to_vec()));
        assert_eq!(xs(&h), [0, 3000]);

        // DP-1's own layout has it at `alone`, and the file has both, from other arrangements.
        for (alone, first, second, want) in
            [(1440, 1440, 1536, vec![0, 1920]), (0, 1920, 0, vec![1920, 0]), (0, 0, 0, vec![0])]
        {
            let file = [at("DP-1", first), at("DP-2", second)].concat();
            let mut h = crate::harness::Harness::with_toml(&file);
            save_layouts(&h, &[&[("DP-1", "A", alone, 1.0)]]);
            plug_scan(&mut h, "DP-1", "A");
            plug_scan(&mut h, "DP-2", "B");
            assert_eq!(xs(&h), want, "{alone}: {first} and {second}");
        }

        // 2560 at scale 1.5 is 1706.67 wide, which counts as 1707.
        let file = [at("DP-1", 0), "scale = 1.5\n".into(), at("DP-2", 1706)].concat();
        let mut h = crate::harness::Harness::with_toml(&file);
        plug_scan(&mut h, "DP-2", "B");
        let wide = plugged_panel(&mut h, "DP-1", "A", (2560, 1440), (0, 0));
        join_scan(&mut h, &wide);
        assert_eq!(xs(&h), [0, 1707], "one rounded pixel shared");
    }

    #[test]
    fn unplugging_the_only_monitor_on_lights_the_one_that_was_off() {
        let mut h = crate::harness::Harness::new();
        let a = driven(&mut h, "DP-1", "A");
        let b = driven(&mut h, "DP-2", "B");
        show_only(&mut h, 1, &b);
        unplug_scan(&mut h, &b);
        assert_eq!(h.state.scene.outputs(), [a]);
    }

    #[test]
    fn unplugging_the_only_monitor_on_lights_the_laptops_panel_with_the_lid_open_or_shut() {
        for shut in [false, true] {
            let mut h = crate::harness::Harness::new();
            let dp = driven(&mut h, "DP-1", "A");
            let panel = driven(&mut h, "eDP-1", "P");
            show_only(&mut h, 0, &dp);
            if shut {
                crate::power::switch_toggled(&mut h.state, Some(Switch::Lid), SwitchState::On);
                h.dispatch();
            }
            unplug_scan(&mut h, &dp);
            assert_eq!(h.state.scene.outputs(), [panel]);
            assert_eq!(crate::power::lid_check_armed(&h.state), shut);
        }
    }

    #[test]
    fn unplugging_the_only_monitor_on_lights_the_one_its_own_layout_saves_as_on() {
        let mut h = crate::harness::Harness::new();
        let a = driven(&mut h, "DP-1", "A");
        let b = driven(&mut h, "DP-2", "B");
        save_layouts(&h, &[&[("DP-1", "A", 0, 1.5)]]);
        show_only(&mut h, 1, &b);
        unplug_scan(&mut h, &b);
        assert_eq!(h.state.scene.outputs(), std::slice::from_ref(&a));
        assert_eq!(a.current_scale().fractional_scale(), 1.5, "its saved scale");
    }

    /// The heads of `h` with a queued enable, by name.
    fn queued(h: &crate::harness::Harness) -> Vec<String> {
        (crate::backend::heads(&h.state).iter())
            .filter(|x| crate::backend::enable_queued(&h.state, &x.output))
            .map(|x| x.output.name())
            .collect()
    }

    #[test]
    fn an_unplug_that_queues_the_laptops_panel_leaves_the_other_monitor_off() {
        let mut h = crate::harness::Harness::new();
        driven(&mut h, "DP-1", "A");
        let b = driven(&mut h, "DP-2", "B");
        driven(&mut h, "eDP-1", "P");
        show_only(&mut h, 1, &b);
        h.state.test_enable = vec![(0, Enable::Queued)];
        unplug_scan(&mut h, &b);
        assert_eq!(queued(&h), ["eDP-1"]);
    }

    #[test]
    fn a_queued_panel_the_device_then_refuses_lights_the_other_monitor() {
        let mut h = crate::harness::Harness::new();
        // Its mode 1, so that refusing mode 0 refuses the panel alone.
        let a = driven(&mut h, "DP-1", "A");
        with_hd(&a).change_current_state(Some(hd()), None, None, None);
        a.set_preferred(hd());
        let b = driven(&mut h, "DP-2", "B");
        let panel = driven(&mut h, "eDP-1", "P");
        show_only(&mut h, 1, &b);
        h.state.test_enable = vec![(0, Enable::Queued)];
        unplug_scan(&mut h, &b);
        assert_eq!(queued(&h), ["eDP-1"]);
        h.state.test_enable = vec![(0, Enable::Refused)];
        h.state.save_layout();
        crate::backend::fake::retired(&mut h.state, &panel);
        assert_eq!(h.state.scene.outputs(), [a]);
        let saved = h.state.saved_layout_of(&panel);
        assert!(saved.is_none(), "the stand-in is not saved as the layout");
    }

    #[test]
    fn a_refused_panel_lights_the_monitor_its_saved_layout_holds_off() {
        let mut h = crate::harness::Harness::new();
        // Its mode 1, so that refusing mode 0 refuses the panel alone.
        let a = driven(&mut h, "DP-1", "A");
        with_hd(&a).change_current_state(Some(hd()), None, None, None);
        a.set_preferred(hd());
        let panel = driven(&mut h, "eDP-1", "P");
        h.state.saved_layouts.set.clear();
        h.state.monitors_changed();
        show_only(&mut h, 1, &panel);
        let b = driven(&mut h, "DP-2", "B");
        h.state.monitors_changed();
        show_only(&mut h, 1, &b);
        h.state.test_enable = vec![(0, Enable::Queued)];
        unplug_scan(&mut h, &b);
        assert_eq!(queued(&h), ["eDP-1"]);
        assert!(h.state.saved_layout_of(&a).is_some_and(|m| !m.enabled));
        h.state.test_enable = vec![(0, Enable::Refused)];
        crate::backend::fake::retired(&mut h.state, &panel);
        assert_eq!(h.state.scene.outputs(), [a]);
    }

    #[test]
    fn a_stand_ins_enable_that_waited_saves_no_layout() {
        let mut h = crate::harness::Harness::new();
        let a = driven(&mut h, "DP-1", "A");
        with_hd(&a).change_current_state(Some(hd()), None, None, None);
        a.set_preferred(hd());
        let b = driven(&mut h, "DP-2", "B");
        let panel = driven(&mut h, "eDP-1", "P");
        show_only(&mut h, 1, &b);
        h.state.test_enable = vec![(0, Enable::Queued)];
        unplug_scan(&mut h, &b);
        h.state.save_layout();
        assert!(h.state.saved_layouts.unsaved, "no monitor is on yet");
        h.state.test_enable = vec![(0, Enable::Refused), (1, Enable::Queued)];
        crate::backend::fake::retired(&mut h.state, &panel);
        assert_eq!(queued(&h), ["DP-1"]);
        h.state.test_enable = vec![(0, Enable::Refused)];
        crate::backend::fake::retired(&mut h.state, &a);
        assert_eq!(h.state.scene.outputs(), [a]);
        crate::state::flush();
        assert!(!saved_under_outputs(&h), "nobody picked it");
    }

    #[test]
    fn a_monitor_swapped_for_another_in_one_scan_leaves_the_ones_turned_off_dark() {
        for other in ["DP-1", "eDP-1"] {
            let mut h = crate::harness::Harness::new();
            let off = driven(&mut h, other, "A");
            let b = driven(&mut h, "DP-2", "B");
            let k = usize::from(other == "DP-1");
            show_only(&mut h, k, &b);
            h.state.test_enable = vec![(0, Enable::Queued)];
            let mut changes = ConnectorChanges::default();
            unplug(&mut h, &b, &mut changes);
            let c = plugged(&mut h, "DP-2", "C");
            changes.plugged(c);
            h.state.connectors_changed(changes);
            h.dispatch();
            assert_eq!(queued(&h), ["DP-2"], "{other} stays off");
            assert!(!h.state.scene.outputs().contains(&off));
        }
    }

    /// Output management turning connector `name` on at (`x`, 0) or off, as wlr-randr does.
    fn turn(h: &mut crate::harness::Harness, name: &str, on: Option<i32>) {
        turn_in(h, name, on, None);
    }

    /// [`turn`], asking for the connector's mode `mode` when given.
    fn turn_in(h: &mut crate::harness::Harness, name: &str, on: Option<i32>, mode: Option<usize>) {
        let req = HeadRequest {
            enabled: on.is_some(),
            mode,
            position: on.map(|x| (x, 0)),
            ..crate::harness::head_at((0, 0), 1.0)
        };
        assert!(crate::outputmgmt::apply(&mut h.state, vec![(name.into(), req)]));
        h.dispatch();
        crate::state::flush();
    }

    /// The connected set's layout as displays.toml saves it, by connector.
    fn on_file(h: &crate::harness::Harness) -> Vec<(String, MonitorLayout)> {
        let heads = crate::backend::heads(&h.state);
        let ids = ids_of(&heads);
        let connectors: Vec<String> = heads.iter().map(|h| h.output.name()).collect();
        let text = std::fs::read_to_string(&h.state.saved_layouts.path).unwrap_or_default();
        let layouts = Layouts::parse(&text);
        (layouts.find(&ids, &layouts.outputs_seen))
            .map_or_else(Vec::new, |l| by_connector(&connectors, &ids, l))
    }

    /// The connector displays.toml saves as primary in the connected set's layout.
    fn primary_on_file(h: &crate::harness::Harness) -> Option<String> {
        (on_file(h).into_iter()).find(|(_, m)| m.primary).map(|(c, _)| c)
    }

    /// The mode displays.toml saves for `connector` in the connected set's layout.
    fn mode_on_file(h: &crate::harness::Harness, connector: &str) -> Option<String> {
        (on_file(h).into_iter())
            .find(|(c, _)| c == connector)
            .and_then(|(_, m)| m.mode)
            .map(|m| m.to_string())
    }

    /// 1280x720 at 60 Hz, which [`with_hd`] lists as mode 1 beside the preferred 1920x1080.
    fn hd() -> smithay::output::Mode {
        smithay::output::Mode { size: (1280, 720).into(), refresh: 60_000 }
    }

    fn with_hd(o: &Output) -> &Output {
        o.add_mode(hd());
        o
    }

    fn running(o: &Output) -> (i32, i32) {
        let size = o.current_mode().expect("a mode").size;
        (size.w, size.h)
    }

    /// [`saved_pair`] with DP-1 set to [`hd`] through output management and saved in it.
    fn pair_in_hd() -> (crate::harness::Harness, Output) {
        let (mut h, a, _) = saved_pair();
        with_hd(&a);
        h.state.test_modes = crate::backend::fake::Modes::Taken;
        turn_in(&mut h, "DP-1", Some(0), Some(1));
        assert_eq!(running(&a), (1280, 720));
        assert_eq!(mode_on_file(&h, "DP-1").as_deref(), Some("1280x720@60"));
        (h, a)
    }

    #[test]
    fn an_output_turned_on_with_no_mode_comes_back_in_its_saved_mode() {
        let (mut h, a) = pair_in_hd();
        turn(&mut h, "DP-1", None);
        assert!(!h.state.scene.outputs().contains(&a));
        assert_eq!(
            mode_on_file(&h, "DP-1").as_deref(),
            Some("1280x720@60"),
            "kept while it is off"
        );
        turn(&mut h, "DP-1", Some(0));
        assert!(h.state.scene.outputs().contains(&a));
        assert_eq!(running(&a), (1280, 720));
    }

    #[test]
    fn an_output_turned_on_with_no_place_comes_back_where_it_was() {
        for (what, off, on, there, at, shown) in [
            ("the left one", "DP-1", "DP-2", (1920, 0), (0, 0), (0, 0)),
            ("the right one", "DP-2", "DP-1", (0, 0), (1920, 0), (1920, 0)),
            ("one below", "DP-2", "DP-1", (0, 0), (0, 1080), (0, 1080)),
            ("beside one below 0", "DP-1", "DP-2", (-1920, 0), (0, 100), (1920, 100)),
            ("partly covered by now", "DP-2", "DP-1", (0, 0), (1500, 0), (1920, 0)),
        ] {
            let (mut h, a, b) = saved_pair();
            let place = |h: &mut crate::harness::Harness, req: HeadRequest| {
                let both =
                    vec![(on.into(), crate::harness::head_at(there, 1.0)), (off.into(), req)];
                assert!(crate::outputmgmt::apply(&mut h.state, both), "{what}");
                h.dispatch();
                crate::state::flush();
            };
            let back = crate::harness::head_at(at, 1.0);
            place(&mut h, back.clone());
            place(&mut h, HeadRequest { enabled: false, ..back.clone() });
            // As in a session that began with it off.
            h.state.output_places = Default::default();
            place(&mut h, HeadRequest { position: None, ..back });
            let o = if off == "DP-1" { a } else { b };
            assert_eq!(o.current_location(), shown.into(), "{what}");
            assert_eq!(h.state.own_outputs().len(), 2, "{what}: no copy");
        }
    }

    #[test]
    fn an_output_saved_off_at_the_place_of_another_comes_on_beside_it() {
        let (mut h, _, _) = saved_pair();
        turn(&mut h, "DP-2", None);
        let mut layouts =
            Layouts::parse(&std::fs::read_to_string(&h.state.saved_layouts.path).unwrap());
        for (_, m) in &mut layouts.list[0].monitors {
            m.position = (0, 0);
        }
        std::fs::write(&h.state.saved_layouts.path, layouts.render()).unwrap();
        h.state.saved_layouts.set.clear();
        h.state.output_places = Default::default();
        assert!(h.state.monitors_changed(), "the saved layout is taken");
        let back = crate::harness::head_at((0, 0), 1.0);
        let both = vec![
            ("DP-1".into(), back.clone()),
            ("DP-2".into(), HeadRequest { position: None, ..back }),
        ];
        assert!(crate::outputmgmt::apply(&mut h.state, both));
        h.dispatch();
        assert_eq!(h.state.own_outputs().len(), 2, "no copy");
    }

    #[test]
    fn an_output_turned_on_in_a_mode_runs_that_mode_over_the_saved_one() {
        let (mut h, a) = pair_in_hd();
        turn(&mut h, "DP-1", None);
        turn_in(&mut h, "DP-1", Some(0), Some(0));
        assert_eq!(running(&a), (1920, 1080));
        assert_eq!(mode_on_file(&h, "DP-1").as_deref(), Some("1920x1080@60"));
    }

    #[test]
    fn a_saved_mode_the_output_no_longer_lists_comes_back_in_the_preferred_one() {
        let (mut h, a) = pair_in_hd();
        turn(&mut h, "DP-1", None);
        a.delete_mode(hd());
        turn(&mut h, "DP-1", Some(0));
        assert_eq!(running(&a), (1920, 1080));
    }

    #[test]
    fn an_output_saved_off_with_no_mode_comes_back_in_its_outputs_mode_else_the_preferred_one() {
        for (pin, back) in [(Some("1280x720@60"), (1280, 720)), (None, (1920, 1080))] {
            let mut h = crate::harness::Harness::new();
            let a = driven(&mut h, "DP-1", "A");
            driven(&mut h, "DP-2", "B");
            with_hd(&a).change_current_state(Some(hd()), None, None, None);
            h.state.config.outputs = (pin.iter())
                .map(|m| crate::config::OutputConfig {
                    name: "DP-1".into(),
                    scale: Some(1.0),
                    mode: Some(OutputMode::parse(m).unwrap()),
                    ..Default::default()
                })
                .collect();
            let fingerprint = displays::outputs_fingerprint(&h.state.config.outputs);
            let ids = ids_of(&crate::backend::heads(&h.state));
            let at = |x, enabled| MonitorLayout {
                enabled,
                mode: None,
                scale: 1.0,
                transform: T::Normal,
                ..saved("1920x1080", x)
            };
            let layout =
                Layout::new(vec![(ids[0].clone(), at(0, false)), (ids[1].clone(), at(1920, true))]);
            let mut file = Layouts::parse("");
            file.put(layout, &fingerprint, &fingerprint);
            std::fs::write(&h.state.saved_layouts.path, file.render()).unwrap();
            h.state.saved_layouts.set.clear();
            h.state.saved_layouts.seen = None;
            assert!(h.state.monitors_changed(), "{pin:?}: the saved layout is taken");
            h.dispatch();
            assert!(!h.state.scene.outputs().contains(&a), "{pin:?}: DP-1 off");
            turn(&mut h, "DP-1", Some(0));
            assert_eq!(running(&a), back, "{pin:?}");
        }
    }

    /// DP-1 (A) and DP-2 (B) side by side, their layout saved with DP-1 primary.
    fn saved_pair() -> (crate::harness::Harness, Output, Output) {
        let mut h = crate::harness::Harness::new();
        let a = driven(&mut h, "DP-1", "A");
        let b = driven(&mut h, "DP-2", "B");
        h.state.save_layout();
        crate::state::flush();
        assert_eq!(primary_on_file(&h).as_deref(), Some("DP-1"));
        (h, a, b)
    }

    #[test]
    fn the_primary_turned_off_and_on_is_primary_again_and_its_stand_in_is_not_saved() {
        let (mut h, a, b) = saved_pair();
        turn(&mut h, "DP-1", None);
        assert_eq!(h.state.first_output(), Some(b), "DP-2 stands in");
        assert_eq!(primary_on_file(&h).as_deref(), Some("DP-1"));
        turn(&mut h, "DP-1", Some(0));
        assert!(h.state.scene.outputs().contains(&a));
        assert_eq!(h.state.first_output(), Some(a));
        assert_eq!(h.state.saved_primary(), Some("DP-1"));
        assert_eq!(primary_on_file(&h).as_deref(), Some("DP-1"));
    }

    #[test]
    fn a_primary_picked_while_both_are_on_is_kept_across_off_and_on() {
        let (mut h, a, b) = saved_pair();
        assert!(h.state.set_primary("DP-2"));
        crate::state::flush();
        assert_eq!(primary_on_file(&h).as_deref(), Some("DP-2"));
        turn(&mut h, "DP-2", None);
        assert_eq!(h.state.first_output(), Some(a), "DP-1 stands in");
        assert_eq!(primary_on_file(&h).as_deref(), Some("DP-2"));
        turn(&mut h, "DP-2", Some(1920));
        assert_eq!(h.state.first_output(), Some(b));
        assert_eq!(primary_on_file(&h).as_deref(), Some("DP-2"));
    }

    #[test]
    fn an_entry_that_names_its_monitor_leaves_another_on_its_connector_alone() {
        let named = "[[outputs]]\nname = \"DP-1\"\nmonitor = \"Reprise|Test|A\"\nscale = 2\n\
                     transform = \"90\"\nposition = [300, 40]\nprimary = true\n\
                     adaptive_sync = true\n";
        let plain = "[[outputs]]\nname = \"DP-1\"\nscale = 1.25\n";
        let config = |text: &str| crate::config::Config::parse(text).unwrap();
        for (text, serial, scale, of_a) in [
            (named.to_string(), "A", 2.0, true),
            (named.to_string(), "B", 1.0, false),
            (format!("{plain}{named}"), "A", 2.0, true),
            (format!("{plain}{named}"), "B", 1.25, false),
        ] {
            let mut h = crate::harness::Harness::with_config(config(&text));
            // Under 800x600 at scale 2, which only a monitor's own entry may ask without a mode.
            let out = plugged_panel(&mut h, "DP-1", serial, (1280, 800), (0, 0));
            h.state.monitors_changed();
            h.state.set_in_layout(&out, true);
            assert!(h.state.scene.outputs().contains(&out));
            let what = format!("{serial} under {text}");
            assert_eq!(out.current_scale().fractional_scale(), scale, "{what}");
            let turned = out.current_transform() == Transform::_90;
            let placed = out.current_location() == (300, 40).into();
            let connected = h.state.connected_monitors();
            let primary = primary_output(&h.state.config.outputs, connected).is_some();
            let vrr = h.state.vrr_policy(&out) == crate::config::VrrPolicy::On;
            assert_eq!([turned, placed, primary, vrr], [of_a; 4], "{what}");
        }
    }

    /// [`one_head`] parked, with `[[outputs]]` asking 1920x1080 (mode 1) at scale 2.
    fn parked_at_scale_2() -> (crate::harness::Harness, Output) {
        let (mut h, out) = one_head();
        h.state.config.outputs.push(crate::config::OutputConfig {
            name: "DP-9".into(),
            scale: Some(2.0),
            mode: Some(OutputMode::parse("1920x1080@60").unwrap()),
            ..Default::default()
        });
        h.state.leave_layout(&out);
        h.dispatch();
        (h, out)
    }

    #[test]
    fn a_configured_mode_the_display_refuses_costs_only_the_mode() {
        let mode = |w, h| smithay::output::Mode { size: (w, h).into(), refresh: 60_000 };
        let text = "[[outputs]]\nname = \"DP-9\"\nscale = 2\nmode = \"1920x1080@60\"\n\
                    transform = \"90\"\n";
        let config = crate::config::Config::parse(text).unwrap();
        for (what, host, in_a_layout, preferred, scale) in [
            ("a session", Host::Session, false, (3840, 2160), 2.0),
            ("a session, too small", Host::Session, false, (1024, 768), 1.0),
            ("a saved layout", Host::Session, true, (3840, 2160), 2.0),
            ("a saved layout, too small", Host::Session, true, (1024, 768), 1.0),
            ("the login screen", Host::Greeter, false, (3840, 2160), 1.0),
        ] {
            let mut h = crate::harness::Harness::with_host(config.clone(), host);
            let out = plugged_panel(&mut h, "DP-9", "A", preferred, (0, 0));
            out.add_mode(mode(1920, 1080));
            let asked = out.modes().iter().position(|m| *m == mode(1920, 1080)).unwrap();
            h.state.test_enable = vec![(asked, Enable::Refused)];
            if in_a_layout {
                let ids = ids_of(&crate::backend::heads(&h.state));
                let now = displays::outputs_fingerprint(&config.outputs);
                let m = MonitorLayout { scale: 2.0, ..saved("1920x1080@60", 0) };
                let mut layouts = Layouts::parse("");
                layouts.put(Layout::new(vec![(ids[0].clone(), m)]), &now, &now);
                std::fs::write(&h.state.saved_layouts.path, layouts.render()).unwrap();
            }
            assert_eq!(h.state.monitors_changed(), in_a_layout, "{what}: a layout is taken");
            h.state.set_in_layout(&out, true);
            assert_eq!(running(&out), preferred, "{what}");
            assert!(h.state.scene.outputs().contains(&out), "{what}: driven");
            assert_eq!(out.current_scale().fractional_scale(), scale, "{what}");
            assert_eq!(out.current_transform(), Transform::_90, "{what}");
        }
    }

    #[test]
    fn a_configured_mode_queued_for_a_busy_display_takes_no_fallback() {
        let (mut h, out) = parked_at_scale_2();
        h.state.test_enable = vec![(1, Enable::Queued)];
        h.state.set_in_layout(&out, true);
        assert!(!h.state.scene.outputs().contains(&out), "not in the layout yet");
        assert_eq!(out.current_scale().fractional_scale(), 2.0);
    }

    fn login_output(name: &str, mode: &str) -> repriselogin::machine::LoginOutput {
        repriselogin::machine::LoginOutput {
            mode: Some(repriselogin::machine::LoginMode::parse(mode).unwrap()),
            ..repriselogin::machine::LoginOutput::named(name)
        }
    }

    /// Writes `first` as the login screen's layout and makes `h` a first login whose next lookup
    /// runs afresh.
    fn login_layout(h: &mut crate::harness::Harness, first: &[FirstOutput]) {
        std::fs::write(&h.state.saved_layouts.first, firstlayout::render(first)).unwrap();
        h.state.saved_layouts.may_seed = true;
        h.state.saved_layouts.set.clear();
    }

    fn dp9_at(h: &crate::harness::Harness, mode: &str) -> FirstOutput {
        FirstOutput {
            monitor: ids_of(&crate::backend::heads(&h.state))[0].clone(),
            output: login_output("DP-9", mode),
        }
    }

    #[test]
    fn a_first_start_takes_the_login_screens_layout_for_the_same_monitors() {
        let (mut h, out) = one_head();
        let first = dp9_at(&h, "1920x1080@60");
        login_layout(&mut h, &[first]);
        assert!(h.state.monitors_changed());
        assert_eq!(
            h.state.saved_layout_of(&out).and_then(|m| m.mode),
            Some(OutputMode::parse("1920x1080@60").unwrap())
        );
        crate::state::flush();
        assert!(saved_under_outputs(&h), "the seed is saved as the set's layout");
    }

    #[test]
    fn a_login_layout_for_other_monitors_leaves_the_preferred_modes() {
        let (mut h, out) = one_head();
        let mut other = dp9_at(&h, "1920x1080@60");
        other.monitor = "Other|Monitor|1".into();
        let mut dp9 = dp9_at(&h, "1920x1080@60");
        let mut moved = dp9.clone();
        moved.output.name = "DP-1".into();
        let mut extra = dp9.clone();
        extra.output.name = "DP-10".into();
        for first in [vec![other], vec![moved], vec![dp9.clone(), extra]] {
            login_layout(&mut h, &first);
            assert!(!h.state.monitors_changed(), "{first:?}");
            assert_eq!(h.state.saved_layout_of(&out), None);
        }
        dp9.output.mode = Some(repriselogin::machine::LoginMode::parse("3840x2160").unwrap());
        login_layout(&mut h, &[dp9]);
        assert!(!h.state.monitors_changed(), "a size the monitor lacks");
        crate::state::flush();
        assert!(!h.state.saved_layouts.path.exists());
    }

    #[test]
    fn a_login_layout_that_does_not_parse_is_left_out() {
        let (mut h, out) = one_head();
        let good = firstlayout::render(&[dp9_at(&h, "1920x1080@60")]);
        for bad in [
            "outputs = [".to_string(),
            good.replace("scale = 1", "scale = 99"),
            good.replace("monitor = ", "serial = "),
        ] {
            std::fs::write(&h.state.saved_layouts.first, &bad).unwrap();
            h.state.saved_layouts.may_seed = true;
            h.state.saved_layouts.set.clear();
            assert!(!h.state.monitors_changed(), "{bad}");
            assert_eq!(h.state.saved_layout_of(&out), None);
        }
    }

    #[test]
    fn a_login_layout_past_its_size_is_left_out() {
        let (mut h, out) = one_head();
        let first = dp9_at(&h, "1920x1080@60");
        login_layout(&mut h, &[first]);
        let mut text = std::fs::read_to_string(&h.state.saved_layouts.first).unwrap();
        text += &"#".repeat(MAX_FIRST_LAYOUT as usize);
        std::fs::write(&h.state.saved_layouts.first, text).unwrap();
        assert!(!h.state.monitors_changed());
        assert_eq!(h.state.saved_layout_of(&out), None);
    }

    #[test]
    fn a_start_that_is_not_a_first_login_does_not_take_the_login_screens_layout() {
        let (mut h, out) = one_head();
        let first = dp9_at(&h, "1920x1080@60");
        login_layout(&mut h, &[first]);
        h.state.saved_layouts.may_seed = false;
        assert!(!h.state.monitors_changed());
        assert_eq!(h.state.saved_layout_of(&out), None);
    }

    #[test]
    fn an_outputs_pin_or_the_login_screen_never_takes_the_login_screens_layout() {
        let (mut h, out) = one_head();
        let first = dp9_at(&h, "1920x1080@60");
        login_layout(&mut h, std::slice::from_ref(&first));
        h.state.config.outputs.push(crate::config::OutputConfig {
            name: "DP-1".into(),
            scale: Some(1.0),
            ..Default::default()
        });
        assert!(!h.state.monitors_changed(), "an [[outputs]] pin");
        assert_eq!(h.state.saved_layout_of(&out), None);

        let mut g = crate::harness::Harness::with_host(
            crate::config::Config::default(),
            crate::compositor::Host::Greeter,
        );
        let screen = g.head("DP-9", 1280, 800);
        screen.add_mode(smithay::output::Mode { size: (1920, 1080).into(), refresh: 60_000 });
        login_layout(&mut g, &[first]);
        assert!(!g.state.monitors_changed(), "the login screen");
        assert_eq!(g.state.saved_layout_of(&screen), None);
    }

    #[test]
    fn a_displays_file_that_does_not_parse_is_kept_and_not_seeded() {
        let (mut h, out) = one_head();
        std::fs::write(&h.state.saved_layouts.path, "[[layout]\n").unwrap();
        let first = dp9_at(&h, "1920x1080@60");
        login_layout(&mut h, &[first]);
        assert!(!h.state.monitors_changed());
        assert_eq!(h.state.saved_layout_of(&out), None);
        crate::state::flush();
        assert_eq!(std::fs::read_to_string(&h.state.saved_layouts.path).unwrap(), "[[layout]\n");
    }

    #[test]
    fn a_session_with_saved_layouts_does_not_take_the_login_screens() {
        let (mut h, out) = one_head();
        let start = displays::outputs_fingerprint(&[]);
        let mut layouts = Layouts::parse("");
        let other = vec![("Other|Monitor|1".to_string(), saved("1280x800@60", 0))];
        layouts.put(Layout::new(other), &start, &start);
        std::fs::write(&h.state.saved_layouts.path, layouts.render()).unwrap();
        let first = dp9_at(&h, "1920x1080@60");
        login_layout(&mut h, &[first]);
        assert!(!h.state.monitors_changed());
        assert_eq!(h.state.saved_layout_of(&out), None);
    }

    #[test]
    fn login_outputs_go_right_of_the_placed_ones_and_upright_on_a_turned_panel() {
        use repriselogin::machine::Transform as LT;
        let modes = || vec![mode(2560, 1440, 59_951, true), mode(1920, 1080, 60_000, false)];
        let connected = [
            ("DP-1".to_string(), "A".to_string(), modes(), T::Rotate270),
            ("DP-2".to_string(), "B".to_string(), modes(), T::Normal),
            ("HDMI-A-1".to_string(), "C".to_string(), modes(), T::Rotate270),
        ];
        let first = [
            FirstOutput {
                monitor: "A".into(),
                output: repriselogin::machine::LoginOutput {
                    quarters: 8,
                    transform: LT::Rotate90,
                    ..repriselogin::machine::LoginOutput::named("DP-1")
                },
            },
            FirstOutput {
                monitor: "B".into(),
                output: repriselogin::machine::LoginOutput {
                    position: Some((-1920, 0)),
                    primary: true,
                    ..login_output("DP-2", "1920x1080")
                },
            },
            FirstOutput {
                monitor: "C".into(),
                output: login_output("HDMI-A-1", "1920x1080@59.94"),
            },
        ];
        let layout = seeded(&first, &connected).unwrap();
        let got: Vec<_> = (layout.monitors.iter())
            .map(|(id, m)| {
                (id.as_str(), m.mode.unwrap().to_string(), m.position, m.transform, m.primary)
            })
            .collect();
        assert_eq!(
            got,
            [
                ("A", "2560x1440@59.951".to_string(), (0, 0), T::Rotate90, false),
                ("B", "1920x1080@60".to_string(), (-1920, 0), T::Normal, true),
                ("C", "1920x1080@60".to_string(), (720, 0), T::Rotate270, false),
            ]
        );
    }
}
