//! Power Options: the Reprise battery icon and power settings.
//!
//! One process: a tray icon that follows UPower's display device, the low and critical battery alarms,
//! and the Power Options Properties sheet behind it, which edits `config.toml`'s `[idle]`,
//! `[idle.battery]` and `[power]` keys, and the battery charge limit, which acts at once. The sheet and
//! the tray menu also switch power-profiles-daemon's profile, when the daemon is there, and the low battery
//! saver holds its power saver profile while the charge is low. Keep Awake, a check on the menu and on
//! the sheet, holds an idle inhibitor. `--tray` starts
//! with the sheet hidden (the autostart entry); plain `reprise-power` shows it. Closing the sheet hides
//! it; only Exit in the tray menu quits. The compositor does the acting: the timeouts, lid and buttons
//! are its, read from the same file.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("power");

mod alarms;
mod awake;
mod logind;
mod profiles;
mod settings;
mod sheet;
mod tray;
mod upower;

use std::time::{Duration, Instant};

use repriseapp::ctxmenu::{Popup, Step};
use repriseapp::keys::sheet_input;
use repriseapp::navrow::{PlaceIcon, panel};
use repriseapp::oneshot::{self, NoticeBox};
use repriseapp::{App, Child, Ctx, Event, PointerInput, Reply, WinId};
use reprisebus::charge::{self, ChargeLimit};
use reprisekit::access::Tree;
use reprisekit::controls::hosted::Hosted;
use reprisekit::controls::menu::MenuItem;
use reprisekit::controls::pagelist;
use reprisekit::controls::propsheet;
use reprisekit::look::Paint;
use reprisekit::look::widgets::page;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;
use reprisekit::trayart::{Source, TrayArt};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};

use settings::Settings;
use upower::{Power, State};

/// Power Options' desktop entry id, which its crumbs name.
const ME: &str = "reprise-power.desktop";
const NAV_ICON: &str = "preferences-system-power-management";

/// What a row of a menu the nav row opened does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pick {
    /// A crumb's target ([`panel::Target`] as text).
    Go(String),
    /// A step through the pages visited.
    Step(isize),
}

#[derive(Default)]
struct PowerApp {
    tray: Option<reprisetray::TrayHandle>,
    msgs: Option<std::sync::mpsc::Receiver<reprisetray::Msg>>,
    snapshots: Option<std::sync::mpsc::Receiver<Power>>,
    power: Power,
    profile_snapshots: Option<std::sync::mpsc::Receiver<profiles::Profiles>>,
    profiles: profiles::Profiles,
    setter: Option<profiles::Setter>,
    settings: Settings,
    commands: settings::Commands,
    path: PathBuf,
    alarms: alarms::Alarms,
    saver: alarms::Saver,
    hold: Option<profiles::Hold>,
    /// The balloon waiting for the hold's answer.
    waiting: Option<Waiting>,
    tray_state: Option<reprisetray::Shown>,
    sheet: Option<sheet::Sheet>,
    /// A menu the nav row opened; it shows on popups of its own.
    menu: Option<Popup<Pick>>,
    /// The nav row asked for this menu; it opens once the event has a context.
    asked_menu: Option<(propsheet::RowMenu, Rect)>,
    /// The nav row's place icon.
    nav_icon: PlaceIcon,
    /// The icon of the box an unknown address gets.
    error_icon: PlaceIcon,
    /// The sheet was built before an event gave us a `&mut Ctx` to read the icon from, so it draws the mains plug and wants rebuilding.
    iconless: bool,
    hidden: bool,
    tray_only: bool,
    error: NoticeBox,
    /// The renderer and forms theme the box and window are sized with: `children` and
    /// `initial_size` have no `Ctx`, so they are kept from `start` and the last event.
    dialog_text: Option<Rc<TextRenderer>>,
    forms: Theme,
    /// The client size last asked for the main window.
    asked: (i32, i32),
    /// The charge limit toggle under way.
    charging: Option<Receiver<Charged>>,
    waker: Option<repriseapp::Waker>,
    /// Keep Awake's cookie while it holds.
    awake: Option<u32>,
}

/// A charge limit toggle's result: the limit as UPower tells it afterwards, and the toggle's
/// failure, `None` inside when the password prompt was dismissed.
struct Charged {
    limit: Option<ChargeLimit>,
    failed: Option<Option<String>>,
}

fn toggle(device: &str, on: bool) -> Charged {
    Charged {
        failed: charge::set(device, on)
            .err()
            .map(|e| e.map(|told| reprisebus::told_text!(told))),
        // Tests leave the system bus alone.
        limit: if cfg!(test) { None } else { charge::read() },
    }
}

/// How long a balloon waits for the power saver hold's answer; past it the low balloon goes out
/// without power saver.
const HOLD_WAIT: Duration = Duration::from_secs(3);

struct Waiting {
    /// The low alarm's percentage, or None for the saver's own balloon.
    low: Option<u8>,
    until: Instant,
}

/// A balloon about the battery. An `alarm` is critical: it shows over a full-screen window too.
#[derive(Clone, Debug, PartialEq, Eq)]
struct News {
    title: String,
    body: String,
    alarm: bool,
}

/// The low battery balloon; `saving` adds that power saver is on.
fn low_balloon(pct: u8, saving: bool) -> News {
    let pct = pct.to_string();
    let body = if saving {
        tr!("low-battery-saver", pct = pct)
    } else {
        tr!("low-battery-text", pct = pct)
    };
    News {
        title: tr!("low-battery-title"),
        body,
        alarm: true,
    }
}

/// The icon for a snapshot under these alarm thresholds, for the tray and the Power Meter alike; an alarm at 0 is off, never "low".
pub fn icon_for(p: &Power, s: &Settings) -> Source {
    match &p.battery {
        None => Source::Ac,
        Some(b) => Source::Battery {
            percent: b.percent,
            charging: b.state == State::Charging,
            low: i64::from(b.percent) <= s.battery_low && s.battery_low > 0,
            critical: i64::from(b.percent) <= s.battery_critical && s.battery_critical > 0,
        },
    }
}

impl PowerApp {
    fn push_state(&mut self) {
        let next = tray::shown(
            tray::icon(icon_for(&self.power, &self.settings)),
            tray::tooltip(&self.power),
            self.power.battery.is_some() || self.settings.always_show_icon,
            &self.profiles,
            self.awake.is_some(),
        );
        if self.tray_state.as_ref() == Some(&next) {
            return;
        }
        if let Some(tray) = &self.tray {
            tray.set_state(next.clone());
        }
        self.tray_state = Some(next);
    }

    /// Feed the alarms; a balloon goes out at once, and the critical action comes back as the command
    /// for the caller's `Reply::spawn`. A critical sleep logind cannot do shuts down instead. A shutdown
    /// goes to the compositor, which closes the programs first; the command runs here only when it does not answer.
    /// An alarm's balloon comes down once the battery no longer discharges.
    /// `saving` says this snapshot asked for the power saver hold; the low balloon, or a balloon of
    /// its own, then waits for the answer ([`PowerApp::hold_answered`]).
    fn check_alarms(&mut self, saving: bool) -> Option<String> {
        let low = self.settings.battery_low.max(0) as u32;
        let critical = self.settings.battery_critical.max(0) as u32;
        if self.power.discharging().is_none()
            && let Some(t) = &self.tray
        {
            t.withdraw(tray::ALARM_BALLOON);
        }
        match self.alarms.feed(&self.power, low, critical) {
            None => {
                if saving {
                    self.wait_for_hold(None);
                }
                None
            }
            Some(alarms::Alarm::Low(pct)) => {
                log::info!("low battery: {pct}%");
                if saving {
                    self.wait_for_hold(Some(pct));
                } else {
                    self.notify(low_balloon(pct, false));
                }
                None
            }
            Some(alarms::Alarm::Critical(pct)) => {
                let chosen = &self.settings.critical_action;
                let action = settings::critical_action(chosen, logind::can);
                if action != chosen {
                    log::warn!("logind cannot {chosen}; shutting down instead");
                }
                log::info!("critical battery: {pct}%");
                // A low balloon still waiting would take the critical one's place.
                self.waiting = None;
                self.notify(News {
                    title: tr!("critical-battery-title"),
                    body: tr!(
                        "critical-battery-text",
                        pct = pct.to_string(),
                        action = action
                    ),
                    alarm: true,
                });
                if action == "turnoff" {
                    match reprisebus::tray::critical_turn_off() {
                        Ok(()) => return None,
                        Err(e) => log::warn!("compositor did not take the shutdown: {e}"),
                    }
                }
                self.commands.for_action(action)
            }
        }
    }

    /// Take or let go of the power saver hold for the battery and profiles now known. True when taking it
    /// would move the profile, so a balloon says so once the hold answers.
    fn check_saver(&mut self) -> bool {
        let low = self.settings.battery_low.max(0) as u32;
        let on = self.settings.low_battery_saver
            && self.profiles.available.iter().any(|p| p == profiles::SAVER);
        let Some(hold) = self.saver.feed(&self.power, low, on) else {
            return false;
        };
        if !hold {
            self.waiting = None;
        }
        if let Some(h) = &self.hold
            && !h.set(hold)
            && hold
        {
            log::warn!("no profile hold thread; power saver stays off");
            self.saver = alarms::Saver::default();
            return false;
        }
        hold && self.profiles.active != profiles::SAVER
    }

    /// The hold thread answered a take. A refused hold is asked for again on the next snapshot; the
    /// balloon that waited goes out, naming power saver only when the hold took.
    fn hold_answered(&mut self, held: bool) -> Option<News> {
        if !held {
            self.saver = alarms::Saver::default();
        }
        match self.waiting.take()?.low {
            Some(pct) => Some(low_balloon(pct, held)),
            None => held.then(|| News {
                title: tr!("saver-on-title"),
                body: tr!("saver-on-text"),
                alarm: false,
            }),
        }
    }

    /// Hold a balloon for the hold's answer, waking the app when [`HOLD_WAIT`] ends.
    fn wait_for_hold(&mut self, low: Option<u8>) {
        self.waiting = Some(Waiting {
            low,
            until: Instant::now() + HOLD_WAIT,
        });
        if let Some(w) = self.waker.clone() {
            let spawned = std::thread::Builder::new()
                .name("reprise-power-wait".into())
                .spawn(move || {
                    std::thread::sleep(HOLD_WAIT);
                    w.wake();
                });
            if let Err(e) = spawned {
                log::warn!("could not start the hold wait: {e}");
            }
        }
    }

    /// The hold did not answer by `now`: the low balloon goes out without power saver, and the
    /// late answer shows nothing.
    fn hold_overdue(&mut self, now: Instant) -> Option<News> {
        let low = self.waiting.as_ref().filter(|w| now >= w.until)?.low;
        self.waiting = None;
        low.map(|pct| low_balloon(pct, false))
    }

    /// Shows `n` with the tray's picture of the battery, an alarm in place of the one before.
    fn notify(&self, n: News) {
        if let Some(t) = &self.tray {
            let art = TrayArt::Power(icon_for(&self.power, &self.settings)).id();
            if n.alarm {
                t.withdraw(tray::ALARM_BALLOON);
                t.notify_urgent(&n.title, &n.body, tray::ALARM_BALLOON, art);
            } else {
                t.notify_art(&n.title, &n.body, None, art);
            }
        }
    }

    /// A restarted daemon dropped the saver's hold: let go of the dead one so the next check takes a new
    /// hold. A hold the user's pick had ended (the profile moved off power saver) stays ended.
    fn daemon_restarted(&mut self) {
        if self.saver == alarms::Saver::default() || self.profiles.active != profiles::SAVER {
            return;
        }
        if let Some(h) = &self.hold {
            h.set(false);
        }
        self.saver = alarms::Saver::default();
    }

    fn build(&mut self, icon: Option<Option<Canvas>>) {
        if self.sheet.is_some() && !(self.iconless && icon.is_some()) {
            return;
        }
        self.iconless = icon.is_none();
        let mut s = sheet::Sheet::new(&self.settings, &self.power, &self.profiles, icon.flatten());
        s.set_charging(self.charging.is_some());
        s.set_awake(self.awake.is_some());
        if let Some(old) = &self.sheet {
            s.open_tab(old.wanted());
        }
        s.sheet.forget_history();
        self.sheet = Some(s);
    }

    fn ensure(&mut self, ctx: &mut Ctx) {
        self.follow_nav_icon(ctx);
        let icon = ctx
            .icons
            .get(NAV_ICON, 32)
            .or_else(|| ctx.icons.get("battery", 32));
        self.build(Some(icon));
    }

    /// Fetches the nav row's place icon at the crumbs' size, again once the text size or the
    /// scale moved it.
    fn follow_nav_icon(&mut self, ctx: &mut Ctx) {
        use repriseapp::navrow::{ERROR_ICON, ERROR_ICON_PX};
        (self.error_icon).follow_px(&[ERROR_ICON], ERROR_ICON_PX, &mut ctx.icons);
        if !(self.nav_icon).follow(&[NAV_ICON], ctx.form_units(), &mut ctx.icons) {
            return;
        }
        if let Some(s) = &mut self.sheet {
            (s.sheet.row.crumbs).set_icon(self.nav_icon.icon().cloned());
        }
    }

    /// Lay the sheet out for the look: a settings page with a side pane under a look with page
    /// inks, else tabs.
    fn restyle(&mut self, ctx: &Ctx) {
        let Some(s) = &mut self.sheet else {
            return;
        };
        let forms = ctx.forms();
        let p = Paint {
            s: 1,
            ..forms.paint()
        };
        s.restyle(page::inks(&p).is_some());
        s.follow_interface(reprisekit::interfaces::interface_of(&ctx.theme));
        s.sheet.drawn_with(&p);
        s.sheet.fit_list(&ctx.text, forms.fonts.size_px);
        let glass = reprisekit::look::client_glass(&ctx.theme, true).is_some();
        s.sheet.set_row(glass, &forms.controls());
        // Setting the trail ends an edit and a press on a crumb: only a new sheet sets it.
        if s.sheet.row.crumbs.crumbs.is_empty() {
            let (crumbs, text, label) = panel::crumbs(ME).unwrap_or_default();
            let icon = self.nav_icon.icon().cloned();
            s.sheet.set_trail(crumbs, &text, &label, icon);
        }
    }

    /// The rows of the menu the nav row asked for.
    fn nav_rows(&self, m: propsheet::RowMenu, ctx: &Ctx) -> Vec<(MenuItem, Option<Pick>)> {
        let Some(s) = &self.sheet else {
            return Vec::new();
        };
        let go = |rows: Vec<(MenuItem, Option<String>)>| -> Vec<(MenuItem, Option<Pick>)> {
            (rows.into_iter())
                .map(|(m, t)| (m, t.map(Pick::Go)))
                .collect()
        };
        match m {
            propsheet::RowMenu::Recent => (s.sheet.recent().into_iter())
                .map(|(label, here, n)| (MenuItem::entry(label).checked(here), Some(Pick::Step(n))))
                .collect(),
            propsheet::RowMenu::Chevron(i) => go(panel::chevron(ME, i)),
            propsheet::RowMenu::Folded => {
                let px = s.sheet.open().units().px(ctx.base_px());
                go((s.sheet.folded(&ctx.text, px).into_iter())
                    .map(|(label, t)| (MenuItem::entry(label), Some(t)))
                    .collect())
            }
        }
    }

    /// What a menu row (`row` false), a crumb or the typed address opens, from this window
    /// ([`panel::row_target`] for a crumb and typed text).
    fn nav_go(text: &str, row: bool) -> Reply {
        let target = match row {
            true => panel::row_target(text),
            false => panel::Target::parse(text),
        };
        match target.and_then(|t| t.argv(ME)) {
            Some(argv) => Reply {
                spawn: vec![argv],
                ..Reply::redraw()
            },
            None => Reply::redraw(),
        }
    }

    fn menu_step(&mut self, step: Step<Pick>) -> Reply {
        let done = matches!(step, Step::Chosen(_) | Step::Closed);
        if done {
            self.menu = None;
            if let Some(s) = self.sheet.as_mut() {
                s.sheet.menu_closed();
            }
        }
        match step {
            Step::Chosen(Some(Pick::Go(t))) => PowerApp::nav_go(&t, false),
            Step::Chosen(Some(Pick::Step(n))) => {
                if let Some(s) = self.sheet.as_mut() {
                    s.sheet.history_step(n);
                }
                Reply::redraw()
            }
            Step::Chosen(None) | Step::Closed | Step::Redraw => Reply::redraw(),
            Step::None => Reply::none(),
        }
    }

    fn reload_settings(&mut self) {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        if settings::load(&text) != self.settings || settings::commands(&text) != self.commands {
            self.take_settings(&text);
        }
    }

    fn take_settings(&mut self, text: &str) {
        self.settings = settings::load(text);
        self.commands = settings::commands(text);
        if let Some(s) = &mut self.sheet {
            s.refresh_settings(&self.settings);
        }
    }

    /// Write the keys `want` moved off `self.settings` (the sheet's baseline) into the file, keeping
    /// everything else. On success the written file is the next baseline, other writers' keys included.
    /// On a parse or write failure the file is untouched and the sheet gets its baseline back, so it shows the values as unapplied.
    fn save(&mut self, want: &Settings) -> bool {
        let base = &self.settings;
        let written = match repriseconf::edit(&self.path, |text| settings::save(text, want, base)) {
            Ok(Ok(text)) => Some(text),
            Err(e) => {
                log::error!("cannot write {}: {e}", self.path.display());
                None
            }
            Ok(Err(e)) => {
                log::error!("{} does not parse ({e}); not writing", self.path.display());
                None
            }
        };
        let ok = written.is_some();
        if let Some(text) = written {
            self.take_settings(&text);
            self.push_state();
            self.check_saver();
        } else {
            if let Some(s) = &mut self.sheet {
                s.unapplied(&self.settings);
            }
            self.fail(tr!("write-failed", path = self.path.display().to_string()));
        }
        ok
    }

    /// Keep Awake on or off, from the tray menu or the sheet.
    fn set_awake(&mut self, on: bool) {
        match reprisebus::session() {
            Ok(conn) => self.switch_awake(&conn, on),
            Err(e) => {
                self.fail(tr!("awake-no-bus", error = e.to_string()));
                self.show_awake();
            }
        }
    }

    /// Take or give back Keep Awake's cookie over `conn`; a cookie the compositor will not give is
    /// told in a box. Both checks then show the cookie held.
    fn switch_awake(&mut self, conn: &zbus::Connection, on: bool) {
        match (on, self.awake.take()) {
            (false, Some(cookie)) => awake::release(conn, cookie),
            (true, None) => match awake::hold(conn) {
                Ok(cookie) => self.awake = Some(cookie),
                Err(e) => self.fail(tr!("awake-failed", error = e.to_string())),
            },
            (_, held) => self.awake = held,
        }
        self.show_awake();
    }

    fn show_awake(&mut self) {
        if let Some(s) = &mut self.sheet {
            s.set_awake(self.awake.is_some());
        }
        self.push_state();
    }

    fn fail(&mut self, text: String) {
        let icon = self.error_icon.icon().cloned();
        self.error.show(&tr!("error-title"), text, icon);
    }

    /// Turn the charge limit on or off on a thread; a change while one runs shows the known limit again.
    fn charge(&mut self, device: String, on: bool) {
        if self.charging.is_some() {
            if let Some(s) = &mut self.sheet {
                s.charge_done(self.power.limit.clone());
            }
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = tx.send(toggle(&device, on));
            if let Some(w) = waker {
                w.wake();
            }
        });
        self.charging = Some(rx);
    }

    /// A finished toggle: show the limit UPower reports and say why a refusal failed.
    fn charged(&mut self) {
        let done = match self.charging.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(c)) => c,
            Some(Err(TryRecvError::Disconnected)) => Charged {
                limit: self.power.limit.clone(),
                failed: None,
            },
        };
        self.charging = None;
        self.power.limit = done.limit;
        if let Some(s) = &mut self.sheet {
            s.charge_done(self.power.limit.clone());
        }
        if let Some(Some(why)) = done.failed {
            self.fail(tr!("charge-failed", error = why.to_string()));
        }
    }

    /// Ask the daemon for `profile` and show it as on until the daemon says otherwise.
    fn set_profile(&mut self, profile: String) {
        if let Some(setter) = &self.setter {
            setter.set(profile.clone());
        }
        self.profiles.active = profile;
        if let Some(s) = &mut self.sheet {
            s.refresh_profiles(&self.profiles);
        }
        self.push_state();
    }

    /// Write `want` when it moved, then switch to `profile` if one was picked. False when the write failed.
    fn apply(&mut self, want: &Settings, profile: Option<String>) -> bool {
        let saved = *want == self.settings || self.save(want);
        if let Some(p) = profile {
            self.set_profile(p);
        }
        saved
    }

    fn outcome(&mut self, out: sheet::Outcome) -> Reply {
        match out {
            sheet::Outcome::None => Reply::none(),
            sheet::Outcome::Redraw => Reply::redraw(),
            sheet::Outcome::Apply(want, profile) => {
                self.apply(&want, profile);
                Reply::redraw()
            }
            sheet::Outcome::ApplyAndClose(want, profile) => {
                if self.apply(&want, profile) {
                    self.hidden = true;
                }
                Reply::redraw()
            }
            sheet::Outcome::Close => {
                self.hidden = true;
                Reply::redraw()
            }
            sheet::Outcome::Charge { device, on } => {
                self.charge(device, on);
                Reply::redraw()
            }
            sheet::Outcome::KeepAwake(on) => {
                self.set_awake(on);
                Reply::redraw()
            }
            sheet::Outcome::Go(t) if panel::unknown(&t) => {
                let icon = self.error_icon.icon().cloned();
                self.error
                    .show(&tr!("error-title"), panel::not_found(&t), icon);
                if let Some(s) = &mut self.sheet {
                    s.sheet.retype(&t);
                }
                Reply::redraw()
            }
            sheet::Outcome::Go(t) => PowerApp::nav_go(&t, true),
            sheet::Outcome::Menu(m, under) => {
                self.asked_menu = Some((m, under));
                Reply::redraw()
            }
        }
    }

    /// Drain the UPower, profile, charge limit and tray channels. Quits only on the tray's Exit.
    fn wake(&mut self) -> Reply {
        self.charged();
        for held in self
            .hold
            .as_ref()
            .map(profiles::Hold::answers)
            .unwrap_or_default()
        {
            if let Some(balloon) = self.hold_answered(held) {
                self.notify(balloon);
            }
        }
        if let Some(balloon) = self.hold_overdue(Instant::now()) {
            self.notify(balloon);
        }
        let fresh_profiles = self
            .profile_snapshots
            .as_ref()
            .and_then(|rx| rx.try_iter().last());
        let profiles_moved = fresh_profiles.is_some();
        if let Some(p) = fresh_profiles {
            if p.owner != self.profiles.owner {
                self.daemon_restarted();
            }
            self.profiles = p;
            if let Some(s) = &mut self.sheet {
                s.refresh_profiles(&self.profiles);
            }
            self.push_state();
        }
        let mut fresh = None;
        if let Some(rx) = &self.snapshots {
            while let Ok(p) = rx.try_recv() {
                fresh = Some(p);
            }
        }
        let fresh_power = fresh.is_some();
        let mut spawn = None;
        if let Some(p) = fresh {
            self.power = p;
            if let Some(s) = &mut self.sheet {
                s.refresh_power(&self.power);
            }
        }
        if fresh_power || profiles_moved {
            // The alarms and the icon go by the file as it is now, other writers' edits included.
            self.reload_settings();
            self.push_state();
            let saving = self.check_saver();
            spawn = self.check_alarms(saving);
        }
        let msgs: Vec<tray::TrayMsg> = self
            .msgs
            .as_ref()
            .map(|rx| {
                rx.try_iter()
                    .filter_map(|m| tray::translate(m, &self.profiles))
                    .collect()
            })
            .unwrap_or_default();
        let raised = !msgs.is_empty();
        let mut shown = None;
        for msg in msgs {
            match msg {
                tray::TrayMsg::Exit => {
                    return Reply {
                        quit: true,
                        ..Reply::none()
                    };
                }
                tray::TrayMsg::KeepAwake => self.set_awake(self.awake.is_none()),
                tray::TrayMsg::Profile(name) => self.set_profile(name),
                tray::TrayMsg::OpenMeter | tray::TrayMsg::OpenProperties => {
                    self.reload_settings();
                    self.build(None);
                    if let Some(s) = &mut self.sheet {
                        s.show_again(if msg == tray::TrayMsg::OpenMeter {
                            sheet::TAB_METER
                        } else {
                            sheet::TAB_SCHEMES
                        });
                    }
                    self.hidden = false;
                    // A size asked while hidden never reached the window: ask again.
                    self.asked = (0, 0);
                    shown = Some(repriseapp::MAIN);
                }
            }
        }
        let spawn: Vec<Vec<std::ffi::OsString>> = spawn
            .map(|cmd| vec!["sh".into(), "-c".into(), cmd.into()])
            .into_iter()
            .collect();
        Reply {
            redraw: true,
            spawn,
            activate: reprisetray::handoff_for(self.tray.as_ref(), raised, shown),
            ..Reply::none()
        }
    }
}

impl App for PowerApp {
    fn title(&self) -> String {
        tr!("title")
    }

    fn app_id(&self) -> String {
        "reprise.power".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        // The tray keeps the sheet while the window is closed: a window opened again takes the
        // size it was last laid out for, in the look the tray follows now.
        if let Some(s) = &self.sheet {
            return self.forms.text.size(s.size());
        }
        let forms = repriseapp::start_forms();
        let client = match page::inks(&forms.paint()) {
            Some(_) => (sheet::CLIENT.0 + pagelist::ADVANCE, sheet::CLIENT.1),
            None => sheet::CLIENT,
        };
        forms.text.size(client)
    }

    fn children(&self) -> Vec<Child> {
        (self.dialog_text.as_ref())
            .and_then(|text| self.error.child(text, &self.forms))
            .into_iter()
            .collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        self.dialog_text = Some(repriseapp::start_text());
        self.asked = sheet::CLIENT;
        // The tray goes first: it takes the `reprise.power` bus name, and a second instance exits here once it has raised the first.
        match tray::start(waker.clone()).or_exit(self.tray_only) {
            Ok(Some((tray, msgs))) => {
                self.tray = Some(tray);
                self.msgs = Some(msgs);
            }
            Ok(None) => {}
            Err(code) => return repriseapp::Start::Exit(code),
        }
        self.reload_settings();
        let (profile_snapshots, setter) = profiles::watch(waker.clone());
        self.profile_snapshots = Some(profile_snapshots);
        self.setter = Some(setter);
        self.hold = Some(profiles::Hold::start(waker.clone()));
        self.snapshots = Some(upower::watch(waker.clone()));
        self.waker = Some(waker);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        self.dialog_text = Some(ctx.text.clone());
        self.forms = ctx.forms();
        let mut reply = self.dispatch(win, ev, ctx);
        // A wake (the tray opening the window, a look change) returns before the sheet is
        // laid out for the look; the size asked below is the restyled sheet's.
        self.restyle(ctx);
        let client = self
            .sheet
            .as_ref()
            .map_or(sheet::CLIENT, sheet::Sheet::size);
        let (w, h) = self.forms.text.size(client);
        let row = self.sheet.as_ref().map_or(0, |s| s.sheet.row_height());
        let size = (w, h + row);
        reply.ask_size(&mut self.asked, size);
        reply
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        self.dialog_text = Some(ctx.text.clone());
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.draw(c, &forms, &ctx.text);
            return;
        }
        self.build(None);
        self.restyle(ctx);
        c.fill_rect(c.bounds(), forms.colors.button_face);
        if let Some(s) = &self.sheet {
            propsheet::draw(
                c,
                &ctx.text,
                &Paint {
                    s: 1,
                    ..forms.paint()
                },
                &s.sheet,
                true,
                forms.fonts.size_px,
            );
        }
    }
}

impl repriseapp::Extended for PowerApp {
    fn follow_scale(&mut self, win: WinId, _scale: i32, ctx: &mut Ctx) {
        if win == repriseapp::MAIN {
            self.follow_nav_icon(ctx);
        }
    }

    fn fixed(&self) -> bool {
        true
    }

    /// The nav row names the window, so its caption shows neither the icon nor the title.
    fn bare_caption(&self, win: WinId, theme: &Theme) -> bool {
        let row = self.sheet.as_ref().is_some_and(|s| s.sheet.is_list());
        win == repriseapp::MAIN && row && reprisekit::look::client_glass(theme, true).is_some()
    }

    fn popup(&mut self, win: WinId, ctx: &Ctx) -> Option<Box<dyn Hosted + '_>> {
        if win == repriseapp::MAIN && self.menu.is_some() {
            return Some(Box::new(&mut self.menu));
        }
        repriseapp::reader_popup(self, win, ctx)
    }

    fn hidden(&self) -> bool {
        self.hidden
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        let s = self.sheet.as_mut().filter(|_| !self.error.owns(win))?;
        Some(repriseapp::ReaderForm::Sheet(&mut s.sheet))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        let forms = ctx.forms();
        if self.error.owns(win) {
            self.error.access(tree, &ctx.text, &forms);
        } else if let Some(s) = &self.sheet {
            oneshot::access_sheet(&s.sheet, tree, &ctx.text, forms.fonts.size_px);
            if let Some(m) = &self.menu {
                let menu = m.access(tree, reprisekit::access::ROOT);
                tree.set_focus(menu);
            }
        }
    }
}

impl PowerApp {
    fn dispatch(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        if matches!(ev, Event::Wake) {
            return self.wake();
        }
        if self.error.owns(win) {
            let Some(text) = &self.dialog_text else {
                return Reply::none();
            };
            return self.error.event(win, &ev, text, &self.forms);
        }
        self.ensure(ctx);
        if let Some(menu) = self.menu.as_mut() {
            let step = match &ev {
                Event::Key(k) => Some(menu.key(k, ctx)),
                Event::Pointer(PointerInput::Press { x, y, .. }) => Some(menu.press(*x, *y, ctx)),
                Event::Pointer(PointerInput::Motion { x, y }) => {
                    Some(if menu.motion(*x, *y, ctx) {
                        Step::Redraw
                    } else {
                        Step::None
                    })
                }
                _ => None,
            };
            if let Some(step) = step {
                return self.menu_step(step);
            }
        }
        let Some(s) = &mut self.sheet else {
            return Reply::none();
        };
        let out = match ev {
            Event::CloseRequest => {
                self.hidden = true;
                return Reply::redraw();
            }
            ev => {
                let ev = sheet_input(&mut s.sheet, &ev, ctx);
                s.follow_tab();
                match ev {
                    Some(ev) => s.event(ev),
                    None => return Reply::none(),
                }
            }
        };
        let reply = self.outcome(out);
        let Some((m, under)) = self.asked_menu.take() else {
            return reply;
        };
        let rows = self.nav_rows(m, ctx);
        self.menu = Popup::open(rows, under.x, under.bottom(), ctx, false);
        if self.menu.is_none()
            && let Some(s) = self.sheet.as_mut()
        {
            s.sheet.menu_closed();
        }
        reply
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    repriseapp::applet_main(&args, |tray_only| PowerApp {
        hidden: tray_only,
        tray_only,
        path: repriseconf::config_path(),
        ..PowerApp::default()
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn critical_text_names_the_action_and_failures_keep_their_paragraph_break() {
        let text = |action| tr!("critical-battery-text", pct = "3", action = action);
        assert_eq!(
            text("turnoff"),
            "3% of battery power remains. The computer is about to shut down."
        );
        assert_eq!(
            text("standby"),
            "3% of battery power remains. The computer is about to stand by."
        );
        assert_eq!(
            text("nothing"),
            "3% of battery power remains. The computer is about to keep running."
        );
        assert_eq!(
            tr!("charge-failed", error = "denied"),
            "The charge limit could not be changed.\n\ndenied"
        );
    }

    use super::*;
    use reprisekit::controls::form;
    use upower::Battery;

    /// Under Glass light and dark at scale 1 and 2, the Plans page under the nav row, its crumbs
    /// Control Panel ▸ System ▸ Power Options.
    #[test]
    fn under_glass_the_plans_page_pins_its_pixels() {
        use reprisekit::glass::{Mode, Settings};
        use reprisekit::icontheme::{IconCache, IconTheme};
        use reprisekit::interface::Interface;
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            let g = Settings {
                mode,
                ..Settings::default()
            };
            let theme =
                reprisekit::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            let text = std::rc::Rc::new(reprisekit::text::TextRenderer::load(&theme.fonts));
            let mut ctx = Ctx::new(
                theme,
                text,
                IconCache::new(IconTheme::load("test", &[])),
                repriseapp::Waker::noop(),
            )
            .with_size((10, 10));
            let mut app = PowerApp {
                power: Power {
                    battery: Some(Battery::default()),
                    ..Power::default()
                },
                ..PowerApp::default()
            };
            app.build(None);
            app.event(repriseapp::MAIN, Event::Resized, &mut ctx);
            let s = &app.sheet.as_ref().unwrap().sheet;
            assert_eq!(s.tabs.open, sheet::TAB_SCHEMES);
            let labels: Vec<&str> = (s.row.crumbs.crumbs.iter())
                .map(|c| c.label.as_str())
                .collect();
            assert_eq!(labels, ["Control Panel", "System", "Power Options"]);
            let row_h = s.row_height();
            assert!(row_h > 0, "the row is on");
            ctx.size = s.client();
            let (w, h) = ctx.size;
            for k in [1, 2] {
                let mut c = Canvas::with_scale(w as u32, h as u32, k);
                ctx.at_scale(k, |ctx| app.draw(repriseapp::MAIN, &mut c, ctx));
                let glass = (0..row_h).all(|y| c.get(1, y) >> 24 == 0);
                assert!(glass, "{mode:?} x{k}: the row's edge is the glass");
                got.push((format!("{mode:?} @{k}"), reprisekit::pins::hash(&c)));
            }
        }
        let path = reprisekit::crate_dir!().join("tests/pins/glass_plans.txt");
        reprisekit::pins::check_file(&path, &got);
    }

    /// An edit another writer made while the sheet stayed hidden reaches the alarms with the next battery snapshot.
    #[test]
    fn a_snapshot_takes_the_thresholds_the_file_has_now() {
        let path = std::env::temp_dir().join(format!("reprise-power-{}.toml", std::process::id()));
        std::fs::write(&path, "[power]\nbattery_low = 10\n").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = PowerApp {
            path: path.clone(),
            snapshots: Some(rx),
            ..PowerApp::default()
        };
        app.reload_settings();
        std::fs::write(&path, "[power]\nbattery_low = 50\n").unwrap();
        tx.send(Power {
            lid: false,
            available: true,
            on_battery: true,
            battery: Some(Battery {
                state: State::Discharging,
                percent: 40,
                ..Battery::default()
            }),
            limit: None,
        })
        .unwrap();
        app.wake();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(app.settings.battery_low, 50);
        assert_ne!(app.alarms, alarms::Alarms::default(), "the low alarm fired");
    }

    #[test]
    fn the_saver_holds_once_the_daemon_offers_power_saver() {
        let low = Power {
            lid: false,
            available: true,
            on_battery: true,
            battery: Some(Battery {
                state: State::Discharging,
                percent: 8,
                ..Battery::default()
            }),
            limit: None,
        };
        let offered = |active: &str| profiles::Profiles {
            available: vec!["power-saver".into(), "balanced".into()],
            active: active.into(),
            ..profiles::Profiles::default()
        };
        let mut app = PowerApp {
            power: low.clone(),
            ..PowerApp::default()
        };
        assert!(!app.check_saver(), "no daemon yet");
        app.profiles = offered("balanced");
        assert!(app.check_saver());
        assert!(!app.check_saver(), "once per crossing");
        let mut app = PowerApp {
            power: low.clone(),
            profiles: offered("power-saver"),
            ..PowerApp::default()
        };
        assert!(!app.check_saver(), "already on power saver");
        assert_ne!(app.saver, alarms::Saver::default(), "but held");
        let mut app = PowerApp {
            power: low,
            profiles: offered("balanced"),
            ..PowerApp::default()
        };
        app.settings.low_battery_saver = false;
        assert!(!app.check_saver());
        assert_eq!(app.saver, alarms::Saver::default());
    }

    #[test]
    fn a_hold_that_does_not_answer_lets_the_low_balloon_out_without_power_saver() {
        let mut app = PowerApp {
            power: Power {
                lid: false,
                available: true,
                on_battery: true,
                battery: Some(Battery {
                    state: State::Discharging,
                    percent: 8,
                    ..Battery::default()
                }),
                limit: None,
            },
            profiles: profiles::Profiles {
                available: vec!["power-saver".into(), "balanced".into()],
                active: "balanced".into(),
                ..profiles::Profiles::default()
            },
            ..PowerApp::default()
        };
        app.settings.battery_low = 10;
        let saving = app.check_saver();
        assert_eq!(app.check_alarms(saving), None);
        let asked = Instant::now();
        assert_eq!(
            app.hold_overdue(asked),
            None,
            "the balloon waits for the answer"
        );
        assert_eq!(
            app.hold_overdue(asked + HOLD_WAIT),
            Some(low_balloon(8, false))
        );
        assert_eq!(app.hold_answered(true), None, "a late hold shows nothing");
        assert_ne!(app.saver, alarms::Saver::default(), "and keeps power saver");
    }

    /// On battery at 8%, the alarms at 10 and 3, with what goes to the tray.
    fn low_on_battery() -> (PowerApp, reprisetray::Sent) {
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = PowerApp {
            power: Power {
                available: true,
                on_battery: true,
                battery: Some(Battery {
                    state: State::Discharging,
                    percent: 8,
                    ..Battery::default()
                }),
                ..Power::default()
            },
            tray: Some(tray),
            ..PowerApp::default()
        };
        app.settings.battery_low = 10;
        app.settings.battery_critical = 3;
        // Neither the compositor nor logind is asked for this one.
        app.settings.critical_action = "nothing".into();
        (app, sent)
    }

    #[test]
    fn one_battery_alarm_is_up_at_a_time_and_none_once_the_computer_is_plugged_in() {
        let (mut app, sent) = low_on_battery();
        let mut up = Vec::new();
        for (state, percent, want) in [
            (State::Discharging, 8, Some("Low battery")),
            (State::Discharging, 2, Some("Critical battery")),
            (State::Charging, 2, None),
            (State::Discharging, 8, Some("Low battery")),
            (State::Charging, 8, None),
            (State::Discharging, 8, Some("Low battery")),
            (State::Full, 8, None),
        ] {
            let b = app.power.battery.as_mut().unwrap();
            (b.state, b.percent) = (state, percent);
            app.check_alarms(false);
            for seen in sent.stream() {
                match seen {
                    reprisetray::Seen::Resident(title) => up.push(title),
                    reprisetray::Seen::Withdrawn(tray::ALARM_BALLOON) => up.clear(),
                    other => panic!("{other:?}"),
                }
            }
            assert_eq!(up, Vec::from_iter(want), "{state:?} at {percent}%");
        }
    }

    #[test]
    fn a_low_balloon_that_waits_for_power_saver_does_not_replace_the_critical_one() {
        let (mut app, _sent) = low_on_battery();
        app.check_alarms(true);
        assert!(app.waiting.is_some());
        app.power.battery.as_mut().unwrap().percent = 2;
        app.check_alarms(false);
        assert_eq!(app.hold_answered(true), None);
    }

    #[test]
    fn both_battery_alarms_go_out_critical_and_the_power_saver_balloon_does_not() {
        let (mut app, sent) = low_on_battery();
        app.check_alarms(false);
        app.power.battery.as_mut().unwrap().percent = 2;
        app.check_alarms(false);
        app.check_alarms(true);
        let saver = app.hold_answered(true).expect("the power saver balloon");
        app.notify(saver);
        assert_eq!(
            sent.urgencies(),
            [
                ("Low battery".to_string(), true),
                ("Critical battery".to_string(), true),
                ("Power saver on".to_string(), false),
            ]
        );
    }

    #[test]
    fn a_refused_hold_is_asked_again_and_its_balloon_leaves_power_saver_out() {
        let mut app = PowerApp {
            power: Power {
                lid: false,
                available: true,
                on_battery: true,
                battery: Some(Battery {
                    state: State::Discharging,
                    percent: 8,
                    ..Battery::default()
                }),
                limit: None,
            },
            profiles: profiles::Profiles {
                available: vec!["power-saver".into(), "balanced".into()],
                active: "balanced".into(),
                ..profiles::Profiles::default()
            },
            ..PowerApp::default()
        };
        app.settings.battery_low = 10;
        let saving = app.check_saver();
        assert!(saving);
        assert_eq!(app.check_alarms(saving), None);
        assert_eq!(
            app.waiting.as_ref().map(|w| w.low),
            Some(Some(8)),
            "the low balloon waits"
        );
        assert_eq!(
            app.hold_answered(false),
            Some(low_balloon(8, false)),
            "the low balloon, without power saver"
        );
        assert_eq!(app.saver, alarms::Saver::default(), "unheld");
        let saving = app.check_saver();
        assert!(saving, "the next snapshot asks again");
        assert_eq!(app.check_alarms(saving), None);
        assert_eq!(app.hold_answered(false), None, "no saver balloon");
        assert!(app.check_saver());
        app.check_alarms(true);
        let news = app.hold_answered(true).expect("a balloon");
        assert_eq!(news.title, "Power saver on");
        assert_ne!(app.saver, alarms::Saver::default(), "held");
    }

    #[test]
    fn a_restarted_daemon_is_held_again_unless_the_user_picked_meanwhile() {
        for (active, again) in [("power-saver", true), ("balanced", false)] {
            let mut app = PowerApp {
                power: Power {
                    lid: false,
                    available: true,
                    on_battery: true,
                    battery: Some(Battery {
                        state: State::Discharging,
                        percent: 8,
                        ..Battery::default()
                    }),
                    limit: None,
                },
                profiles: profiles::Profiles {
                    available: vec!["power-saver".into(), "balanced".into()],
                    active: "balanced".into(),
                    owner: ":1.5".into(),
                },
                ..PowerApp::default()
            };
            assert!(app.check_saver());
            app.profiles.active = active.into();
            app.daemon_restarted();
            assert_eq!(app.saver == alarms::Saver::default(), again, "{active}");
            app.profiles.active = "balanced".into();
            assert_eq!(app.check_saver(), again, "{active}");
        }
    }

    /// A wake that shows no window leaves a second instance's handoff for the wake whose raise does.
    #[test]
    fn the_handoff_waits_for_the_wake_that_shows_the_window() {
        let handoff = reprisebus::instance::Handoff {
            token: Some("t".into()),
            by_key: true,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = PowerApp {
            tray: Some(reprisetray::TrayHandle::holding(handoff.clone())),
            msgs: Some(rx),
            hidden: true,
            ..PowerApp::default()
        };
        assert_eq!(app.wake().activate, None);
        tx.send(reprisetray::Rows::clicked(&tray::TrayMsg::OpenProperties))
            .unwrap();
        assert_eq!(app.wake().activate, Some((repriseapp::MAIN, handoff)));
    }

    fn bat(enabled: bool) -> reprisebus::charge::ChargeLimit {
        reprisebus::charge::ChargeLimit {
            device: "/org/freedesktop/UPower/devices/battery_BAT0".into(),
            enabled,
            end: Some(80),
        }
    }

    fn toggled() -> (PowerApp, std::sync::mpsc::Sender<Charged>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = PowerApp {
            power: Power {
                battery: Some(Battery::default()),
                limit: Some(bat(false)),
                ..Power::default()
            },
            ..PowerApp::default()
        };
        app.build(None);
        let s = app.sheet.as_mut().unwrap();
        s.open_tab(sheet::TAB_METER);
        s.sheet.pages[sheet::TAB_METER].set_check(sheet::CHARGE_LIMIT, true);
        let out = s.event(propsheet::Event::Page(
            sheet::TAB_METER,
            form::Event::Changed(sheet::CHARGE_LIMIT),
        ));
        assert!(matches!(out, sheet::Outcome::Charge { on: true, .. }));
        app.charging = Some(rx);
        (app, tx)
    }

    /// The charge limit check as (checked, enabled).
    fn check(app: &PowerApp) -> (bool, bool) {
        match &app.sheet.as_ref().unwrap().sheet.pages[sheet::TAB_METER]
            .item(sheet::CHARGE_LIMIT)
            .unwrap()
            .control
        {
            form::Control::Check {
                checked, enabled, ..
            } => (*checked, *enabled),
            c => panic!("a check box, not {c:?}"),
        }
    }

    #[test]
    fn a_refused_toggle_says_why_and_a_dismissed_prompt_says_nothing() {
        for (failed, said) in [
            (
                Some(Some("Not authorized".to_string())),
                Some("The charge limit could not be changed.\n\nNot authorized"),
            ),
            (Some(None), None),
        ] {
            let (mut app, tx) = toggled();
            assert_eq!(check(&app), (true, false));
            tx.send(Charged {
                limit: Some(bat(false)),
                failed,
            })
            .unwrap();
            app.wake();
            assert!(app.charging.is_none());
            assert_eq!(app.error.shown().map(|b| b.fields.text.as_str()), said);

            assert_eq!(check(&app), (false, true), "back at the known limit, live");
        }
    }

    #[test]
    fn a_rebuild_for_the_icon_keeps_a_running_toggle_grey() {
        let (mut app, _tx) = toggled();
        app.build(Some(None));
        assert!(!check(&app).1);
    }

    /// The Keep Awake checks as (the sheet's, the tray menu's).
    fn awake_checks(app: &PowerApp) -> (Option<bool>, Option<bool>) {
        let sheet = &app.sheet.as_ref().unwrap().sheet.pages[sheet::TAB_SCHEMES];
        let tray = app.tray_state.as_ref().and_then(|t| {
            let row = t.nodes.iter().find(|n| n.label == "Keep Awake");
            row.and_then(|n| n.toggle)
        });
        (sheet.checked(sheet::KEEP_AWAKE), tray)
    }

    #[test]
    fn keep_awake_from_the_sheet_shows_in_the_menu_and_back() {
        let Some(f) = awake::tests::fake() else {
            return;
        };
        let mut app = PowerApp::default();
        app.build(None);
        let s = app.sheet.as_mut().unwrap();
        s.sheet.pages[sheet::TAB_SCHEMES].set_check(sheet::KEEP_AWAKE, true);
        let out = s.event(propsheet::Event::Page(
            sheet::TAB_SCHEMES,
            form::Event::Changed(sheet::KEEP_AWAKE),
        ));
        assert_eq!(out, sheet::Outcome::KeepAwake(true));
        app.switch_awake(&f.me, true);
        assert_eq!(app.awake, Some(7));
        assert_eq!(awake_checks(&app), (Some(true), Some(true)));
        app.switch_awake(&f.me, app.awake.is_none());
        assert_eq!(app.awake, None, "the menu's click gave the cookie back");
        assert_eq!(awake_checks(&app), (Some(false), Some(false)));
        assert_eq!(*f.back.lock().unwrap(), [7]);
        app.awake = Some(7);
        app.sheet = None;
        app.build(None);
        assert_eq!(
            awake_checks(&app).0,
            Some(true),
            "a new sheet shows the held cookie"
        );
    }

    #[test]
    fn a_typed_address_that_names_nothing_says_it_cannot_find_it() {
        let mut app = PowerApp::default();
        let reply = app.outcome(sheet::Outcome::Go("zzz".into()));
        assert!(reply.spawn.is_empty());
        let said = app.error.shown().map(|b| b.fields.text.clone());
        assert_eq!(
            said.as_deref(),
            Some("Cannot find 'zzz'. Check the spelling and try again.")
        );
    }

    #[test]
    fn a_typed_program_target_starts_nothing_and_a_menu_row_or_a_typed_name_starts_it() {
        let target = "program:reprise-network.desktop";
        assert!(super::PowerApp::nav_go(target, true).spawn.is_empty());
        let printers = super::PowerApp::nav_go("Printers", true).spawn;
        assert_eq!(
            printers,
            [vec![std::ffi::OsString::from("reprise-printers")]]
        );
        assert!(!super::PowerApp::nav_go(target, false).spawn.is_empty());
        assert!(
            !super::PowerApp::nav_go("heading:system", true)
                .spawn
                .is_empty()
        );
    }

    #[test]
    fn a_sheet_built_again_for_its_icon_keeps_alarms_asked_for() {
        let mut app = PowerApp::default();
        app.build(None);
        app.sheet.as_mut().unwrap().open_tab(sheet::TAB_ALARMS);
        app.build(Some(None));
        assert_eq!(app.sheet.as_ref().unwrap().wanted(), sheet::TAB_ALARMS);
    }
}
