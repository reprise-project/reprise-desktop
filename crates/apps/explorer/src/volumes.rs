//! Computer's removable drives through UDisks2: opening an unmounted volume mounts it first (a
//! locked one asks for its passphrase and unlocks it before that), and Eject safely removes the
//! row's drive. A disk image opens by mounting it and shows in Computer until ejected. Phones and
//! cameras mount and unmount through gvfs. The calls can wait on a polkit prompt or the device, so
//! they run as jobs and finish at a wake.

use crate::copydlg::{COPY, EXTRACT};
use crate::dialogs::{Asks, Confirm, Dialog};
use crate::place::{self, Place};
use crate::shares::Asking;
use crate::zipkey::Unlocks;
use crate::{Explorer, Follow};
use repriseapp::unlock::{self, Outcome, Unlock};
use repriseapp::{Ctx, Event, Reply};
use reprisefs::listing::Item;
use reprisefs::portable::{self, Device};
use reprisefs::progress::{Asked, Decision};
use reprisefs::udisks::{self, BadLabelChar, Disk, Error, ErrorKind, Mounting, Snapshot, Volume};
use reprisekit::textedit::Limit;
use reprisekit::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A job that mounts a drive, phone or disk image or takes one off.
pub(crate) struct DriveJob {
    /// What no second job touches meanwhile: UDisks2 paths, a phone's URI, a disk image's file or
    /// a share's folder.
    on: Vec<PathBuf>,
    /// A mount's: the name to show, and the place that goes into the drive if it still shows then.
    mount: Option<(String, Place)>,
}

type DriveDone = Box<dyn FnOnce(&mut Explorer, Option<Place>, &mut Ctx) -> Reply + Send>;

impl Explorer {
    /// Runs `work` on `on`, unless a job is at it already; asking again for a mount under way goes
    /// on from the place shown now. A mount gives its name in `mounts`.
    pub(crate) fn drive_job(
        &mut self,
        on: Vec<PathBuf>,
        mounts: Option<String>,
        ctx: &mut Ctx,
        work: impl FnOnce() -> DriveDone + Send + 'static,
    ) -> Reply {
        let mount = mounts.map(|name| (name, self.place.clone()));
        let busy = self.drive_jobs.iter_mut().find(|j| j.on.iter().any(|k| on.contains(k)));
        if let Some(busy) = busy {
            if busy.mount.is_some() && mount.is_some() {
                busy.mount = mount;
            }
            return Reply::none();
        }
        let key = on.clone();
        let started = self.spawn_job(ctx, move || {
            let done = work();
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                let i = ex.drive_jobs.iter().position(|j| j.on == key);
                let mount = i.and_then(|i| ex.drive_jobs.remove(i).mount);
                ex.refresh_chrome(ctx);
                done(ex, mount.map(|(_, from)| from), ctx)
            })
        });
        if started {
            self.drive_jobs.push(DriveJob { on, mount });
            self.refresh_chrome(ctx);
        }
        Reply::redraw()
    }

    /// Goes into a drive just mounted at `at`, unless the window has left `from` or a name is
    /// being typed.
    fn mounted_here(&mut self, from: Option<Place>, at: PathBuf, ctx: &mut Ctx) -> Reply {
        match from.as_ref() == Some(&self.place) && !self.renaming() {
            true => self.go(Place::Folder(at), ctx),
            false => Reply::redraw_all(),
        }
    }

    /// Take UDisks2's snapshots as it changes, so Computer gains and loses a
    /// drive that is plugged in or pulled out without a mount.
    pub(crate) fn follow_volumes(&mut self, wake: repriseapp::Waker) {
        let (moved, woken) = (self.mounts_moved.clone(), wake.clone());
        reprisefs::archive::sweep_at_unmounts(move || {
            moved.store(true, Ordering::Release);
            woken.wake();
        });
        let (poster, rx) = repriseapp::Poster::channel(wake);
        reprisefs::udisks::follow(move |snap| poster.post(snap));
        self.volume_changes = Some(rx);
    }

    /// The latest snapshot `follow_volumes` posted, if any arrived.
    pub(crate) fn poll_volumes(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let snap = self.volume_changes.as_ref()?.try_iter().last()?;
        Some(self.volumes_changed(snap, ctx))
    }

    /// Computer and its Folders node re-list when `snap` differs from what they show. The mounts
    /// themselves are followed by the mount table ([`Explorer::rescan`]).
    pub(crate) fn volumes_changed(&mut self, snap: Snapshot, ctx: &mut Ctx) -> Reply {
        if snap == self.volumes {
            return Reply::none();
        }
        self.volumes = snap;
        self.note_drives();
        let gone = self.props.as_ref().is_some_and(|p| p.volume.is_some())
            && self.sheet_volume().is_none();
        let closed = match gone {
            true => self.close_props(ctx),
            false => Reply::none(),
        };
        let before = self.drive_mounts.clone();
        let marked = self.mark_volumes();
        if marked {
            _ = self.rewalk(&before);
            // A disk image's drive comes from the snapshot: one just mounted and shown takes its
            // crumbs and icon now.
            self.build_address(ctx, true);
            self.refresh_chrome(ctx);
        }
        // Computer's node lists the unmounted drives too, which come and go without a mount.
        self.refill_tree_node(&Place::Computer, ctx);
        if let Some(r) = self.leave_drive(ctx) {
            return closed.and(r);
        }
        closed.and(match self.place {
            Place::Computer => self.rescan(ctx),
            _ => Reply::redraw(),
        })
    }

    pub(crate) fn selected_unmounted(&self) -> Option<Volume> {
        if self.place != Place::Computer {
            return None;
        }
        let it = self.items.get(self.sv.selection.single()?)?;
        place::unmounted_volume(&self.volumes, it).cloned()
    }

    pub(crate) fn ejectable(&self, i: usize) -> bool {
        self.place == Place::Computer
            && self.items.get(i).is_some_and(|it| {
                place::eject_target(&self.volumes, it).is_some()
                    || self.row_device(it).is_some_and(|d| d.mount.is_some())
            })
    }

    /// Take the volume monitors' phones and cameras as they come and go.
    pub(crate) fn follow_portable(&mut self, wake: repriseapp::Waker) {
        let (poster, rx) = repriseapp::Poster::channel(wake);
        reprisefs::portable::follow(move |devices| poster.post(devices));
        self.portable_changes = Some(rx);
    }

    /// The latest list `follow_portable` posted, if any arrived: Computer and its Folders node
    /// re-list when it differs, and a mounted device's folder takes its name.
    pub(crate) fn poll_portable(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let devices = self.portable_changes.as_ref()?.try_iter().last()?;
        if devices == self.portable {
            return Some(Reply::none());
        }
        self.portable = devices;
        let mut shares = self.shares.clone();
        portable::dress(&mut shares.shares, &self.portable);
        if shares != self.shares {
            return Some(self.shares_changed(shares, ctx));
        }
        if self.place == Place::Computer {
            return Some(self.refresh(ctx));
        }
        // Computer's node lists the devices not mounted, which come and go without a mount.
        self.refill_tree_node(&Place::Computer, ctx);
        Some(Reply::redraw())
    }

    /// The phone or camera behind Computer's row `it`, with its mount.
    pub(crate) fn row_device(&self, it: &Item) -> Option<Device> {
        let joined = portable::with_mounts(&self.portable, &self.shares.shares);
        place::row_device(&joined, it).cloned()
    }

    pub(crate) fn selected_unmounted_device(&self) -> Option<Device> {
        if self.place != Place::Computer {
            return None;
        }
        let it = self.items.get(self.sv.selection.single()?)?;
        self.row_device(it).filter(|d| d.mount.is_none())
    }

    /// Mount `d` through gvfs on a job, then go into its folder; a refusal raises a box.
    pub(crate) fn mount_device_and_open(&mut self, d: Device, ctx: &mut Ctx) -> Reply {
        self.drive_job(vec![d.uri.clone().into()], Some(d.name.clone()), ctx, move || {
            let mounted = portable::mount(&d.uri);
            Box::new(move |ex, from, ctx| match mounted {
                Ok(at) => {
                    ex.count_as_drive(&at);
                    ex.mounted_here(from, at, ctx)
                }
                Err(e) => ex.message_box(
                    &reprisekit::kit_tr!("could-not-open", name = d.name.as_str()),
                    crate::shares::gio_problem_text(&e, &d.name),
                    ctx,
                ),
            })
        })
    }

    /// gvfs lists the mount holding `at` a moment after it is made. It counts as a drive's at once,
    /// so that the Folders tree walks to it under Computer and not through Local Disk.
    pub(crate) fn count_as_drive(&mut self, at: &Path) {
        let mount = reprisefs::netshare::mount_of(at);
        if !self.drive_mounts.iter().any(|m| m == mount) {
            self.drive_mounts.push(mount.to_path_buf());
        }
    }

    /// Eject on a mounted phone or camera: gvfs unmounts it, with balloons as [`Explorer::eject`]
    /// has them, and Computer shows it unmounted when gvfs says so. An unforced eject that fails as if in use asks before `force` drops what is
    /// open on it.
    pub(crate) fn eject_device(&mut self, d: Device, force: bool, ctx: &mut Ctx) -> Reply {
        let Some(at) = d.mount.clone() else {
            return Reply::none();
        };
        self.drive_job(vec![d.uri.clone().into()], None, ctx, move || {
            let mut notice = None;
            let done = remove_telling(
                || reprisefs::netshare::unmount(&at, force),
                |told| tell_removal(&d.name, told, &mut notice),
            );
            Box::new(move |ex, _, ctx| {
                let title = tr!("volumes-problem-ejecting", name = d.name.as_str());
                match done {
                    Ok(()) => Reply::none(),
                    Err(e) if !force && e.may_be_in_use() => {
                        let title = tr!("volumes-eject-device-title", name = d.name.as_str());
                        let text = tr!("volumes-eject-device-in-use", name = d.name.as_str());
                        ex.wear_error_icon(ctx);
                        ex.raise(Dialog::Question {
                            title,
                            text,
                            choices: vec![tr!("eject"), reprisekit::kit_tr!("cancel")],
                            about: Asking::Eject(d),
                            focus: None,
                        })
                    }
                    Err(e) => {
                        let text = crate::shares::gio_problem_text(&e, &d.name);
                        ex.message_box(&title, text, ctx)
                    }
                }
            })
        })
    }

    /// Mount `v`, then go into where it landed; a locked `v` raises Unlock Drive instead. A refusal raises a box titled after the volume; a dismissed prompt raises nothing.
    pub(crate) fn mount_and_open(&mut self, v: Volume, ctx: &mut Ctx) -> Reply {
        if v.locked() && self.udisks.is_some() {
            let name = v.name(self.volumes.disk_of(&v));
            let u = Unlock::open(v.path, &name, ctx);
            return self.raise(Dialog::Unlock(Box::new(u), Unlocks::Drive(None)));
        }
        self.mount_and_enter(v, false, ctx)
    }

    pub(crate) fn mount_and_enter(&mut self, v: Volume, read_only: bool, ctx: &mut Ctx) -> Reply {
        let Some(udisks) = self.udisks.clone() else {
            return Reply::none();
        };
        let name = v.name(self.volumes.disk_of(&v));
        self.drive_job(vec![v.path.clone().into()], Some(name.clone()), ctx, move || {
            let mounted = match read_only {
                true => udisks.mount_read_only(&v.path),
                false => udisks.mount(&v.path),
            };
            Box::new(move |ex, from, ctx| match mounted {
                Ok(at) => ex.mounted_here(from, at, ctx),
                Err(e) => ex.not_opened(v, &name, &e, !read_only, ctx),
            })
        })
    }

    /// The removable drives that `paths` are on.
    fn drives_of(&self, paths: &[PathBuf]) -> Vec<Volume> {
        let on = |m: &PathBuf| paths.iter().any(|p| p.starts_with(m));
        (self.volumes.volumes.iter())
            .filter(|v| self.volumes.removable(v) && v.mounts.iter().any(on))
            .cloned()
            .collect()
    }

    /// Keeps the removable drives of the running put and extraction. One that the desktop starts
    /// begins before the first snapshot is there.
    pub(crate) fn note_drives(&mut self) {
        for win in [COPY, EXTRACT] {
            let Some(job) = self.progress(win).filter(|job| job.drives.is_empty()) else {
                continue;
            };
            let drives = self.drives_of(&job.paths);
            if let Some(job) = self.progress_mut(win) {
                job.drives = drives;
            }
        }
    }

    /// Has the job `asked` holds try again, once its drive that was pulled out and put back in is
    /// mounted: the balloon that offers it waits while a box has the keyboard.
    pub(crate) fn retry(&mut self, asked: Asked, ctx: &mut Ctx) -> Reply {
        let go_on = |ex: &mut Explorer, asked: Asked| {
            asked.answer(Decision::Retry);
            ex.show_progress_dialogs();
        };
        let Some((v, udisks)) = self.drive_back(&asked).zip(self.udisks.clone()) else {
            go_on(self, asked);
            return Reply::none();
        };
        let name = v.name(self.volumes.disk_of(&v));
        self.spawn_job(ctx, move || {
            let mounted = udisks.mount(&v.path);
            Box::new(move |ex, ctx| {
                go_on(ex, asked);
                let Err(e) = mounted else {
                    return Reply::none();
                };
                ex.not_opened(v, &name, &e, true, ctx)
            })
        });
        Reply::none()
    }

    /// OK unlocks the drive or the disk image on a job, mounts what is inside and goes into it; a
    /// refused passphrase keeps the box up to try again.
    pub(crate) fn unlock_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::Unlock(u, unlocks)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        match u.input(ev, ctx) {
            Outcome::None => Reply::none(),
            Outcome::Redraw => Reply::redraw(),
            Outcome::Cancel => self.dismiss_up(ctx),
            Outcome::Submit(pass) => {
                let volume = u.volume.clone();
                let Some(udisks) = self.udisks.clone() else {
                    return Reply::none();
                };
                let name = self.volumes.volume(&volume).map_or_else(
                    || tr!("volumes-unlock-event-removable-disk"),
                    |v| v.name(self.volumes.disk_of(v)),
                );
                let cancelled = Arc::new(AtomicBool::new(false));
                if let Unlocks::Image(file, running) = unlocks {
                    *running = Some(cancelled.clone());
                    let file = file.clone();
                    return self.unlock_image(udisks, file, pass, cancelled, ctx);
                }
                *unlocks = Unlocks::Drive(Some(cancelled.clone()));
                self.spawn_job(ctx, move || {
                    let opened = udisks.unlock(&volume, &pass).map(|clear| {
                        let wanted = !cancelled.load(Ordering::Relaxed);
                        (wanted.then(|| udisks.mount(&clear)), clear)
                    });
                    drop(pass);
                    Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                        let wanted = !cancelled.load(Ordering::Relaxed);
                        match opened {
                            Ok((Some(at), _)) if wanted => {
                                ex.unlocked(&volume, (&name, Mounting::Drive), Ok(at), ctx)
                            }
                            Err(e) if wanted => {
                                ex.unlocked(&volume, (&name, Mounting::Drive), Err(e), ctx)
                            }
                            // The password was typed as the box was cancelled.
                            Ok((at, clear)) => {
                                ex.spawn_job(ctx, move || {
                                    let off = at.map(|at| at.and_then(|_| udisks.unmount(&clear)));
                                    if let Err(e) = udisks.lock(&volume) {
                                        log::warn!("locking {volume} again: {e} ({off:?})");
                                    }
                                    Box::new(|_, _| Reply::none())
                                });
                                Reply::none()
                            }
                            Err(_) => Reply::none(),
                        }
                    })
                });
                Reply::redraw()
            }
        }
    }

    fn unlock_image(
        &mut self,
        udisks: udisks::Udisks,
        file: std::path::PathBuf,
        pass: impl std::ops::Deref<Target = String> + Send + 'static,
        cancelled: Arc<AtomicBool>,
        ctx: &mut Ctx,
    ) -> Reply {
        self.spawn_job(ctx, move || {
            let mounted = udisks.mount_image(&file, Some(&pass));
            drop(pass);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                if !cancelled.load(Ordering::Relaxed) {
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    let opened = match mounted {
                        Err(e) if matches!(e.kind, ErrorKind::Locked | ErrorKind::Cancelled) => {
                            Err(e)
                        }
                        mounted => Ok(mounted),
                    };
                    let volume = file.to_string_lossy();
                    return ex.unlocked(&volume, (&name, Mounting::Image), opened, ctx);
                }
                if let Ok(at) = mounted {
                    ex.spawn_job(ctx, move || {
                        let off = udisks.snapshot().and_then(|now| {
                            let image = place::volume_at(&now, &at).and_then(|v| v.image.as_ref());
                            image.map_or(Ok(()), |i| udisks.eject_image(&now, &i.loop_path))
                        });
                        if let Err(e) = off {
                            log::warn!("a disk image stays mounted after Cancel: {e}");
                        }
                        Box::new(|_, _| Reply::none())
                    });
                }
                Reply::none()
            })
        });
        Reply::redraw()
    }

    pub(crate) fn unlocked(
        &mut self,
        volume: &str,
        (name, what): (&str, Mounting),
        opened: Result<Result<std::path::PathBuf, Error>, Error>,
        ctx: &mut Ctx,
    ) -> Reply {
        let open = matches!(self.dialogs.up(), Some(Dialog::Unlock(u, Unlocks::Drive(_) | Unlocks::Image(..))) if u.volume == volume);
        match opened {
            Err(e) if e.kind != ErrorKind::Cancelled => {
                log::info!("unlocking {volume}: {e}");
                if let Some(Dialog::Unlock(u, unlocks)) = self.dialogs.up_mut().filter(|_| open) {
                    if let Unlocks::Drive(running) | Unlocks::Image(_, running) = unlocks {
                        *running = None;
                    }
                    u.fail(&unlock::failure(&e));
                }
                Reply::redraw_all()
            }
            done => {
                if open {
                    self.take_up();
                }
                let reply = match done {
                    Ok(Ok(at)) => self.go(Place::Folder(at), ctx),
                    Ok(Err(e)) => {
                        let title = match what {
                            Mounting::Image => reprisekit::kit_tr!("could-not-mount", name = name),
                            Mounting::Drive | Mounting::Ntfs => {
                                reprisekit::kit_tr!("could-not-open", name = name)
                            }
                        };
                        self.udisks_failed(&title, what, &e, ctx)
                    }
                    Err(_) => Reply::none(),
                };
                Reply { redraw_all: true, ..reply }
            }
        }
    }

    /// Marks the mounted drives the last UDisks2 snapshot calls removable and adds its disk
    /// images: `/proc/mounts` alone takes an unlocked stick's cleartext volume for a fixed disk,
    /// and leaves out every loop device. Returns whether the drives' mounts changed.
    pub(crate) fn mark_volumes(&mut self) -> bool {
        for d in &mut self.drives {
            if self.volumes.removable_device(&d.device) {
                d.removable = true;
            }
        }
        let images = self.volumes.image_drives();
        let was = std::mem::take(&mut self.drive_mounts);
        self.drives.retain(|d| !d.device.starts_with("/dev/loop"));
        self.drives.extend(images);
        reprisefs::places::mark_twins(&mut self.drives);
        self.drive_mounts = place::drive_mounts(&self.drives, &self.shares.shares);
        self.drive_mounts != was
    }

    /// The single selected file, when it is a disk image.
    pub(crate) fn selected_disk_image(&self) -> Option<&Item> {
        if matches!(self.place, Place::RecycleBin | Place::Archive(..)) {
            return None;
        }
        let it = self.items.get(self.sv.selection.single()?)?;
        is_disk_image(it).then_some(it)
    }

    /// Opening the disk image at `path`: asks before [`Explorer::mount_image_at`] mounts it.
    pub(crate) fn ask_mount_image(&mut self, path: std::path::PathBuf, ctx: &mut Ctx) -> Reply {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let text = reprisefs::udisks::mount_text(&name);
        let icon = crate::icons::IconSlot::chrome(&mut ctx.icons, repriseapp::WARNING_ICON, 32);
        let title = reprisefs::udisks::mount_title();
        self.raise(Dialog::Confirm(Confirm::asking(title, text, icon, Asks::Mount(path))))
    }

    /// Mount: the selected disk image set up read-only and mounted, then its folder shown. An
    /// encrypted one raises Unlock Drive, a refusal or one with nothing to mount a box.
    pub(crate) fn mount_image(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(it) = self.selected_disk_image() else {
            return Reply::none();
        };
        let path = it.path.clone();
        self.mount_image_at(path, ctx)
    }

    /// [`Explorer::mount_image`] for the disk image at `path`.
    pub(crate) fn mount_image_at(&mut self, path: std::path::PathBuf, ctx: &mut Ctx) -> Reply {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let title = reprisekit::kit_tr!("could-not-mount", name = name.as_str());
        let Some(udisks) = self.udisks.clone() else {
            return self.udisks_failed(&title, Mounting::Image, &Error::no_service(), ctx);
        };
        self.drive_job(vec![path.clone()], Some(name.clone()), ctx, move || {
            let mounted = udisks.mount_image(&path, None);
            Box::new(move |ex, from, ctx| match mounted {
                Ok(at) => ex.mounted_here(from, at, ctx),
                Err(e) if e.kind == ErrorKind::Locked => {
                    let u = Unlock::open(path.to_string_lossy().into(), &name, ctx);
                    ex.raise(Dialog::Unlock(Box::new(u), Unlocks::Image(path, None)))
                }
                Err(e) => ex.udisks_failed(&title, Mounting::Image, &e, ctx),
            })
        })
    }

    /// What the status bar and the details pane say while a drive, phone or disk image is mounted.
    pub(crate) fn mounting_text(&self) -> Option<String> {
        let (name, _) = self.drive_jobs.iter().rev().find_map(|j| j.mount.as_ref())?;
        Some(tr!("volumes-mounting", name = name.as_str()))
    }

    /// The item menu's Open on a disk image: its program, past the Mount default.
    pub(crate) fn open_in_program(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(it) = self.selected_disk_image() else {
            return self.open_selected(ctx);
        };
        let (path, exec) = (it.path.clone(), it.exec);
        let how = reprisefs::program::Confirm::on_open(repriseconf::current().confirm_scripts);
        self.open_file(&path, exec, repriseconf::current().script_open, how, Follow::Here, ctx)
    }

    /// Eject: safely remove the drive under the single selected row, or unmount and detach the
    /// disk image, then re-read the drives; or unmount the phone, camera or network share.
    pub(crate) fn eject_selected(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(it) = self.sv.selection.single().and_then(|i| self.items.get(i)) else {
            return Reply::none();
        };
        if it.drive.is_none() {
            return Reply::none();
        }
        let at = it.path.clone();
        self.eject_at(&at, ctx)
    }

    /// Whether what is mounted at `at` (or the drive whose device `at` is) comes off: `Some(true)`
    /// for a network share, which disconnects, `Some(false)` for a removable drive, disk image,
    /// phone or camera, which ejects.
    pub(crate) fn leaves_as_share(&self, at: &std::path::Path) -> Option<bool> {
        let share = self.shares.shares.iter().find(|s| s.path == at);
        match share {
            Some(s) => Some(!s.is_portable()),
            None => place::eject_target_at(&self.volumes, at).map(|_| false),
        }
    }

    /// The volume mounted at `at`, or whose device `at` is.
    pub(crate) fn volume_at(&self, at: &std::path::Path) -> Option<&Volume> {
        place::volume_at(&self.volumes, at)
    }

    /// [`Explorer::eject_at`] on the noted tree node at `at`, while the volume there is the one it
    /// was noted with ([`Explorer::node_volume`]): another drive may have taken its mount path.
    pub(crate) fn eject_noted(&mut self, at: &std::path::Path, ctx: &mut Ctx) -> Reply {
        let same = match (self.volume_at(at), &self.node_volume) {
            (Some(v), Some(was)) => v.same_but_label(was),
            (None, None) => true,
            _ => false,
        };
        match same {
            true => self.eject_at(at, ctx),
            false => Reply::none(),
        }
    }

    /// Eject or Disconnect on what [`Explorer::leaves_as_share`] says comes off.
    pub(crate) fn eject_at(&mut self, at: &std::path::Path, ctx: &mut Ctx) -> Reply {
        let mounted = portable::with_mounts(&self.portable, &self.shares.shares);
        if let Some(d) = (mounted.into_iter()).find(|d| d.mount.as_deref() == Some(at)) {
            return self.eject_device(d, false, ctx);
        }
        if let Some(share) = self.shares.shares.iter().find(|s| s.path == at).cloned() {
            return self.unmount_share(share, false, ctx);
        }
        match place::eject_target_at(&self.volumes, at) {
            Some((v, disk)) => {
                let (v, disk) = (v.clone(), disk.cloned());
                self.eject(&v, disk.as_ref(), ctx)
            }
            None => Reply::none(),
        }
    }

    /// Eject on a drive's sheet: the removable drive holding `v`.
    pub(crate) fn eject_volume(&mut self, v: &Volume, ctx: &mut Ctx) -> Reply {
        let Some((v, disk)) = place::eject_target_of(&self.volumes, v) else {
            return Reply::none();
        };
        let (v, disk) = (v.clone(), disk.cloned());
        self.eject(&v, disk.as_ref(), ctx)
    }

    /// The open drive sheet's volume as UDisks2 shows it now, while it is the volume the sheet
    /// opened on, still mounted where the sheet's drive is, or still unmounted for an unmounted one.
    pub(crate) fn sheet_volume(&self) -> Option<&Volume> {
        let p = self.props.as_ref()?;
        let opened = p.volume.as_ref()?;
        let now = (self.volumes.volume(&opened.path)).filter(|v| v.same_but_label(opened))?;
        match &p.drive {
            Some(d) => now.mounts.contains(&d.mount).then_some(now),
            None => now.mounts.is_empty().then_some(now),
        }
    }

    /// Safely removes `disk`, or unmounts and detaches the disk image `v` is on, on a job. A
    /// balloon says when it can be unplugged, and not to while it is still written to; a refusal
    /// says why in a box.
    pub(crate) fn eject(&mut self, v: &Volume, disk: Option<&Disk>, ctx: &mut Ctx) -> Reply {
        let Some(udisks) = self.udisks.clone() else {
            return Reply::none();
        };
        let title =
            tr!("volumes-problem-ejecting", name = disk.map_or_else(|| v.name(None), |d| d.name()));
        // A refusal no volume answers for names the drive when another of its volumes may be
        // the one in use.
        let mounted_on = |d: &Disk| {
            let on = self.volumes.volumes_on(&d.path);
            on.iter().filter(|o| !o.mounts.is_empty()).count()
        };
        let volume = match disk {
            Some(d) if mounted_on(d) > 1 => d.name(),
            _ => v.name(disk),
        };
        let image = v.image.clone();
        // With its volumes, so that none is mounted meanwhile.
        let mut on: Vec<PathBuf> = image.iter().map(|i| i.file.clone()).collect();
        if let Some(d) = disk {
            on.push(d.path.clone().into());
            on.extend(self.volumes.volumes_on(&d.path).iter().map(|v| v.path.clone().into()));
        }
        let disk = disk.map(|d| (d.path.clone(), d.name()));
        self.drive_job(on, None, ctx, move || {
            // Read again on the job: what is mounted or unlocked now is what has to come off.
            let now = || udisks.snapshot();
            let removed = match (disk, image) {
                (Some((disk, name)), _) => {
                    let mut notice = None;
                    remove_telling(
                        || udisks.safely_remove(&now()?, &disk),
                        |told| tell_removal(&name, told, &mut notice),
                    )
                }
                (None, Some(image)) => {
                    let removed = now().and_then(|s| udisks.eject_image(&s, &image.loop_path));
                    if removed.is_ok() {
                        removed_balloon(udisks::image_balloon(&image.name()));
                    }
                    removed
                }
                (None, None) => Ok(()),
            };
            Box::new(move |ex, _, ctx| {
                let reply = ex.rescan(ctx);
                match removed.map_err(|e| reprisefs::udisks::eject_failed_text(&volume, &e)) {
                    Ok(()) | Err(None) => reply,
                    Err(Some(text)) => ex.message_box(&title, text, ctx),
                }
            })
        })
    }

    /// The drives are read again, and with them a place that shows what is mounted.
    pub(crate) fn rescan(&mut self, ctx: &mut Ctx) -> Reply {
        let landed = self.scan_drives(ctx);
        match self.place {
            Place::Computer | Place::RecycleBin => self.refresh(ctx),
            _ if landed => self.relist_links(ctx),
            _ => Reply::redraw(),
        }
    }

    /// The volume Rename relabels for Computer's row `i`: one whose file system UDisks2 can label
    /// and that is not the system's own.
    pub(crate) fn relabel_target(&self, i: usize) -> Option<Volume> {
        if self.place != Place::Computer {
            return None;
        }
        let it = self.items.get(i)?;
        place::row_volume(&self.volumes, it).filter(|v| self.labelable(v)).cloned()
    }

    /// Whether `v` takes a new label: a file system UDisks2 can label, writable and not the
    /// system's own.
    pub(crate) fn labelable(&self, v: &Volume) -> bool {
        self.udisks.is_some() && self.volumes.can_label(v) && !v.holds_system() && !v.read_only
    }

    /// The name of Computer's row `i` when it is a read-only file system, which Rename leaves
    /// alone.
    pub(crate) fn read_only_drive(&self, i: usize) -> Option<String> {
        if self.place != Place::Computer {
            return None;
        }
        let v = place::row_volume(&self.volumes, self.items.get(i)?)?;
        (v.filesystem && v.read_only).then(|| v.name(self.volumes.disk_of(v)))
    }

    /// Computer's row `i` is a file system the system runs from, which Rename leaves alone.
    pub(crate) fn system_drive(&self, i: usize) -> bool {
        self.place == Place::Computer
            && (self.items.get(i))
                .and_then(|it| place::row_volume(&self.volumes, it))
                .is_some_and(|v| v.filesystem && v.holds_system())
    }

    /// Sets the label of `picked`, the volume the Rename box on row `i` opened on, to `text` on a
    /// job: polkit may prompt first. A drive swapped out while the box was up is left alone. A
    /// name the drive cannot take reopens the box on the typed text under the box saying why.
    /// The drives are scanned again once it lands, for the new name.
    pub(crate) fn relabel(&mut self, i: usize, picked: Volume, text: &str, ctx: &mut Ctx) -> Reply {
        let label = text.trim().to_string();
        if label == label_text(&picked) || label == picked.full_label {
            return Reply::none();
        }
        if !(self.volumes.volume(&picked.path)).is_some_and(|v| v.same_as(&picked)) {
            return self.message_box(&tr!("rename-title"), drive_changed(), ctx);
        }
        if let Some(why) = refused_label(&picked.fs_type, &label) {
            self.open_relabel_box(i, picked, text, ctx);
            return self.message_box(&tr!("rename-title"), why, ctx);
        }
        self.write_label(picked, label, None, ctx)
    }

    /// OK or Apply on a drive's sheet with `label` typed in its name field, for `picked` as it is
    /// now: checked as Rename checks it, a refusal said over the sheet, which stays up. The sheet
    /// waits for the write: once it lands OK closes the sheet and Apply keeps it with the new label
    /// as the one it holds; a failure or a dismissed prompt leaves the typed label to apply again.
    pub(crate) fn relabel_from_sheet(
        &mut self,
        picked: Volume,
        label: String,
        sheet: crate::dialogs::SheetId,
        close: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let title = tr!("rename-title");
        // An Apply before this one changed the label the sheet opened with, so the drive is
        // matched by what a label leaves alone.
        let now =
            (self.volumes.volume(&picked.path)).filter(|v| v.same_but_label(&picked)).cloned();
        let Some(picked) = now else {
            return self.message_over(Some(sheet), &title, drive_changed(), ctx);
        };
        if let Some(why) = refused_label(&picked.fs_type, &label) {
            return self.message_over(Some(sheet), &title, why, ctx);
        }
        self.write_label(picked, label, Some((sheet, close)), ctx)
    }

    /// Sets `picked`'s label to `label` on a job, polkit perhaps prompting first; a failure says
    /// why in a box, over the sheet `on` names while it is up. The drives are scanned again once
    /// it lands.
    fn write_label(
        &mut self,
        picked: Volume,
        label: String,
        on: Option<(crate::dialogs::SheetId, bool)>,
        ctx: &mut Ctx,
    ) -> Reply {
        let Some(udisks) = self.udisks.clone() else {
            return Reply::none();
        };
        if let Some((sheet, _)) = on
            && let Some(p) = self.props.as_mut().filter(|p| p.id == sheet)
        {
            p.labelling = true;
            p.sheet.set_apply_enabled(false);
        }
        let name = picked.name(self.volumes.disk_of(&picked));
        self.spawn_job(ctx, move || {
            let done = udisks.set_label(&picked, &label);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                let wrote = done.is_ok().then_some(label.as_str());
                let shown = match on {
                    Some((sheet, close)) => ex.label_landed(sheet, wrote, close, ctx),
                    None => Reply::redraw(),
                };
                match done {
                    Ok(()) => shown.and(ex.rescan(ctx)),
                    Err(e) if e.kind == ErrorKind::Cancelled => shown,
                    Err(e) => {
                        log::info!("explorer: relabelling {}: {e}", picked.path);
                        let text = relabel_failed_text(&name, &e);
                        let title = tr!("rename-title");
                        shown.and(ex.message_over(on.map(|(s, _)| s), &title, text, ctx))
                    }
                }
            })
        });
        Reply::redraw()
    }

    /// Sheet `sheet`, while up, once its label write ended with `wrote` set (if any): OK's sheet
    /// closes on it, Apply's holds it as its own.
    fn label_landed(
        &mut self,
        sheet: crate::dialogs::SheetId,
        wrote: Option<&str>,
        close: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        if !self.sheet_up(sheet) {
            return Reply::redraw();
        }
        if close && wrote.is_some() {
            return self.close_props(ctx);
        }
        if let Some(p) = self.props.as_mut() {
            p.labelling = false;
            if let Some(label) = wrote {
                p.opened_name = label.to_string();
            }
            let on = p.dirty();
            p.sheet.set_apply_enabled(on);
        }
        // The answer lands on a wake, which redraws no window of its own.
        Reply::redraw_all()
    }

    /// [`Explorer::udisks_failed`] for the drive `v`, shown as `name`, that was not mounted. With
    /// `offers`, a drive that opens read-only is offered that instead.
    fn not_opened(
        &mut self,
        v: Volume,
        name: &str,
        e: &Error,
        offers: bool,
        ctx: &mut Ctx,
    ) -> Reply {
        let title = reprisekit::kit_tr!("could-not-open", name = name);
        if !(offers && udisks::opens_read_only(&v, e)) {
            return self.udisks_failed(&title, Mounting::of(&v), e, ctx);
        }
        log::info!("mounting failed: {e}");
        self.wear_warning_icon(ctx);
        self.raise(Dialog::Question {
            title,
            text: tr!("volumes-offer-read-only"),
            choices: vec![tr!("volumes-open-read-only"), reprisekit::kit_tr!("cancel")],
            about: Asking::ReadOnly(Box::new(v)),
            focus: None,
        })
    }

    /// A box titled `title` over a failed UDisks2 call; nothing for a dismissed prompt.
    fn udisks_failed(&mut self, title: &str, what: Mounting, e: &Error, ctx: &mut Ctx) -> Reply {
        let Some(why) = udisks::mount_failed_text(what, e) else {
            return Reply::redraw();
        };
        log::info!("mounting failed: {e}");
        self.message_box(title, why, ctx)
    }
}

/// What a drive's removal has to say while it runs and once it is done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Told {
    /// It takes a while, so the drive must stay plugged in.
    Writing,
    /// It ended, so [`Told::Writing`] no longer holds.
    Ended,
    Safe,
}

/// Runs `remove`, handing `tell` what there is to say. A refusal and a dismissed prompt are the
/// caller's to word.
fn remove_telling<E>(
    remove: impl FnOnce() -> Result<(), E>,
    mut tell: impl FnMut(Told) + Send,
) -> Result<(), E> {
    let mut slow = false;
    let removed = udisks::telling_when_slow(remove, || {
        slow = true;
        tell(Told::Writing);
    });
    if slow {
        tell(Told::Ended);
    }
    if removed.is_ok() {
        tell(Told::Safe);
    }
    removed
}

const DRIVE_ICON: &str = "drive-removable-media";

/// Shows what drive `disk`'s removal has to say; `notice` keeps the id of the balloon to take down.
fn tell_removal(disk: &str, told: Told, notice: &mut Option<u32>) {
    match told {
        Told::Writing => {
            let (app, (summary, body)) = (tr!("explorer"), udisks::writing_balloon(disk));
            match reprisebus::notify::notify_urgent(&app, DRIVE_ICON, &summary, &body) {
                Ok(id) => *notice = Some(id),
                Err(e) => log::warn!("explorer: the slow removal's balloon: {e}"),
            }
        }
        Told::Ended => {
            if let Some(Err(e)) = notice.take().map(reprisebus::notify::close) {
                log::warn!("explorer: the slow removal's balloon stays: {e}");
            }
        }
        Told::Safe => removed_balloon(udisks::safe_balloon(disk)),
    }
}

fn removed_balloon((summary, body): (String, String)) {
    let app = tr!("explorer");
    if let Err(e) = reprisebus::notify::notify(&app, DRIVE_ICON, &summary, &body) {
        log::warn!("explorer: the removal's balloon: {e}");
    }
}

/// Why a drive of `fs_type` cannot take `label`, asked before UDisks2 is.
fn refused_label(fs_type: &str, label: &str) -> Option<String> {
    // A label tool UDisks2 runs (e2label, fatlabel) may read a leading hyphen as an option.
    if label.starts_with('-') {
        return Some(tr!("volumes-leading-hyphen-a-drive-s-name-cannot-start"));
    }
    if let Some(bad) = reprisefs::udisks::label_refuses(fs_type, label) {
        return Some(bad_char_text(bad));
    }
    (reprisefs::udisks::label_limit(fs_type).filter(|l| !l.fits(label))).map(|limit| {
        label_bytes_text(limit, label).unwrap_or_else(|| {
            let n = limit.max().to_string();
            tr!("volumes-too-long-text-the-name-is-too-long-for", n = n)
        })
    })
}

/// What a label too long for `limit` is told when some of its letters take more than one of the
/// bytes counted.
pub(crate) fn label_bytes_text(limit: Limit, label: &str) -> Option<String> {
    let wide = matches!(limit, Limit::Bytes(_)) && !label.is_ascii();
    wide.then(|| tr!("volumes-label-bytes", n = limit.max().to_string()))
}

/// Whether `it` is a disk image file, which opens by mounting.
pub(crate) fn is_disk_image(it: &Item) -> bool {
    !it.is_folder() && (it.mime.as_deref()).is_some_and(reprisefs::udisks::is_disk_image)
}

pub(crate) fn system_drive() -> String {
    tr!("volumes-system-drive-reprise-doesn-t-rename-the-system")
}
fn drive_changed() -> String {
    tr!("volumes-drive-changed-the-drive-changed-nothing-was-renamed")
}
/// What the Rename box opens with: the file system's label, else the name the system gives the
/// volume.
pub(crate) fn label_text(v: &Volume) -> String {
    match v.full_label.is_empty() {
        true => v.label.clone().unwrap_or_default(),
        false => v.full_label.clone(),
    }
}

/// Why a name with `bad` in it is refused before UDisks2 is asked: polkit would prompt first.
pub(crate) fn bad_char_text(bad: BadLabelChar) -> String {
    match bad {
        BadLabelChar::Control => tr!("volumes-bad-char-control"),
        BadLabelChar::Space => tr!("volumes-bad-char-space"),
        BadLabelChar::Listed(chars) => {
            let spaced: Vec<String> = chars.chars().map(String::from).collect();
            tr!("volumes-bad-char-listed", chars = spaced.join(" "))
        }
    }
}

/// Why a drive named `name` kept its label, for the Rename box.
pub(crate) fn relabel_failed_text(name: &str, e: &Error) -> String {
    match e.kind {
        ErrorKind::Changed => drive_changed(),
        ErrorKind::TimedOut | ErrorKind::GaveUp | ErrorKind::NoService => e.message.clone(),
        ErrorKind::NotAuthorized => {
            tr!("volumes-relabel-failed-text-you-do-not-have-permission-to", name = name)
        }
        ErrorKind::Busy => {
            tr!("volumes-relabel-failed-text-name-is-in-use-close-any", name = name)
        }
        _ => tr!("volumes-relabel-failed-text-cannot-rename-name", name = name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_eject_is_told_once_a_slow_one_warns_first_and_a_dismissed_one_says_nothing() {
        let run = |slow: bool, end: Result<(), ErrorKind>| {
            let (tx, seen) = std::sync::mpsc::channel();
            let mut told = Vec::new();
            let remove = || {
                if slow {
                    let wait = std::time::Duration::from_secs(60);
                    assert_eq!(seen.recv_timeout(wait), Ok(Told::Writing));
                }
                end.map_err(|kind| Error {
                    kind,
                    message: String::new(),
                    came_off: Vec::new(),
                    stuck: None,
                    programs: Vec::new(),
                })
            };
            let removed = remove_telling(remove, |t| {
                told.push(t);
                let _ = tx.send(t);
            });
            assert_eq!(removed.map_err(|e| e.kind), end);
            told
        };
        assert_eq!(run(false, Ok(())), [Told::Safe]);
        assert_eq!(run(true, Ok(())), [Told::Writing, Told::Ended, Told::Safe]);
        assert!(run(false, Err(ErrorKind::Cancelled)).is_empty());
        let failed = run(true, Err(ErrorKind::Busy));
        assert_eq!(failed, [Told::Writing, Told::Ended]);
    }
}
