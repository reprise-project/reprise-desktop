//! reprise-drives: removable drives for the session. Does what `[drives]
//! on_insert` says with plugged-in drives (asks in a balloon, mounts through
//! UDisks2, opens a window, raises the passphrase box for locked ones), offers
//! in a balloon to open a phone or camera plugged in, lists the drives and the
//! phones and cameras gvfs mounted in the Safely Remove Hardware tray menu,
//! warns when the disk of `$HOME` or `/` runs low on space (`space`), and asks
//! in a balloon before a Thunderbolt device is authorized (`thunderbolt`). No
//! main window; the process is autostarted for the session.

#[cfg(test)]
reprisebus::test_session!();

reprisekit::strings!("drives");

mod model;
mod space;
mod thunderbolt;
mod tray;
mod watch;

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use repriseapp::unlock;
use repriseapp::{App, BTN_LEFT, Child, Ctx, Event, PointerInput, Reply, WinId};
use reprisefs::udisks::{ErrorKind, Mounting, Snapshot, Volume};
use reprisekit::access::{ROOT, Tree};
use reprisekit::controls::menu::{
    MenuAction, MenuCtx, MenuItem, MenuKey, MenuTree, PopupMenu, place_popup,
};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::taskbar::Edge;
use reprisekit::tr;

use model::{Act, Arrival, Entry, Target};

/// How long a balloon asking what to do with a new drive or device stays up, longer than an
/// ordinary balloon so a slower user still answers it there and not from the history.
const ASK_STAYS: std::time::Duration = std::time::Duration::from_secs(30);

const FLYOUT: WinId = WinId::named("flyout");
const UNLOCK: WinId = WinId::named("unlock");
const UNLOCK_NEXT: WinId = WinId::named("unlock-next");

struct Flyout {
    at: (i32, i32),
    edge: Edge,
    entries: Vec<Entry>,
    tree: MenuTree,
    menu: Option<PopupMenu>,
    by_key: bool,
}

/// The flyout's rows: a row per drive or device to remove, greyed while it is being removed, else one greyed row saying there is none.
fn menu_tree(entries: &[Entry]) -> MenuTree {
    let rows = match entries {
        [] => vec![MenuItem::entry(tray::nothing_to_remove()).enabled(false)],
        _ => (entries.iter())
            .map(|e| MenuItem::entry(e.label.clone()).enabled(!e.removing))
            .collect(),
    };
    MenuTree::flat(rows)
}

/// Opens the menu with a corner on click point `at`; `edge` is the bar's
/// edge, and `place_popup` flips it where it would leave the output.
fn open_menu(tree: &MenuTree, at: (i32, i32), edge: Edge, cx: &MenuCtx) -> PopupMenu {
    let size = PopupMenu::open(tree, (0, 0), cx, false).rect();
    let corner = match edge {
        Edge::Bottom => (at.0, at.1 - size.height),
        Edge::Top | Edge::Left => at,
        Edge::Right => (at.0 - size.width, at.1),
    };
    let origin = place_popup(corner, (size.width, size.height), cx.within);
    PopupMenu::open(tree, origin, cx, false)
}

/// The call a landed unlock leads to.
#[derive(Debug, PartialEq, Eq)]
enum Unlocked {
    /// The cleartext volume.
    Mount(String),
    /// The container, whose box was cancelled while it unlocked.
    Lock(String),
}

/// A pending safe removal's names, read before the drive goes away.
struct Removing {
    disk: String,
    /// What a refusal no volume answers for names: a drive's one mounted volume, or else the
    /// drive or share.
    named: String,
    /// A share's unmount that drops what is still open on it.
    forced: bool,
    /// The balloon saying that it is still written to, by its tag.
    notice: Option<u32>,
}

/// Forgets the offers that `over` ends and takes their balloons down.
fn end_offers<T>(
    tray: Option<&reprisetray::TrayHandle>,
    offers: &mut HashMap<u32, T>,
    mut over: impl FnMut(&mut T) -> bool,
) {
    for (tag, _) in offers.extract_if(|_, o| over(o)) {
        if let Some(t) = tray {
            t.withdraw(tag);
        }
    }
}

#[derive(Default)]
struct DrivesApp {
    tray: Option<reprisetray::TrayHandle>,
    msgs: Option<Receiver<reprisetray::Msg>>,
    bus: Option<Receiver<watch::Msg>>,
    calls: Option<watch::Calls>,
    snapshot: Option<Snapshot>,
    entries: Vec<Entry>,
    tray_state: Option<reprisetray::Shown>,
    flyout: Option<Flyout>,
    unlock: Option<unlock::Unlock>,
    /// The unlock box's client size at the text size it last heard.
    unlock_size: (i32, i32),
    unlock_queue: VecDeque<String>,
    /// Which of [`UNLOCK`] and [`UNLOCK_NEXT`] the box is in; it changes as a box closes, so
    /// the next maps a window of its own.
    unlock_turn: bool,
    /// Containers with an unlock under way, and whether it is still wanted: one cancelled while
    /// it ran is locked again when it lands.
    unlocking: HashMap<String, bool>,
    /// The mounts under way.
    mounting: usize,
    /// gvfs's mounts, whose phones and cameras get a Safely Remove row, named after
    /// `devices` ([`reprisefs::portable::dress`]).
    shares: Vec<reprisefs::netshare::Share>,
    devices: Vec<reprisefs::portable::Device>,
    /// Whether gvfs listed the devices once: later ones are plugged in.
    devices_listed: bool,
    /// New device balloons by tag, kept for the history while their device stays plugged in.
    device_asks: HashMap<u32, reprisefs::portable::Device>,
    /// The URIs of devices being mounted to open, so a second click starts no second mount.
    device_opening: HashSet<String>,
    removing: HashMap<Target, Removing>,
    /// The balloons not to unplug a drive whose removal ended without an answer, by their tags. The
    /// drive keeps its row, unmounted or not, to be removed again.
    unsure: HashMap<Target, u32>,
    /// "Mounted at" balloons by tag, and whether a snapshot has shown the mount point: the news of
    /// a mount can overtake the snapshot that has it.
    balloons: HashMap<u32, (PathBuf, bool)>,
    /// Ask balloons by tag, kept for the history's buttons, with the volume they named: the next
    /// drive plugged in can get its path.
    asks: HashMap<u32, (Arrival, Volume)>,
    /// Balloons offering to remove a phone or camera anyway, by tag, with its FUSE folder.
    force_asks: HashMap<u32, PathBuf>,
    /// Volumes that get a window once mounted; a container's moves to its
    /// cleartext volume when it unlocks.
    open_after: HashSet<String>,
    next_tag: u32,
    space: Option<Receiver<space::Round>>,
    /// Low disk space balloons by tag, kept for the history's buttons.
    space_asks: HashMap<u32, space::Reading>,
    bolt: Option<(
        Receiver<thunderbolt::Msg>,
        repriseapp::Poster<thunderbolt::Msg>,
    )>,
    /// What boltd knows now, which a pressed button checks its device against.
    bolt_devices: Vec<reprisebus::bolt::Device>,
    bolt_asked: thunderbolt::Asked,
    /// Thunderbolt balloons by tag, kept for the history's buttons while their device waits.
    bolt_asks: HashMap<u32, reprisebus::bolt::Device>,
    /// The uids with a change under way, so a second button for one starts no second prompt.
    bolt_authorizing: HashSet<String>,
}

impl DrivesApp {
    fn snap(&self) -> &Snapshot {
        static EMPTY: Snapshot = Snapshot {
            disks: Vec::new(),
            volumes: Vec::new(),
            filesystems: Vec::new(),
        };
        self.snapshot.as_ref().unwrap_or(&EMPTY)
    }

    fn notify(&self, (summary, body): (String, String)) {
        if let Some(t) = &self.tray {
            t.notify(&summary, &body);
        }
    }

    fn push_state(&mut self) {
        let removing = self.removing.iter().map(|(t, r)| (t, r.disk.as_str()));
        let unsure = |disk: &str| self.unsure.contains_key(&Target::Disk(disk.into()));
        let entries = model::entries(self.snap(), &self.shares, &unsure);
        self.entries = model::with_removing(entries, removing);
        let next = tray::shown(&self.entries);
        if self.tray_state.as_ref() == Some(&next) {
            return;
        }
        if let Some(t) = &self.tray {
            t.set_state(next.clone());
        }
        self.tray_state = Some(next);
    }

    fn snapshot_in(&mut self, s: Snapshot) {
        let arrivals = model::arrivals(self.snapshot.as_ref(), &s);
        let before = self.snapshot.replace(s);
        if let Some(c) = &self.calls {
            for a in arrivals {
                c.arrived(a);
            }
        }
        let snap = self.snapshot.as_ref().expect("just set");
        let was = |v: &str| before.as_ref().and_then(|b| b.volume(v));
        // None too once another drive has the path.
        let still = |v: &str| {
            let now = snap.volume(v)?;
            was(v).is_none_or(|w| now.same_but_label(w)).then_some(now)
        };
        let gone = |v: &str| still(v).is_none_or(|v| v.cleartext.is_some());
        let box_gone = self.unlock.as_ref().is_some_and(|u| gone(&u.volume));
        self.unlock_queue.retain(|v| !gone(v));
        self.open_after.retain(|v| still(v).is_some());
        let pulled = |t: &Target| matches!(t, Target::Disk(d) if snap.disk(d).is_none());
        let done: Vec<u32> = (self.unsure.extract_if(|t, _| pulled(t)))
            .map(|(_, tag)| tag)
            .collect();
        let tray = self.tray.as_ref();
        end_offers(tray, &mut self.asks, |(a, v)| !model::stands(snap, a, v));
        end_offers(tray, &mut self.balloons, |(at, seen)| {
            let shown = snap.volumes.iter().any(|v| v.mounts.contains(at));
            std::mem::replace(seen, shown) && !shown
        });
        if box_gone {
            self.close_unlock();
        }
        for tag in done {
            self.withdraw(Some(tag));
        }
        self.entries_changed();
    }

    /// The tray and an open menu take the new rows. A menu whose drives are no longer the same, in
    /// the same order, closes: a click under way would take the wrong one.
    fn entries_changed(&mut self) {
        self.push_state();
        let Some(f) = self.flyout.as_mut().filter(|f| f.entries != self.entries) else {
            return;
        };
        let targets = |entries: &[Entry]| -> Vec<Target> {
            entries.iter().map(|e| e.target.clone()).collect()
        };
        match targets(&f.entries) == targets(&self.entries) {
            true => {
                f.entries = self.entries.clone();
                f.tree = menu_tree(&f.entries);
                f.menu = None;
            }
            false => self.flyout = None,
        }
    }

    fn tag(&mut self) -> u32 {
        let tag = self.next_tag;
        self.next_tag = self.next_tag.wrapping_add(1);
        tag
    }

    /// `[drives] on_insert` is read at each arrival, so a change applies to the next drive.
    fn arrived(&mut self, a: Arrival) {
        let mode = model::OnInsert::parse(&repriseconf::current().drives_on_insert);
        let volume = a.volume().to_string();
        match model::act(a, mode) {
            Act::Ask(a) => self.ask(a),
            Act::Go { arrival, open } => self.go(arrival, open),
            Act::Nothing => log::info!("{volume} arrived; left alone"),
        }
    }

    /// The "New drive" balloon asking what to do with `a`; none when the drive is gone or in use
    /// by now.
    fn ask(&mut self, a: Arrival) {
        let snap = self.snap();
        let volume = snap.volume(a.volume());
        let Some(v) = volume.filter(|v| model::stands(snap, &a, v)).cloned() else {
            return;
        };
        let name = model::arrival_name(snap, a.volume());
        let b = model::ask_balloon(&name, matches!(a, Arrival::Unlock(_)));
        let tag = self.tag();
        self.asks.insert(tag, (a, v));
        if let Some(t) = &self.tray {
            t.notify_ask(
                &b.summary,
                &b.body,
                tag,
                &b.buttons.each_ref().map(String::as_str),
                ASK_STAYS,
            );
        }
    }

    fn go(&mut self, a: Arrival, open: bool) {
        if open {
            self.open_after.insert(a.volume().to_string());
        }
        match a {
            Arrival::Mount(v) => self.mount(v),
            Arrival::Unlock(v) => self.unlock_queue.push_back(v),
        }
    }

    /// Button `i` of ask balloon `tag`: 0 mounts and opens, 1 mounts. One pressed from the
    /// history does nothing once the drive it named went or is in use.
    fn ask_answered(&mut self, tag: u32, i: usize) {
        let Some((a, v)) = self.asks.remove(&tag) else {
            return;
        };
        self.withdraw(Some(tag));
        if model::stands(self.snap(), &a, &v) {
            self.go(a, i == 0);
        }
    }

    fn space_read(&mut self, round: space::Round) {
        end_offers(self.tray.as_ref(), &mut self.space_asks, |r| {
            round.over.contains(&r.dev)
        });
        for r in round.warn {
            let (summary, body) = space::balloon(&r);
            log::info!("{body}");
            let tag = self.tag();
            if let Some(t) = &self.tray {
                let buttons = space::buttons(&r);
                let buttons: Vec<&str> = buttons.iter().map(String::as_str).collect();
                t.notify_resident(&summary, &body, tag, &buttons);
            }
            self.space_asks.insert(tag, r);
        }
    }

    /// Button `i` of low disk space balloon `tag`: Open opens the disk, Clean Up... opens Disk
    /// Usage on it with Clean Up over it, Empty Recycle Bin asks to empty the bin.
    fn space_answered(&mut self, tag: u32, i: usize) {
        let Some(r) = self.space_asks.get(&tag) else {
            return;
        };
        let mount = r.mount.clone();
        match i {
            space::OPEN => self.open_path(&mount),
            space::CLEAN_UP => {
                let args = [OsStr::new("--cleanup"), mount.as_os_str()];
                self.spawn_with_token("reprise-diskusage", args)
            }
            space::EMPTY_BIN if r.bin => {
                std::thread::spawn(|| {
                    if let Err(e) = reprisebus::tray::empty_recycle_bin() {
                        log::warn!("could not ask to empty the Recycle Bin: {e}");
                    }
                });
            }
            _ => {}
        }
    }

    /// What boltd knows now. While it is off the bus (a restart) the devices asked about stay
    /// asked, so its return brings no second balloon.
    fn bolt_found(&mut self, found: Option<reprisebus::bolt::Found>) {
        let Some(found) = found else {
            self.bolt_devices.clear();
            return;
        };
        self.bolt_devices = found.devices;
        let devices = &self.bolt_devices;
        end_offers(self.tray.as_ref(), &mut self.bolt_asks, |a| {
            !devices.iter().any(|d| d.uid == a.uid && d.waiting())
        });
        for d in self.bolt_asked.feed(&self.bolt_devices) {
            log::info!(
                "Thunderbolt device {} ({}) waits for authorization",
                d.uid,
                reprisefs::names::thunderbolt_label(&d)
            );
            let (summary, body) = thunderbolt::balloon(&d);
            let tag = self.tag();
            self.bolt_asks.insert(tag, d);
            if let Some(t) = &self.tray {
                t.notify_ask(
                    &summary,
                    &body,
                    tag,
                    &thunderbolt::buttons().each_ref().map(String::as_str),
                    ASK_STAYS,
                );
            }
        }
    }

    /// Button `i` of Thunderbolt balloon `tag`. A button pressed from the history acts only while
    /// the device still waits and no change for it is under way. True when a change started.
    fn bolt_answered(&mut self, tag: u32, i: usize) -> bool {
        let Some(asked) = self.bolt_asks.remove(&tag) else {
            return false;
        };
        self.withdraw(Some(tag));
        let Some(change) = thunderbolt::change_for(i) else {
            return false;
        };
        let Some(d) = self
            .bolt_devices
            .iter()
            .find(|d| d.uid == asked.uid && d.waiting())
        else {
            log::info!("Thunderbolt device {} no longer waits", asked.uid);
            return false;
        };
        if !self.bolt_authorizing.insert(d.uid.clone()) {
            log::info!("Thunderbolt device {} is already being authorized", d.uid);
            return false;
        }
        if let Some((_, poster)) = &self.bolt {
            thunderbolt::carry_out(poster, d.clone(), change);
        }
        true
    }

    /// A change on device `uid` finished; a failure is told only while the device is still here.
    fn bolt_done(&mut self, uid: &str, label: &str, result: Result<(), Option<String>>) {
        self.bolt_authorizing.remove(uid);
        match result {
            Ok(()) => log::info!("Thunderbolt device {label} authorized"),
            Err(None) => {}
            Err(Some(why)) if self.bolt_devices.iter().any(|d| d.uid == uid) => {
                self.notify(thunderbolt::failed_balloon(label, &why));
            }
            Err(Some(why)) => log::info!("Thunderbolt device {label} left: {why}"),
        }
    }

    fn unlock_win(&self) -> WinId {
        if self.unlock_turn {
            UNLOCK_NEXT
        } else {
            UNLOCK
        }
    }

    fn close_unlock(&mut self) {
        self.unlock = None;
        self.unlock_turn = !self.unlock_turn;
    }

    fn mount(&mut self, volume: String) {
        if let Some(c) = &self.calls {
            self.mounting += 1;
            c.mount(volume);
        }
    }

    /// Opens the next drive's box once no unlock or mount is under way: either may still bring up a
    /// password box, which would come over a passphrase being typed.
    fn open_unlock(&mut self, ctx: &mut Ctx) {
        if self.unlock.is_some() || !self.unlocking.is_empty() || self.mounting > 0 {
            return;
        }
        let Some(volume) = self.unlock_queue.pop_front() else {
            return;
        };
        let name = model::container_name(self.snap(), &volume);
        self.unlock = Some(unlock::Unlock::open(volume, &name, ctx).armed());
        self.unlock_size = unlock::Unlock::client(ctx);
    }

    fn mounted(&mut self, volume: &str, result: Result<PathBuf, reprisefs::udisks::Error>) {
        let name = self.snap().volume(volume).map_or_else(
            || tr!("removable-disk"),
            |v| model::volume_name(self.snap(), v),
        );
        match result {
            Ok(at) if self.open_after.remove(volume) => self.open_path(&at),
            Ok(at) => {
                let (summary, body) = model::mounted_balloon(&name, &at);
                let tag = self.tag();
                let seen = self.snap().volumes.iter().any(|v| v.mounts.contains(&at));
                self.balloons.insert(tag, (at, seen));
                if let Some(t) = &self.tray {
                    t.notify_resident(&summary, &body, tag, &[]);
                }
            }
            Err(e) => {
                self.open_after.remove(volume);
                if let Some(why) = reprisefs::udisks::mount_failed_text(Mounting::Drive, &e) {
                    log::warn!("mounting {volume}: {e}");
                    self.notify((tr!("mount-failed", name = name.as_str()), why));
                }
            }
        }
    }

    /// The cleartext volume may show up in a snapshot first and close the box.
    fn unlocked(
        &mut self,
        volume: &str,
        result: Result<String, reprisefs::udisks::Error>,
    ) -> Option<Unlocked> {
        let open = self.unlock.as_ref().is_some_and(|u| u.volume == volume);
        let wanted = self.unlocking.remove(volume) != Some(false);
        match result {
            Ok(_) if !wanted => Some(Unlocked::Lock(volume.to_string())),
            Ok(clear) => {
                if open {
                    self.close_unlock();
                }
                if self.open_after.remove(volume) {
                    self.open_after.insert(clear.clone());
                }
                Some(Unlocked::Mount(clear))
            }
            Err(e) if e.kind == ErrorKind::Cancelled => {
                if open {
                    self.close_unlock();
                }
                self.open_after.remove(volume);
                None
            }
            Err(e) => {
                let u = self.unlock.as_mut().filter(|_| open)?;
                log::info!("unlocking {volume}: {e}");
                u.fail(&unlock::failure(&e));
                None
            }
        }
    }

    /// Starts removing `target`: `call` asks for it, false when no answer will come.
    fn begin_removal(
        &mut self,
        target: Target,
        r: Removing,
        call: impl FnOnce(&watch::Calls) -> bool,
    ) {
        if self.calls.as_ref().is_none_or(call) {
            let unsure = self.unsure.remove(&target);
            self.withdraw(unsure);
            self.removing.insert(target, r);
            self.entries_changed();
        }
    }

    /// `target`'s removal has not answered yet: a balloon that stays up until it does says not to
    /// unplug it.
    fn slow(&mut self, target: &Target) {
        let tag = self.tag();
        let Some(r) = self.removing.get_mut(target) else {
            return;
        };
        r.notice = Some(tag);
        let balloon = reprisefs::udisks::writing_balloon(&r.disk);
        self.notify_urgent(balloon, tag);
    }

    /// A balloon that stays up until the user or [`DrivesApp::withdraw`] takes it down.
    fn notify_urgent(&self, (summary, body): (String, String), tag: u32) {
        if let Some(t) = &self.tray {
            t.notify_urgent(
                &summary,
                &body,
                tag,
                reprisekit::trayart::TrayArt::Eject.id(),
            );
        }
    }

    fn withdraw(&self, tag: Option<u32>) {
        if let (Some(tag), Some(t)) = (tag, &self.tray) {
            t.withdraw(tag);
        }
    }

    /// The removal of `target`, which has answered or was given up: its row and its notice go.
    fn end_removal(&mut self, target: &Target) -> Option<Removing> {
        let r = self.removing.remove(target)?;
        self.withdraw(r.notice);
        self.entries_changed();
        Some(r)
    }

    fn removed(&mut self, target: &Target, result: Result<(), reprisefs::udisks::Error>) {
        let Some(r) = self.end_removal(target) else {
            return;
        };
        match result {
            Ok(()) => self.notify(match target {
                Target::Image(_) => reprisefs::udisks::image_balloon(&r.disk),
                Target::Disk(_) | Target::Mount(_) => reprisefs::udisks::safe_balloon(&r.disk),
            }),
            Err(e) => {
                log::info!("removing {}: {e}", r.disk);
                if let Some(text) = reprisefs::udisks::eject_failed_text(&r.named, &e) {
                    let balloon = (tr!("eject-failed", disk = r.disk.as_str()), text);
                    if e.kind == ErrorKind::GaveUp {
                        let tag = self.tag();
                        self.unsure.insert(target.clone(), tag);
                        self.entries_changed();
                        self.notify_urgent(balloon, tag);
                    } else {
                        self.notify(balloon);
                    }
                }
            }
        }
    }

    fn unmounted(&mut self, at: PathBuf, result: Result<(), reprisefs::netshare::Problem>) {
        let Some(r) = self.end_removal(&Target::Mount(at.clone())) else {
            return;
        };
        match result {
            Ok(()) => self.notify(reprisefs::udisks::safe_balloon(&r.disk)),
            Err(e) if !r.forced && e.may_be_in_use() => {
                log::info!("unmounting {}: {e:?}", r.disk);
                let (summary, body) = model::busy_balloon(&r.disk, &r.named);
                let tag = self.tag();
                self.force_asks.insert(tag, at);
                if let Some(t) = &self.tray {
                    t.notify_resident(&summary, &body, tag, &[&tr!("remove-anyway")]);
                }
            }
            Err(e) => {
                log::warn!("unmounting {}: {e:?}", r.disk);
                self.notify(model::eject_problem_balloon(&r.disk, &e));
            }
        }
    }

    /// Takes gvfs's mounts. A Remove Anyway balloon goes with its mount: a later mount at the same
    /// folder needs a fresh failure before it is forced.
    fn shares_changed(&mut self, shares: Vec<reprisefs::netshare::Share>) {
        self.shares = shares;
        reprisefs::portable::dress(&mut self.shares, &self.devices);
        let mounted = &self.shares;
        end_offers(self.tray.as_ref(), &mut self.force_asks, |at| {
            !mounted.iter().any(|s| s.path == *at)
        });
        self.entries_changed();
    }

    /// Remove Anyway on balloon `tag`: unmounts its phone or camera, dropping what is open on it.
    /// A button pressed from the history acts only while the device is still mounted.
    fn remove_anyway(&mut self, tag: u32) {
        let Some(at) = self.force_asks.remove(&tag) else {
            return;
        };
        self.withdraw(Some(tag));
        let target = Target::Mount(at.clone());
        let Some(s) = self.shares.iter().find(|s| s.path == at) else {
            return;
        };
        if self.removing.contains_key(&target) {
            return;
        }
        let r = Removing {
            disk: s.name.clone(),
            named: s.name.clone(),
            forced: true,
            notice: None,
        };
        self.begin_removal(target, r, |c| c.unmount(at, true));
    }

    fn remove(&mut self, entry: &Entry) {
        if self.removing.contains_key(&entry.target) {
            return;
        }
        let snap = self.snap();
        let (name, volumes) = match &entry.target {
            Target::Disk(disk) => {
                let Some(d) = snap.disk(disk) else {
                    return;
                };
                let on = snap.volumes_on(&d.path).into_iter();
                let mounted = on.filter(|v| !v.mounts.is_empty());
                (d.name(), mounted.map(|v| v.name(Some(d))).collect())
            }
            Target::Image(loop_path) => {
                let mounted = model::mounted_in(snap, loop_path);
                let Some(image) = mounted.first().and_then(|v| v.image.as_ref()) else {
                    return;
                };
                let names: Vec<String> = mounted.iter().map(|v| v.name(None)).collect();
                (image.name(), names)
            }
            Target::Mount(at) => {
                let Some(s) = self.shares.iter().find(|s| s.path == *at) else {
                    return;
                };
                let r = Removing {
                    disk: s.name.clone(),
                    named: s.name.clone(),
                    forced: false,
                    notice: None,
                };
                let at = at.clone();
                self.begin_removal(entry.target.clone(), r, |c| c.unmount(at, false));
                return;
            }
        };
        let r = Removing {
            named: match volumes.as_slice() {
                [one] => one.clone(),
                _ => name.clone(),
            },
            disk: name,
            forced: false,
            notice: None,
        };
        let target = entry.target.clone();
        self.begin_removal(target.clone(), r, |c| c.remove(target));
    }

    fn open_folder(&mut self, tag: u32) {
        if let Some((at, _)) = self.balloons.get(&tag) {
            self.open_path(at);
        } else if let Some(d) = self.device_asks.get(&tag) {
            self.open_device(d.uri.clone());
        }
    }

    /// Takes the phones and cameras plugged in. Each new one gets a balloon that opens it, unless
    /// `[drives] on_insert` is "nothing".
    fn devices_changed(&mut self, devices: Vec<reprisefs::portable::Device>) {
        let prev = self.devices_listed.then_some(self.devices.as_slice());
        let new = model::device_arrivals(prev, &devices);
        self.devices = devices;
        self.devices_listed = true;
        reprisefs::portable::dress(&mut self.shares, &self.devices);
        let plugged = &self.devices;
        end_offers(self.tray.as_ref(), &mut self.device_asks, |d| {
            !plugged.iter().any(|p| p.uri == d.uri)
        });
        self.entries_changed();
        let mode = model::OnInsert::parse(&repriseconf::current().drives_on_insert);
        if mode == model::OnInsert::Nothing {
            return;
        }
        for d in new {
            let (summary, body) = model::device_balloon(&d.name);
            let tag = self.tag();
            self.device_asks.insert(tag, d);
            if let Some(t) = &self.tray {
                t.notify_resident(&summary, &body, tag, &[]);
            }
        }
    }

    /// A window on the phone or camera at `uri`, mounted first unless gvfs has it mounted.
    fn open_device(&mut self, uri: String) {
        let joined = reprisefs::portable::with_mounts(&self.devices, &self.shares);
        let Some(d) = joined.iter().find(|d| d.uri == uri) else {
            return;
        };
        match &d.mount {
            Some(at) => self.open_path(at),
            None => {
                if let Some(c) = &self.calls
                    && self.device_opening.insert(uri.clone())
                {
                    c.mount_device(uri);
                }
            }
        }
    }

    fn device_mounted(&mut self, uri: &str, result: Result<PathBuf, reprisefs::netshare::Problem>) {
        self.device_opening.remove(uri);
        match result {
            Ok(at) => self.open_path(&at),
            Err(e) => {
                log::warn!("mounting {uri}: {e:?}");
                let name = (self.devices.iter())
                    .find(|d| d.uri == uri)
                    .map_or(uri, |d| d.name.as_str());
                self.notify(model::open_problem_balloon(name, &e));
            }
        }
    }

    /// A window on `at`, presented with the token a balloon click or button press left.
    fn open_path(&self, at: &Path) {
        let argv = reprisefs::apps::open_argv_for(at);
        self.spawn_with_token(&argv[0], &argv[1..]);
    }

    /// Starts `program` with `args` and the tray's activation token, so its window comes up.
    fn spawn_with_token(
        &self,
        program: impl AsRef<OsStr>,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
    ) {
        let token = self.tray.as_ref().and_then(|t| t.take_activation_token());
        let mut cmd = std::process::Command::new(program.as_ref());
        cmd.args(args);
        reprisebus::instance::Handoff {
            token,
            by_key: false,
        }
        .apply(&mut cmd);
        match cmd.spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(e) => log::warn!("could not start {:?}: {e}", program.as_ref()),
        }
    }

    fn wake(&mut self, ctx: &mut Ctx) -> Reply {
        while let Some(m) = self.bus.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match m {
                watch::Msg::Snapshot(s) => self.snapshot_in(s),
                watch::Msg::Locked(v) => log::info!("{v} arrived under the lock; left alone"),
                watch::Msg::Arrived(a) => self.arrived(a),
                watch::Msg::Mounted { volume, result } => {
                    self.mounting = self.mounting.saturating_sub(1);
                    self.mounted(&volume, result);
                }
                watch::Msg::Unlocked { volume, result } => match self.unlocked(&volume, result) {
                    Some(Unlocked::Mount(clear)) => self.mount(clear),
                    Some(Unlocked::Lock(volume)) => {
                        if let Some(c) = &self.calls {
                            c.lock(volume);
                        }
                    }
                    None => {}
                },
                watch::Msg::Slow(target) => self.slow(&target),
                watch::Msg::Removed { target, result } => self.removed(&target, result),
                watch::Msg::Shares(shares) => self.shares_changed(shares),
                watch::Msg::Devices(devices) => self.devices_changed(devices),
                watch::Msg::Unmounted { at, result } => self.unmounted(at, result),
                watch::Msg::DeviceMounted { uri, result } => self.device_mounted(&uri, result),
            }
        }
        while let Some(round) = self.space.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.space_read(round);
        }
        while let Some(m) = self.bolt.as_ref().and_then(|(rx, _)| rx.try_recv().ok()) {
            match m {
                thunderbolt::Msg::Found(f) => self.bolt_found(f),
                thunderbolt::Msg::Done { uid, label, result } => {
                    self.bolt_done(&uid, &label, result)
                }
            }
        }
        while let Some(raw) = self.msgs.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match tray::translate(raw, &self.entries) {
                Some(tray::TrayMsg::Open(x, y)) => {
                    let entries = self.entries.clone();
                    let tree = menu_tree(&entries);
                    let handoff = self.tray.as_ref().and_then(|t| t.take_handoff());
                    self.flyout = Some(Flyout {
                        at: (x, y),
                        edge: repriseconf::current().taskbar.position,
                        entries,
                        tree,
                        menu: None,
                        by_key: handoff.is_some_and(|h| h.by_key),
                    });
                }
                Some(tray::TrayMsg::Remove(target)) => {
                    if let Some(e) = self.entries.iter().find(|e| e.target == target).cloned() {
                        self.remove(&e);
                    }
                }
                Some(tray::TrayMsg::Balloon(tag)) => self.open_folder(tag),
                Some(tray::TrayMsg::Button(tag, i)) if self.space_asks.contains_key(&tag) => {
                    self.space_answered(tag, i)
                }
                Some(tray::TrayMsg::Button(tag, i)) if self.bolt_asks.contains_key(&tag) => {
                    self.bolt_answered(tag, i);
                }
                Some(tray::TrayMsg::Button(tag, _)) if self.force_asks.contains_key(&tag) => {
                    self.remove_anyway(tag)
                }
                Some(tray::TrayMsg::Button(tag, i)) => self.ask_answered(tag, i),
                _ => {}
            }
        }
        if let Some(u) = self.unlock.as_mut() {
            u.land_icon(ctx);
        }
        self.open_unlock(ctx);
        Reply::redraw_all()
    }

    fn menu<'a>(f: &'a mut Flyout, ctx: &Ctx) -> &'a mut PopupMenu {
        let cx = MenuCtx {
            text: &ctx.text,
            theme: &ctx.theme,
            px: ctx.theme.fonts.size_px,
            within: Rect::new(0, 0, ctx.size.0, ctx.size.1),
        };
        f.menu
            .get_or_insert_with(|| open_menu(&f.tree, ctx.anchor(), f.edge, &cx))
    }

    fn flyout_event(&mut self, ev: Event, ctx: &Ctx) -> Reply {
        let Some(f) = self.flyout.as_mut() else {
            return Reply::none();
        };
        let cx = MenuCtx {
            text: &ctx.text,
            theme: &ctx.theme,
            px: ctx.theme.fonts.size_px,
            within: Rect::new(0, 0, ctx.size.0, ctx.size.1),
        };
        // A new output size moves the click point: the menu opens again from it.
        if ev == Event::Resized {
            f.menu = None;
        }
        Self::menu(f, ctx);
        let Some(menu) = f.menu.as_mut() else {
            return Reply::none();
        };
        let action = match ev {
            Event::Pointer(PointerInput::Motion { x, y }) => {
                if menu.motion(&f.tree, x, y, &cx) {
                    MenuAction::Redraw
                } else {
                    MenuAction::None
                }
            }
            Event::Pointer(PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                ..
            }) => menu.click(&f.tree, x, y, &cx),
            Event::Pointer(PointerInput::Press { x, y, .. }) if !menu.contains(x, y) => {
                MenuAction::Close
            }
            Event::Key(k) => match MenuKey::from_keysym(k.sym, k.utf8.as_deref()) {
                Some(key) => menu.key(&f.tree, key, &cx),
                None => MenuAction::None,
            },
            Event::CloseRequest | Event::Focus(false) => MenuAction::Close,
            _ => MenuAction::None,
        };
        match action {
            MenuAction::None => Reply::none(),
            MenuAction::Redraw => Reply::redraw(),
            MenuAction::Close => {
                self.flyout = None;
                Reply::redraw()
            }
            MenuAction::Chosen(path) => {
                let entry = path.first().and_then(|&i| f.entries.get(i)).cloned();
                self.flyout = None;
                if let Some(e) = entry {
                    self.remove(&e);
                }
                Reply::redraw()
            }
        }
    }

    fn unlock_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(u) = self.unlock.as_mut() else {
            return Reply::none();
        };
        match u.input(ev, ctx) {
            unlock::Outcome::None => Reply::none(),
            unlock::Outcome::Redraw => Reply::redraw(),
            unlock::Outcome::Cancel => {
                self.open_after.remove(&u.volume);
                if let Some(wanted) = self.unlocking.get_mut(&u.volume) {
                    *wanted = false;
                    std::thread::spawn(reprisebus::polkit::withdraw_alone);
                }
                self.close_unlock();
                self.open_unlock(ctx);
                Reply::redraw_all()
            }
            unlock::Outcome::Submit(pass) => {
                self.unlocking.insert(u.volume.clone(), true);
                if let Some(c) = &self.calls {
                    c.unlock(u.volume.clone(), pass);
                }
                Reply::redraw()
            }
        }
    }
}

impl App for DrivesApp {
    fn title(&self) -> String {
        tray::tip().into()
    }

    fn app_id(&self) -> String {
        "reprise.drives".into()
    }

    fn initial_size(&self) -> (i32, i32) {
        unlock::CLIENT
    }

    fn children(&self) -> Vec<Child> {
        self.unlock
            .iter()
            .map(|_| Child {
                id: self.unlock_win(),
                title: unlock::title(),
                size: self.unlock_size,
                fixed: true,
                modal: false,
            })
            .collect()
    }

    fn start(&mut self, waker: repriseapp::Waker) -> repriseapp::Start {
        // The tray first: it owns the bus name, so a second instance exits here.
        match tray::start(waker.clone()).or_exit(true) {
            Ok(Some((t, msgs))) => {
                self.tray = Some(t);
                self.msgs = Some(msgs);
            }
            Ok(None) => {}
            Err(code) => return repriseapp::Start::Exit(code),
        }
        let (poster, rx) = repriseapp::Poster::channel(waker.clone());
        space::watch(poster);
        self.space = Some(rx);
        self.bolt = Some(thunderbolt::watch(waker.clone()));
        let (rx, calls) = watch::watch(waker);
        self.bus = Some(rx);
        self.calls = Some(calls);
        repriseapp::Start::Continue
    }

    fn event(&mut self, win: WinId, ev: Event, ctx: &mut Ctx) -> Reply {
        match (win, ev) {
            (_, Event::Wake) => self.wake(ctx),
            (FLYOUT, ev) => self.flyout_event(ev, ctx),
            (w, ev) if w == self.unlock_win() => {
                if ev == Event::Resized {
                    self.unlock_size = unlock::Unlock::client(ctx);
                }
                // A paste key the box's wait refuses asks for no clipboard.
                let field = (self.unlock.as_ref())
                    .filter(|u| u.form.arm_open(std::time::Instant::now()))
                    .and_then(|u| u.form.focused_edit());
                let clip = repriseapp::keys::form_clipboard(field, &ev);
                self.unlock_event(ev, ctx).with_clipboard(clip)
            }
            _ => Reply::none(),
        }
    }

    fn draw(&mut self, win: WinId, c: &mut Canvas, ctx: &Ctx) {
        match win {
            FLYOUT => {
                let Some(f) = self.flyout.as_mut() else {
                    return;
                };
                let menu = Self::menu(f, ctx);
                menu.draw(c, &ctx.theme, &ctx.text, false);
            }
            w if w == self.unlock_win() => {
                if let Some(u) = &mut self.unlock {
                    u.set_caps_lock(repriseapp::caps_lock());
                    u.draw(c, ctx);
                }
            }
            _ => {}
        }
    }
}

impl repriseapp::Extended for DrivesApp {
    fn hidden(&self) -> bool {
        true
    }

    fn holds_back(&mut self, win: WinId, ev: &Event) -> bool {
        let unlock = self.unlock_win();
        let u = self.unlock.as_mut().filter(|_| win == unlock);
        u.is_some_and(|u| repriseapp::keys::form_holds_back(&mut u.form, ev))
    }

    fn flyout(&self) -> Option<repriseapp::Flyout> {
        self.flyout.as_ref().map(|f| repriseapp::Flyout {
            id: FLYOUT,
            at: f.at,
            title: tray::tip().to_string(),
            panel: None,
            by_key: f.by_key,
        })
    }

    fn reader_form(&mut self, win: WinId) -> Option<repriseapp::ReaderForm<'_>> {
        if win != self.unlock_win() {
            return None;
        }
        let u = self.unlock.as_mut()?;
        let form = repriseapp::DropForm {
            form: &mut u.form,
            px: None,
        };
        Some(repriseapp::ReaderForm::Form(form))
    }

    fn access(&mut self, win: WinId, tree: &mut Tree, ctx: &Ctx) {
        match win {
            FLYOUT => {
                if let Some(f) = self.flyout.as_mut() {
                    let focus = Self::menu(f, ctx).access(tree, ROOT, "menu");
                    tree.set_focus(focus);
                }
            }
            w if w == self.unlock_win() => {
                if let Some(u) = &self.unlock {
                    u.access(tree, ctx);
                }
            }
            _ => {}
        }
    }
}

/// Runs the program; `args` are the command line after the program's name.
pub fn main(args: Vec<std::ffi::OsString>) {
    repriseapp::applet_main(&args, |_| DrivesApp::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::{FontConfig, Theme};

    fn test_ctx(text_size: u32) -> Ctx {
        let theme = Theme::default();
        Ctx::new(
            theme.with_text_size(text_size),
            TextRenderer::load(&theme.fonts).into(),
            reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                "test",
                &[],
            )),
            repriseapp::Waker::noop(),
        )
        .with_size(unlock::CLIENT)
        .with_text_size(text_size)
    }

    fn recorded() -> (DrivesApp, reprisetray::Sent) {
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let app = DrivesApp {
            tray: Some(tray),
            ..DrivesApp::default()
        };
        (app, sent)
    }

    /// A snapshot of one stick with volume "sdb1".
    fn stick(v: Volume) -> Snapshot {
        Snapshot {
            disks: vec![reprisefs::udisks::Disk {
                path: "stick".into(),
                removable: true,
                ..Default::default()
            }],
            volumes: vec![Volume {
                path: "sdb1".into(),
                disk: Some("stick".into()),
                ..v
            }],
            filesystems: Vec::new(),
        }
    }

    fn plain(uuid: &str, at: Option<&str>) -> Snapshot {
        stick(Volume {
            uuid: uuid.into(),
            filesystem: true,
            mounts: at.map(PathBuf::from).into_iter().collect(),
            ..Volume::default()
        })
    }

    fn locked(uuid: &str, cleartext: Option<&str>) -> Snapshot {
        stick(Volume {
            uuid: uuid.into(),
            encrypted: true,
            cleartext: cleartext.map(str::to_string),
            ..Volume::default()
        })
    }

    fn dock() -> reprisebus::bolt::Device {
        reprisebus::bolt::Device {
            path: "/org/freedesktop/bolt/devices/dock".into(),
            uid: "dock".into(),
            name: "Dock".into(),
            vendor: "Acme".into(),
            status: reprisebus::bolt::Status::Connected,
            stored: false,
            auto: false,
        }
    }

    #[test]
    fn a_new_drive_balloon_goes_with_its_drive_and_its_button_leaves_the_next_drive_alone() {
        use reprisetray::Seen;
        let mount = || Arrival::Mount("sdb1".into());
        let unlock = || Arrival::Unlock("sdb1".into());
        for (what, asked, a, next) in [
            ("pulled", plain("A", None), mount(), Snapshot::default()),
            ("another", plain("A", None), mount(), plain("B", None)),
            (
                "mounted",
                plain("A", None),
                mount(),
                plain("A", Some("/m/A")),
            ),
            ("another", locked("A", None), unlock(), locked("B", None)),
            (
                "unlocked",
                locked("A", None),
                unlock(),
                locked("A", Some("dm-0")),
            ),
        ] {
            let (mut app, sent) = recorded();
            app.snapshot_in(asked.clone());
            app.ask(a.clone());
            app.snapshot_in(asked);
            let up = sent.stream();
            assert!(
                !up.iter().any(|s| matches!(s, Seen::Withdrawn(_))),
                "{what}"
            );
            app.snapshot_in(next);
            assert!(sent.stream().contains(&Seen::Withdrawn(0)), "{what}");
            app.ask_answered(0, 0);
            assert!(
                app.open_after.is_empty() && app.unlock_queue.is_empty(),
                "{what}"
            );

            app.ask(a);
            let asks_again = what == "another";
            assert_eq!(!sent.stream().is_empty(), asks_again, "{what}");
            if asks_again {
                app.ask_answered(1, 0);
                assert!(app.open_after.contains("sdb1"), "its own balloon does act");
            }
        }
    }

    #[test]
    fn a_balloon_that_was_answered_leaves_the_history() {
        use reprisetray::Seen;
        type Step = fn(&mut DrivesApp);
        let cases: [(&str, Step, Step); 3] = [
            (
                "new drive",
                |app| {
                    app.snapshot_in(plain("A", None));
                    app.ask(Arrival::Mount("sdb1".into()));
                },
                |app| app.ask_answered(0, 1),
            ),
            (
                "Thunderbolt",
                |app| {
                    app.bolt_found(Some(reprisebus::bolt::Found {
                        domains: 1,
                        devices: vec![dock()],
                    }));
                },
                |app| assert!(!app.bolt_answered(0, 2), "Ignore"),
            ),
            (
                "Remove Anyway",
                |app| {
                    let at = PathBuf::from("/run/user/1000/gvfs/mtp:host=Pixel");
                    let r = Removing {
                        disk: "Pixel 9".into(),
                        named: "Pixel 9".into(),
                        forced: false,
                        notice: None,
                    };
                    app.removing.insert(Target::Mount(at.clone()), r);
                    let busy = reprisefs::netshare::Problem::Other("busy".into());
                    app.unmounted(at, Err(busy));
                },
                |app| app.remove_anyway(0),
            ),
        ];
        for (what, ask, answer) in cases {
            let (mut app, sent) = recorded();
            ask(&mut app);
            // Only a resident one can be withdrawn after a press.
            let asked = sent.stream();
            assert!(matches!(asked.last(), Some(Seen::Resident(_))), "{what}");
            answer(&mut app);
            assert_eq!(sent.stream(), [Seen::Withdrawn(0)], "{what}");
        }
    }

    #[test]
    fn a_mounted_balloon_goes_once_a_mount_that_was_listed_is_not() {
        use reprisetray::Seen;
        let gone = |sent: &reprisetray::Sent| sent.stream().contains(&Seen::Withdrawn(0));
        for listed_first in [false, true] {
            let (mut app, sent) = recorded();
            app.snapshot_in(plain("A", listed_first.then_some("/m/A")));
            app.mounted("sdb1", Ok("/m/A".into()));
            assert!(matches!(sent.stream()[..], [.., Seen::Resident(_)]));
            if !listed_first {
                app.snapshot_in(plain("A", None));
                assert!(!gone(&sent), "read before the mount");
                app.snapshot_in(plain("A", Some("/m/A")));
            }
            assert!(!gone(&sent));
            app.snapshot_in(plain("A", None));
            assert!(gone(&sent), "listed first: {listed_first}");
            assert!(app.balloons.is_empty());
        }
    }

    #[test]
    fn a_low_space_balloon_goes_once_its_disk_has_room_again() {
        use reprisetray::Seen;
        let (mut app, sent) = recorded();
        let disk = |dev| space::Reading {
            dev,
            mount: "/".into(),
            free: 0,
            total: 100 << 30,
            bin: false,
        };
        app.space_read(space::Round {
            warn: vec![disk(1), disk(2)],
            over: Vec::new(),
        });
        assert_eq!(app.space_asks.len(), 2);
        let stays = |s: &Seen| matches!(s, Seen::Resident(_));
        let shown = sent.stream();
        assert_eq!(shown.len(), 2);
        assert!(shown.iter().all(stays), "a click leaves it to the withdraw");
        let first = *(app.space_asks.iter())
            .find(|(_, r)| r.dev == 1)
            .map(|(tag, _)| tag)
            .unwrap();
        app.space_read(space::Round {
            warn: Vec::new(),
            over: vec![1],
        });
        assert_eq!(sent.stream(), [Seen::Withdrawn(first)]);
        let left: Vec<u64> = app.space_asks.values().map(|r| r.dev).collect();
        assert_eq!(left, [2]);
    }

    #[test]
    fn a_removal_greys_its_row_until_it_ends_and_a_slow_one_says_not_to_unplug() {
        use reprisefs::udisks::{Disk, Error};
        use reprisetray::Seen;
        let (mut app, sent) = recorded();
        let snap = |mounted: bool| Snapshot {
            disks: vec![Disk {
                path: "stick".into(),
                vendor: "Kingston".into(),
                model: "DataTraveler".into(),
                removable: true,
                ..Disk::default()
            }],
            volumes: vec![Volume {
                path: "sdb1".into(),
                disk: Some("stick".into()),
                label: Some("PHOTOS".into()),
                filesystem: true,
                mounts: match mounted {
                    true => vec!["/run/media/u/PHOTOS".into()],
                    false => Vec::new(),
                },
                ..Volume::default()
            }],
            filesystems: Vec::new(),
        };
        let row = |app: &DrivesApp| {
            let shown = tray::shown(&app.entries);
            let node = &shown.nodes[0];
            (node.label.clone(), node.enabled, shown.active)
        };
        let balloons = |sent: &reprisetray::Sent| -> Vec<Seen> {
            let seen = sent.stream().into_iter();
            seen.filter(|s| !matches!(s, Seen::State(_))).collect()
        };
        let stick = Target::Disk("stick".into());
        let ready = "Safely remove Kingston DataTraveler - PHOTOS";
        let going = ("Removing Kingston DataTraveler...".into(), false, true);
        app.snapshot_in(snap(true));
        assert_eq!(row(&app), (ready.into(), true, true));

        let (clicks, rx) = std::sync::mpsc::channel();
        app.msgs = Some(rx);
        clicks.send(reprisetray::Msg::Activate(5, 6)).unwrap();
        app.wake(&mut test_ctx(100));
        let entry = app.entries[0].clone();
        app.remove(&entry);
        assert_eq!(row(&app), going);
        let f = app.flyout.as_ref().expect("the open menu stays");
        assert!(f.entries[0].removing, "and shows the removal");
        app.slow(&stick);
        app.snapshot_in(snap(false));
        assert_eq!(row(&app), going, "unmounted, but still written to");
        let notice = "Writing to Kingston DataTraveler".to_string();
        assert_eq!(balloons(&sent), [Seen::Resident(notice.clone())]);
        app.removed(&stick, Ok(()));
        assert_eq!(
            row(&app),
            ("No drive or device to remove".into(), false, false)
        );
        let safe = Seen::Balloon("Safe To Remove Hardware".into());
        assert_eq!(balloons(&sent), [Seen::Withdrawn(0), safe]);

        app.snapshot_in(snap(true));
        let error = |kind| Error {
            kind,
            message: String::new(),
            came_off: Vec::new(),
            stuck: None,
        };
        let failed = Seen::Balloon("Problem Ejecting Kingston DataTraveler".into());
        for (kind, told) in [
            (ErrorKind::Busy, vec![failed]),
            (ErrorKind::Cancelled, Vec::new()),
        ] {
            app.remove(&entry);
            app.slow(&stick);
            let tag = app.removing[&stick].notice.expect("a notice");
            app.removed(&stick, Err(error(kind)));
            assert_eq!(row(&app), (ready.into(), true, true));
            let mut seen = vec![Seen::Resident(notice.clone()), Seen::Withdrawn(tag)];
            seen.extend(told);
            assert_eq!(balloons(&sent), seen);
        }

        app.remove(&entry);
        app.slow(&stick);
        app.removed(&stick, Err(error(ErrorKind::GaveUp)));
        let unsure = "Problem Ejecting Kingston DataTraveler".to_string();
        assert_eq!(
            sent.urgencies(),
            [(notice.clone(), true), (unsure, true)],
            "data may still be written, so the notice is followed by another that stays"
        );
        let tag = app.unsure[&stick];
        app.snapshot_in(snap(false));
        let again = "Safely remove Kingston DataTraveler";
        assert_eq!(
            row(&app),
            (again.into(), true, true),
            "unmounted, but not known to be done"
        );
        let entry = app.entries[0].clone();
        app.remove(&entry);
        assert_eq!(row(&app), going);
        assert_eq!(balloons(&sent), [Seen::Withdrawn(tag)], "asked again");

        app.removed(&stick, Err(error(ErrorKind::GaveUp)));
        assert_eq!(row(&app), (again.into(), true, true), "at once");
        balloons(&sent);
        let tag = app.unsure[&stick];
        app.snapshot_in(Snapshot::default());
        assert_eq!(
            balloons(&sent),
            [Seen::Withdrawn(tag)],
            "the drive was pulled"
        );
        assert!(app.entries.is_empty());
    }

    #[test]
    fn a_device_that_will_not_unmount_offers_remove_anyway_whatever_the_language() {
        use reprisefs::netshare::Problem;
        let mut app = DrivesApp::default();
        let at = PathBuf::from("/run/user/1000/gvfs/mtp:host=Pixel");
        let mut fail = |forced: bool, problem: Problem| {
            let r = Removing {
                disk: "Pixel 9".into(),
                named: "Pixel 9".into(),
                forced,
                notice: None,
            };
            app.removing.insert(Target::Mount(at.clone()), r);
            app.unmounted(at.clone(), Err(problem));
            app.force_asks.len()
        };
        let german = || Problem::Other("Gerät oder Ressource belegt".into());
        assert_eq!(fail(false, german()), 1);
        assert_eq!(fail(false, Problem::NoGio), 1, "no gio offers nothing");
        assert_eq!(fail(false, Problem::NoAnswer), 1, "nor a silent server");
        assert_eq!(fail(true, german()), 1, "nor a forced unmount");
    }

    #[test]
    fn a_device_plugged_in_after_the_first_list_keeps_a_balloon_while_plugged_in() {
        let pixel = reprisefs::portable::Device {
            name: "Pixel 9".into(),
            kind: reprisefs::places::Gadget::Phone,
            uri: "mtp://Pixel/".into(),
            mount: None,
        };
        let (mut app, sent) = recorded();
        app.devices_changed(vec![pixel.clone()]);
        assert!(app.device_asks.is_empty(), "plugged in before the session");
        app.devices_changed(Vec::new());
        app.devices_changed(vec![pixel.clone()]);
        assert_eq!(app.device_asks.values().collect::<Vec<_>>(), [&pixel]);
        let up = reprisetray::Seen::Resident("New device: Pixel 9".into());
        assert_eq!(sent.stream().last(), Some(&up));
        app.devices_changed(Vec::new());
        assert!(app.device_asks.is_empty(), "unplugged");
        assert_eq!(sent.stream(), [reprisetray::Seen::Withdrawn(0)]);
    }

    #[test]
    fn an_unmounted_device_drops_its_remove_anyway_button() {
        let at = PathBuf::from("/run/user/1000/gvfs/mtp:host=Pixel");
        let share = reprisefs::netshare::Share {
            name: "Pixel 9".into(),
            icon: "phone".into(),
            path: at.clone(),
            backend: "mtp".into(),
            host: "Pixel".into(),
        };
        let (mut app, sent) = recorded();
        app.shares_changed(vec![share.clone()]);
        app.force_asks.insert(3, at.clone());
        app.shares_changed(vec![share.clone()]);
        assert_eq!(app.force_asks.len(), 1, "still mounted");
        app.shares_changed(Vec::new());
        assert!(sent.stream().contains(&reprisetray::Seen::Withdrawn(3)));
        app.shares_changed(vec![share]);
        assert!(
            app.force_asks.is_empty(),
            "the mount came back; the old button forces nothing"
        );
        app.remove_anyway(3);
        assert!(app.removing.is_empty());
    }

    #[test]
    fn a_device_being_authorized_takes_no_second_change_until_the_first_ends() {
        use reprisebus::bolt::{Device, Found, Status};
        let dock = dock();
        let (mut app, sent) = recorded();
        let found = |devices: Vec<Device>| {
            Some(Found {
                domains: 1,
                devices,
            })
        };
        app.bolt_found(found(vec![dock.clone()]));
        app.bolt_found(None);
        app.bolt_found(found(vec![dock.clone()]));
        assert_eq!(
            app.bolt_asks.len(),
            1,
            "a boltd restart asks no second time"
        );
        app.bolt_asks.insert(7, dock.clone());
        let first = *app.bolt_asks.keys().find(|&&t| t != 7).unwrap();
        assert!(app.bolt_answered(first, thunderbolt::AUTHORIZE_ONCE));
        assert!(
            !app.bolt_answered(7, thunderbolt::AUTHORIZE_ONCE),
            "the history entry while the first change runs"
        );
        app.bolt_done("dock", "Acme Dock", Err(None));
        app.bolt_asks.insert(8, dock.clone());
        assert!(app.bolt_answered(8, thunderbolt::ALWAYS));
        let authorized = Device {
            status: Status::Authorized,
            ..dock
        };
        app.bolt_asks.insert(9, authorized.clone());
        sent.stream();
        app.bolt_found(found(vec![authorized]));
        assert_eq!(sent.stream(), [reprisetray::Seen::Withdrawn(9)]);
        assert!(
            app.bolt_asks.is_empty(),
            "a device that stopped waiting drops its balloons"
        );
    }

    #[test]
    fn a_new_drive_balloon_asks_to_stay_up_for_30_seconds() {
        let (mut app, sent) = recorded();
        app.snapshot = Some(locked("A", None));
        app.ask(Arrival::Unlock("sdb1".into()));
        app.snapshot = Some(plain("A", None));
        app.ask(Arrival::Mount("sdb1".into()));
        let expires: Vec<_> = sent.balloons().into_iter().map(|(_, e)| e).collect();
        assert_eq!(expires, [Some(std::time::Duration::from_secs(30)); 2]);
    }

    #[test]
    fn a_thunderbolt_balloon_asks_to_stay_up_for_30_seconds() {
        use reprisebus::bolt::Found;
        let (tray, sent) = reprisetray::TrayHandle::recording();
        let mut app = DrivesApp {
            tray: Some(tray),
            ..DrivesApp::default()
        };
        app.bolt_found(Some(Found {
            domains: 1,
            devices: vec![dock()],
        }));
        let expires: Vec<_> = sent.balloons().into_iter().map(|(_, e)| e).collect();
        assert_eq!(expires, [Some(std::time::Duration::from_secs(30))]);
    }

    #[test]
    fn the_unlock_box_resizes_when_the_text_size_changes() {
        let mut app = DrivesApp::default();
        let mut ctx = test_ctx(100);
        app.unlock_queue
            .push_back("/org/freedesktop/UDisks2/block_devices/sdc".into());
        app.open_unlock(&mut ctx);
        assert_eq!(app.children()[0].size, unlock::CLIENT);
        let mut ctx = test_ctx(200);
        let _ = app.event(UNLOCK, Event::Resized, &mut ctx);
        assert_eq!(
            app.children()[0].size,
            (2 * unlock::CLIENT.0, 2 * unlock::CLIENT.1)
        );
        let fresh = unlock::Unlock::open("sdc".into(), "Removable Disk", &mut ctx);
        let u = app.unlock.as_ref().expect("the box stays up");
        assert_eq!(
            u.form.item("message").map(|i| &i.control),
            fresh.form.item("message").map(|i| &i.control),
            "the message wraps as a box opened at 200% wraps it"
        );
    }

    fn ctrl_v() -> Event {
        let sym = u32::from(b'v');
        Event::Key(repriseapp::KeyInput {
            sym,
            utf8: None,
            mods: repriseapp::Mods {
                ctrl: true,
                ..Default::default()
            },
            edit: reprisekit::textedit::key_for(sym, true, false, None),
        })
    }

    fn enter() -> Event {
        Event::Key(repriseapp::KeyInput {
            sym: reprisekit::textedit::keysym::RETURN,
            utf8: None,
            mods: Default::default(),
            edit: None,
        })
    }

    #[test]
    fn enter_right_after_a_plugged_in_drive_s_box_opens_submits_nothing() {
        let sdc = "/org/freedesktop/UDisks2/block_devices/sdc";
        let mut app = DrivesApp::default();
        let mut ctx = test_ctx(100);
        app.go(Arrival::Unlock(sdc.into()), true);
        app.open_unlock(&mut ctx);
        let win = app.unlock_win();
        let _ = app.event(win, Event::Focus(true), &mut ctx);
        let _ = app.event(win, Event::Pasted("secret".into()), &mut ctx);
        let _ = app.event(win, enter(), &mut ctx);
        assert!(app.unlocking.is_empty(), "no unlock was asked for");
        let u = app.unlock.as_ref().unwrap();
        assert_eq!(u.form.edit_text("passphrase"), "", "the paste never lands");
    }

    #[test]
    fn a_passphrase_box_goes_when_another_drive_takes_the_path() {
        let mut app = DrivesApp::default();
        app.snapshot_in(locked("A", None));
        app.go(Arrival::Unlock("sdb1".into()), true);
        app.open_unlock(&mut test_ctx(100));
        app.snapshot_in(locked("A", None));
        assert!(app.unlock.is_some() && app.open_after.contains("sdb1"));
        app.snapshot_in(locked("B", None));
        assert!(app.unlock.is_none() && app.open_after.is_empty());
    }

    #[test]
    fn a_cancel_while_the_unlock_runs_leaves_the_drive_locked_and_unopened() {
        let sdc = "/org/freedesktop/UDisks2/block_devices/sdc";
        let clear = "/org/freedesktop/UDisks2/block_devices/dm_2d0";
        let mut app = DrivesApp::default();
        let mut ctx = test_ctx(100);
        app.go(Arrival::Unlock(sdc.into()), true);
        app.open_unlock(&mut ctx);
        let armed = std::time::Instant::now() - reprisekit::controls::form::CONSENT_ARM;
        app.unlock.as_mut().unwrap().form.consent_focused(armed);
        let win = app.unlock_win();
        let _ = app.event(win, ctrl_v(), &mut ctx);
        let _ = app.event(win, Event::Pasted("secret".into()), &mut ctx);
        let _ = app.event(win, enter(), &mut ctx);
        let _ = app.event(win, Event::CloseRequest, &mut ctx);
        assert!(app.unlock.is_none());
        assert_eq!(
            app.unlocked(sdc, Ok(clear.into())),
            Some(Unlocked::Lock(sdc.into())),
            "the container is locked again, not mounted"
        );
        assert!(app.open_after.is_empty(), "no window waits for a mount");
    }

    #[test]
    fn an_unlock_that_lands_with_its_box_up_mounts_and_opens() {
        let sdc = "/org/freedesktop/UDisks2/block_devices/sdc";
        let clear = "/org/freedesktop/UDisks2/block_devices/dm_2d0";
        let mut app = DrivesApp::default();
        let mut ctx = test_ctx(100);
        app.go(Arrival::Unlock(sdc.into()), true);
        app.open_unlock(&mut ctx);
        let armed = std::time::Instant::now() - reprisekit::controls::form::CONSENT_ARM;
        app.unlock.as_mut().unwrap().form.consent_focused(armed);
        let win = app.unlock_win();
        let _ = app.event(win, ctrl_v(), &mut ctx);
        let _ = app.event(win, Event::Pasted("secret".into()), &mut ctx);
        let _ = app.event(win, enter(), &mut ctx);
        assert_eq!(
            app.unlocked(sdc, Ok(clear.into())),
            Some(Unlocked::Mount(clear.into()))
        );
        assert!(app.open_after.contains(clear));
    }

    #[test]
    fn the_next_unlock_box_comes_up_in_a_window_of_its_own_when_one_is_cancelled() {
        let sdc = "/org/freedesktop/UDisks2/block_devices/sdc";
        let sdd = "/org/freedesktop/UDisks2/block_devices/sdd";
        let mut app = DrivesApp::default();
        let mut ctx = test_ctx(100);
        app.unlock_queue.extend([sdc.to_string(), sdd.to_string()]);
        app.open_unlock(&mut ctx);
        let first = app.unlock_win();
        let _ = app.event(first, Event::CloseRequest, &mut ctx);
        assert_eq!(app.unlock.as_ref().map(|u| u.volume.as_str()), Some(sdd));
        let next = app.children();
        assert_eq!(next.len(), 1);
        assert_ne!(next[0].id, first);
        let _ = app.event(first, Event::CloseRequest, &mut ctx);
        assert!(
            app.unlock.is_some(),
            "a late event on the first window misses the second box"
        );
    }

    #[test]
    fn the_next_unlock_box_waits_for_the_unlock_and_the_mount_under_way() {
        let sdc = "/org/freedesktop/UDisks2/block_devices/sdc";
        let sdd = "/org/freedesktop/UDisks2/block_devices/sdd";
        let clear = "/org/freedesktop/UDisks2/block_devices/dm_2d0";
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = DrivesApp {
            bus: Some(rx),
            ..Default::default()
        };
        let mut ctx = test_ctx(100);
        app.unlock_queue.extend([sdc.to_string(), sdd.to_string()]);
        app.open_unlock(&mut ctx);
        app.unlocking.insert(sdc.into(), true);
        let win = app.unlock_win();
        let _ = app.event(win, Event::CloseRequest, &mut ctx);
        assert!(app.unlock.is_none(), "the cancelled unlock still runs");
        app.mounting = 1;
        tx.send(watch::Msg::Unlocked {
            volume: sdc.into(),
            result: Ok(clear.into()),
        })
        .unwrap();
        app.wake(&mut ctx);
        assert!(app.unlock.is_none(), "a mount still runs");
        tx.send(watch::Msg::Mounted {
            volume: clear.into(),
            result: Ok("/run/media/clear".into()),
        })
        .unwrap();
        app.wake(&mut ctx);
        assert_eq!(app.unlock.as_ref().map(|u| u.volume.as_str()), Some(sdd));
    }

    #[test]
    fn the_menu_opens_up_and_left_of_the_click() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cx = MenuCtx {
            text: &text,
            theme: &theme,
            px: theme.fonts.size_px,
            within: Rect::new(0, 0, 1920, 1080),
        };
        let tree = MenuTree::flat(vec![
            MenuItem::entry("Safely remove Kingston DataTraveler - KINGSTON"),
            MenuItem::entry("Safely remove USB Mass Storage Device - VAULT"),
        ]);
        let r = open_menu(&tree, (1849, 1050), Edge::Bottom, &cx).rect();
        assert_eq!((r.right(), r.bottom()), (1849, 1050));
        assert_eq!(r.height, 2 * 17 + 6, "two 17 px rows inside a 3 px border");
    }

    #[test]
    fn a_click_with_nothing_to_remove_opens_a_greyed_row_saying_so() {
        let mut app = DrivesApp::default();
        let (tx, rx) = std::sync::mpsc::channel();
        app.msgs = Some(rx);
        tx.send(reprisetray::Msg::Activate(5, 6)).unwrap();
        app.wake(&mut test_ctx(100));
        let f = app.flyout.as_ref().expect("the click opens the menu");
        assert_eq!(f.tree.items().len(), 1);
        let MenuItem::Entry { label, enabled, .. } = &f.tree.items()[0] else {
            panic!("an entry row");
        };
        assert_eq!(
            (label.as_str(), *enabled),
            ("No drive or device to remove", false)
        );
    }

    #[test]
    fn a_one_row_menu_opens_up_from_a_bottom_bar() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cx = MenuCtx {
            text: &text,
            theme: &theme,
            px: theme.fonts.size_px,
            within: Rect::new(0, 0, 1920, 1080),
        };
        let tree = MenuTree::flat(vec![MenuItem::entry("Safely remove TEST")]);
        let r = open_menu(&tree, (1849, 1050), Edge::Bottom, &cx).rect();
        assert_eq!((r.right(), r.bottom()), (1849, 1050));
    }

    #[test]
    fn under_a_top_bar_the_menu_opens_down_and_left_of_the_click() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cx = MenuCtx {
            text: &text,
            theme: &theme,
            px: theme.fonts.size_px,
            within: Rect::new(0, 0, 1920, 1080),
        };
        let tree = MenuTree::flat(vec![MenuItem::entry(
            "Safely remove Kingston DataTraveler - KINGSTON",
        )]);
        let r = open_menu(&tree, (1849, 30), Edge::Top, &cx).rect();
        assert_eq!((r.right(), r.y), (1849, 30));
    }

    #[test]
    fn beside_a_side_bar_the_menu_opens_away_from_it() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let cx = MenuCtx {
            text: &text,
            theme: &theme,
            px: theme.fonts.size_px,
            within: Rect::new(0, 0, 1920, 1080),
        };
        let tree = MenuTree::flat(vec![MenuItem::entry("Safely remove TEST")]);
        let r = open_menu(&tree, (60, 1060), Edge::Left, &cx).rect();
        assert_eq!((r.x, r.bottom()), (60, 1060));
        let r = open_menu(&tree, (1860, 1060), Edge::Right, &cx).rect();
        assert_eq!((r.right(), r.bottom()), (1860, 1060));
    }

    #[test]
    fn a_tray_click_by_key_marks_the_flyout_by_key() {
        let by_key = |by_key: bool| {
            let mut ctx = test_ctx(100);
            let handoff = reprisebus::instance::Handoff {
                token: None,
                by_key,
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let mut app = DrivesApp {
                tray: Some(reprisetray::TrayHandle::holding(handoff)),
                msgs: Some(rx),
                ..DrivesApp::default()
            };
            tx.send(reprisetray::Msg::Activate(5, 6)).unwrap();
            app.wake(&mut ctx);
            repriseapp::Extended::flyout(&app).map(|f| (f.at, f.by_key))
        };
        assert_eq!(by_key(true), Some(((5, 6), true)));
        assert_eq!(by_key(false), Some(((5, 6), false)));
    }
}
