//! Computer's removable drives through UDisks2: opening an unmounted volume
//! mounts it first (a locked one asks for its passphrase and unlocks it
//! before that), and Eject safely removes the row's drive. A disk image
//! opens by mounting it and shows in Computer until ejected. Phones and
//! cameras mount and unmount through gvfs. The calls can wait on a polkit
//! prompt or the device, so they run as jobs and finish at a wake.

use crate::dialogs::Dialog;
use crate::place::{self, Place};
use crate::shares::Asking;
use crate::zipkey::Unlocks;
use crate::{Explorer, Follow};
use repriseapp::unlock::{self, Outcome, Unlock};
use repriseapp::{Ctx, Event, Reply};
use reprisefs::listing::Item;
use reprisefs::portable::{self, Device};
use reprisefs::udisks::{self, BadLabelChar, Disk, Error, ErrorKind, Mounting, Snapshot, Volume};
use reprisekit::tr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

impl Explorer {
    /// Take UDisks2's snapshots as it changes, so Computer gains and loses a
    /// drive that is plugged in or pulled out without a mount.
    pub(crate) fn follow_volumes(&mut self, wake: repriseapp::Waker) {
        let (moved, woken) = (self.mounts_moved.clone(), wake.clone());
        reprisefs::archive::sweep_at_unmounts(move || {
            moved.store(true, Ordering::Release);
            woken.wake();
        });
        let (tx, rx) = std::sync::mpsc::channel();
        reprisefs::udisks::follow(move |snap| {
            if tx.send(snap).is_ok() {
                wake.wake();
            }
        });
        self.volume_changes = Some(rx);
    }

    /// The latest snapshot `follow_volumes` posted, if any arrived.
    pub(crate) fn poll_volumes(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let snap = self.volume_changes.as_ref()?.try_iter().last()?;
        Some(self.volumes_changed(snap, ctx))
    }

    /// Computer and its Folders node re-list when `snap` differs from what they show, the Recycle
    /// Bin when a volume mounted or unmounted (for the drive's trash); elsewhere the drives are
    /// re-read if the mounts moved.
    pub(crate) fn volumes_changed(&mut self, snap: Snapshot, ctx: &mut Ctx) -> Reply {
        if snap == self.volumes {
            return Reply::none();
        }
        let mounts = |s: &Snapshot| -> Vec<std::path::PathBuf> {
            let mut m: Vec<_> = s.volumes.iter().flat_map(|v| v.mounts.clone()).collect();
            m.sort();
            m
        };
        let moved = mounts(&snap) != mounts(&self.volumes);
        self.volumes = snap;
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
        if self.place == Place::Computer || (moved && self.place == Place::RecycleBin) {
            return closed.and(self.refresh(ctx));
        }
        let r = match self.sync_drives(ctx) {
            true => self.relist_links(ctx),
            false => Reply::redraw(),
        };
        closed.and(r)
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
        let (tx, rx) = std::sync::mpsc::channel();
        reprisefs::portable::follow(move |devices| {
            if tx.send(devices).is_ok() {
                wake.wake();
            }
        });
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
        self.spawn_job(ctx, move || {
            let mounted = portable::mount(&d.uri);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match mounted {
                Ok(at) => ex.open_mounted(at, ctx),
                Err(e) => ex.message_box(
                    &tr!(
                        "volumes-mount-device-and-open-could-not-open-name",
                        name = d.name.as_str()
                    ),
                    crate::shares::gio_problem_text(&e, &d.name),
                    ctx,
                ),
            })
        });
        Reply::redraw()
    }

    /// Goes to `at`, in the folder of a phone, camera or share gvfs just mounted. gvfs lists the
    /// mount a moment later; till then it counts as a drive's mount already, so the Folders tree
    /// walks to it under Computer and not through Local Disk's gvfs folder.
    pub(crate) fn open_mounted(&mut self, at: std::path::PathBuf, ctx: &mut Ctx) -> Reply {
        let mount = reprisefs::netshare::mount_of(&at);
        if !self.drive_mounts.iter().any(|m| m == mount) {
            self.drive_mounts.push(mount.to_path_buf());
        }
        self.go(Place::Folder(at), ctx)
    }

    /// Eject on a mounted phone or camera: gvfs unmounts it, with balloons as [`Explorer::eject`]
    /// has them, and Computer shows it unmounted when gvfs says so. An unforced eject that fails as if in use asks before `force` drops what is
    /// open on it.
    pub(crate) fn eject_device(&mut self, d: Device, force: bool, ctx: &mut Ctx) -> Reply {
        let Some(at) = d.mount.clone() else {
            return Reply::none();
        };
        self.spawn_job(ctx, move || {
            let mut notice = None;
            let done = remove_telling(
                || reprisefs::netshare::unmount(&at, force),
                |told| tell_removal(&d.name, told, &mut notice),
            );
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                let title = tr!(
                    "volumes-eject-device-problem-ejecting-name",
                    name = d.name.as_str()
                );
                match done {
                    Ok(()) => Reply::none(),
                    Err(e) if !force && e.may_be_in_use() => {
                        let title = tr!("volumes-eject-device-title", name = d.name.as_str());
                        let text = tr!("volumes-eject-device-in-use", name = d.name.as_str());
                        ex.raise(Dialog::Question {
                            title,
                            text,
                            choices: vec![
                                tr!("volumes-eject-device-anyway"),
                                reprisekit::kit_tr!("cancel"),
                            ],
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
        });
        Reply::redraw()
    }

    /// Mount `v`, then go into where it landed; a locked `v` raises Unlock Drive instead. A refusal raises a box titled after the volume; a dismissed prompt raises nothing.
    pub(crate) fn mount_and_open(&mut self, v: Volume, ctx: &mut Ctx) -> Reply {
        let Some(udisks) = self.udisks.clone() else {
            return Reply::none();
        };
        let name = v.name(self.volumes.disk_of(&v));
        if v.locked() {
            let u = Unlock::open(v.path, &name, ctx);
            return self.raise(Dialog::Unlock(Box::new(u), Unlocks::Drive(None)));
        }
        self.spawn_job(ctx, move || {
            let mounted = udisks.mount(&v.path);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| match mounted {
                Ok(at) => ex.go(Place::Folder(at), ctx),
                Err(e) => ex.udisks_failed(
                    &tr!("volumes-mount-and-open-could-not-open-name", name = name),
                    Mounting::Drive,
                    &e,
                    ctx,
                ),
            })
        });
        Reply::redraw()
    }

    /// Unlock Drive's window. OK unlocks the container on a job, then mounts
    /// its cleartext volume and goes into it; a refused passphrase keeps the
    /// box up to try again.
    pub(crate) fn unlock_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::Unlock(u, unlocks)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        let clip = repriseapp::keys::form_clipboard(u.form.focused_edit(), &ev);
        let reply = match u.input(ev, ctx) {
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
                            Ok((Some(at), _)) if wanted => ex.unlocked(&volume, &name, Ok(at), ctx),
                            Err(e) if wanted => ex.unlocked(&volume, &name, Err(e), ctx),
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
        };
        reply.with_clipboard(clip)
    }

    fn unlocked(
        &mut self,
        volume: &str,
        name: &str,
        opened: Result<Result<std::path::PathBuf, Error>, Error>,
        ctx: &mut Ctx,
    ) -> Reply {
        let open = matches!(self.dialogs.up(), Some(Dialog::Unlock(u, Unlocks::Drive(_))) if u.volume == volume);
        match opened {
            Err(e) if e.kind != ErrorKind::Cancelled => {
                log::info!("unlocking {volume}: {e}");
                if let Some(Dialog::Unlock(u, unlocks)) = self.dialogs.up_mut().filter(|_| open) {
                    *unlocks = Unlocks::Drive(None);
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
                    Ok(Err(e)) => self.udisks_failed(
                        &tr!("volumes-unlocked-could-not-open-name", name = name),
                        Mounting::Drive,
                        &e,
                        ctx,
                    ),
                    Err(_) => Reply::none(),
                };
                Reply {
                    redraw_all: true,
                    ..reply
                }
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
        self.raise(Dialog::Confirm(crate::dialogs::Confirm {
            title: reprisefs::udisks::mount_title(),
            text: reprisefs::udisks::mount_text(&name),
            min_text_h: None,
            template: reprisekit::controls::dlgtemplate::Template::MessageBox,
            icon: crate::icons::IconSlot::chrome(&mut ctx.icons, repriseapp::WARNING_ICON, 32),
            paths: vec![path.clone()],
            erase: false,
            erase_each: Vec::new(),
            empty_bin: None,
            bin: None,
            focus: None,
            too_big: None,
            undo: None,
            script: None,
            mount: true,
            job: None,
            in_zip: None,
            consent: None,
            launcher: None,
            no_undo: None,
        }))
    }

    /// Mount: the selected disk image set up read-only and mounted, then its folder shown. A
    /// refusal or an image with nothing to mount raises a box.
    pub(crate) fn mount_image(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(it) = self.selected_disk_image() else {
            return Reply::none();
        };
        let path = it.path.clone();
        self.mount_image_at(path, ctx)
    }

    /// [`Explorer::mount_image`] for the disk image at `path`.
    pub(crate) fn mount_image_at(&mut self, path: std::path::PathBuf, ctx: &mut Ctx) -> Reply {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let title = tr!("volumes-mount-image-at-could-not-mount-name", name = name);
        let Some(udisks) = self.udisks.clone() else {
            return self.udisks_failed(&title, Mounting::Image, &Error::no_service(), ctx);
        };
        let image = path.clone();
        let started = self.spawn_job(ctx, move || {
            let mounted = udisks.mount_image(&image);
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                if let Some(i) = ex.mounting.iter().position(|p| *p == image) {
                    ex.mounting.remove(i);
                }
                ex.refresh_chrome(ctx);
                match mounted {
                    Ok(at) => ex.go(Place::Folder(at), ctx),
                    Err(e) => ex.udisks_failed(&title, Mounting::Image, &e, ctx),
                }
            })
        });
        if started {
            self.mounting.push(path);
            self.refresh_chrome(ctx);
        }
        Reply::redraw()
    }

    /// "Mounting <image>..." while a disk image is being set up, for the status bar and the
    /// details pane: one with nothing on it to mount takes seconds to fail.
    pub(crate) fn mounting_text(&self) -> Option<String> {
        let name = self.mounting.last()?.file_name()?.to_string_lossy();
        Some(tr!("volumes-mounting-image", name = name))
    }

    /// The item menu's Open on a disk image: its program, past the Mount default.
    pub(crate) fn open_in_program(&mut self, ctx: &mut Ctx) -> Reply {
        let Some(it) = self.selected_disk_image() else {
            return self.open_selected(ctx);
        };
        let (path, exec) = (it.path.clone(), it.exec);
        let how = reprisefs::program::Confirm::on_open(repriseconf::current().confirm_scripts);
        self.open_file(
            &path,
            exec,
            repriseconf::current().script_open,
            how,
            Follow::Here,
            ctx,
        )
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
            (Some(v), Some(was)) => v.path == was.path && v.disk == was.disk && same_volume(v, was),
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
        let now = (self.volumes.volume(&opened.path)).filter(|v| same_volume(v, opened))?;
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
        let title = tr!(
            "volumes-eject-selected-problem-ejecting-name",
            name = disk.map_or_else(|| v.name(None), |d| d.name())
        );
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
        let disk = disk.map(|d| (d.path.clone(), d.name()));
        self.spawn_job(ctx, move || {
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
            Box::new(move |ex: &mut Explorer, ctx: &mut Ctx| {
                let reply = ex.rescan(ctx);
                match removed.map_err(|e| reprisefs::udisks::eject_failed_text(&volume, &e)) {
                    Ok(()) | Err(None) => reply,
                    Err(Some(text)) => ex.message_box(&title, text, ctx),
                }
            })
        });
        Reply::redraw()
    }

    fn rescan(&mut self, ctx: &mut Ctx) -> Reply {
        if self.place == Place::Computer {
            return self.refresh(ctx);
        }
        self.mounts_seen.clear();
        match self.sync_drives(ctx) {
            true => self.relist_links(ctx),
            false => Reply::redraw(),
        }
    }

    /// The volume Rename relabels for Computer's row `i`: one whose file system UDisks2 can label
    /// and that is not the system's own.
    pub(crate) fn relabel_target(&self, i: usize) -> Option<Volume> {
        if self.place != Place::Computer {
            return None;
        }
        let it = self.items.get(i)?;
        place::row_volume(&self.volumes, it)
            .filter(|v| self.labelable(v))
            .cloned()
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
            return self.message_box(&tr!("volumes-relabel-rename"), drive_changed(), ctx);
        }
        if let Some(why) = refused_label(&picked.fs_type, &label) {
            self.open_relabel_box(i, picked, text, ctx);
            return self.message_box(&tr!("volumes-relabel-rename"), why, ctx);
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
        let title = tr!("volumes-relabel-rename");
        // An Apply before this one changed the label the sheet opened with, so the drive is
        // matched by what a label leaves alone.
        let now = (self.volumes.volume(&picked.path))
            .filter(|v| same_volume(v, &picked))
            .cloned();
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
            && let Some(p) = self.props.as_mut().filter(|p| p.id() == sheet)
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
                    Ok(()) => shown.and(ex.relabelled(ctx)),
                    Err(e) if e.kind == ErrorKind::Cancelled => shown,
                    Err(e) => {
                        log::info!("explorer: relabelling {}: {e}", picked.path);
                        let text = relabel_failed_text(&name, &picked.fs_type, &e);
                        let title = tr!("volumes-relabel-rename");
                        shown.and(ex.message_over(on.map(|(s, _)| s), &title, text, ctx))
                    }
                }
            })
        });
        Reply::redraw()
    }

    /// Sheet `sheet`, while up, once its label write ended with `wrote` set (if any): OK's sheet
    /// closes on it, Apply's holds it as its own and names the drive by it.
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
        let named = wrote.and_then(|label| self.drive_labelled(label));
        let unmounted = wrote.and_then(|label| self.volume_labelled(label));
        if let Some(p) = self.props.as_mut() {
            p.labelling = false;
            if let Some(label) = wrote {
                p.opened_name = label.to_string();
            }
            if let Some(d) = named {
                p.caption = d.name();
                p.drive = Some(d);
            } else if let Some(caption) = unmounted {
                p.caption = caption;
            }
            let on = p.dirty();
            p.sheet.set_apply_enabled(on);
        }
        // The answer lands on a wake, which redraws no window of its own.
        Reply::redraw_all()
    }

    /// The open sheet's drive once its label is `label`, told apart by its mount folder when
    /// another plugged-in drive now shares its name, as Computer names it after the rescan. A
    /// disk image without a label is named by UDisks2's name for its volume.
    pub(crate) fn drive_labelled(&self, label: &str) -> Option<reprisefs::places::Drive> {
        let p = self.props.as_ref()?;
        let mut d = p.drive.clone()?;
        let label = (!label.is_empty()).then(|| label.to_string());
        d.label = match p.volume.as_ref().filter(|v| v.image.is_some()) {
            Some(v) => Some(Volume { label, ..v.clone() }.name(None)),
            None => label,
        };
        let mut all: Vec<_> = (self.drives.iter())
            .filter(|o| o.mount != d.mount)
            .cloned()
            .collect();
        all.push(d);
        reprisefs::places::mark_twins(&mut all);
        all.pop()
    }

    /// The caption of the open sheet over an unmounted volume once its label is `label`: its
    /// row's name in Computer.
    fn volume_labelled(&self, label: &str) -> Option<String> {
        let p = self.props.as_ref().filter(|p| p.drive.is_none())?;
        let mut v = p.volume.clone()?;
        v.label = (!label.is_empty()).then(|| label.to_string());
        Some(place::volume_item(&self.volumes, &v).name)
    }

    /// Computer's refresh scans the drives again; elsewhere only the scan runs.
    fn relabelled(&mut self, ctx: &mut Ctx) -> Reply {
        if self.place == Place::Computer {
            return self.refresh(ctx);
        }
        self.mounts_seen.clear();
        self.sync_drives(ctx);
        Reply::redraw()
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
            let (app, (summary, body)) =
                (tr!("copy-ended-explorer"), udisks::writing_balloon(disk));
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
    let app = tr!("copy-ended-explorer");
    if let Err(e) = reprisebus::notify::notify(&app, DRIVE_ICON, &summary, &body) {
        log::warn!("explorer: the removal's balloon: {e}");
    }
}

/// Why a drive of `fs_type` cannot take `label`, asked before UDisks2 is.
fn refused_label(fs_type: &str, label: &str) -> Option<String> {
    // A label tool UDisks2 runs (e2label, fatlabel) may read a leading hyphen as an option.
    if label.starts_with('-') {
        return Some(leading_hyphen());
    }
    if let Some(bad) = reprisefs::udisks::label_refuses(fs_type, label) {
        return Some(bad_char_text(bad));
    }
    (reprisefs::udisks::label_limit(fs_type).filter(|l| !l.fits(label)))
        .map(|limit| too_long_text(Some(limit.max())))
}

/// Whether `it` is a disk image file, which opens by mounting.
pub(crate) fn is_disk_image(it: &Item) -> bool {
    !it.is_folder() && (it.mime.as_deref()).is_some_and(reprisefs::udisks::is_disk_image)
}

pub(crate) fn system_drive() -> String {
    tr!("volumes-system-drive-reprise-doesn-t-rename-the-system")
}
pub(crate) fn read_only_drive(name: &str) -> String {
    tr!("volumes-read-only-drive", name = name)
}
fn drive_changed() -> String {
    tr!("volumes-drive-changed-the-drive-changed-nothing-was-renamed")
}
fn leading_hyphen() -> String {
    tr!("volumes-leading-hyphen-a-drive-s-name-cannot-start")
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

/// The Rename box's balloon on a key past a drive name's `n` characters.
pub(crate) fn label_limit_text(n: usize) -> String {
    tr!("volumes-label-limit", n = n.to_string())
}

pub(crate) fn label_limit_title() -> String {
    tr!("volumes-label-limit-title")
}

fn too_long_text(limit: Option<usize>) -> String {
    match limit {
        Some(n) => tr!(
            "volumes-too-long-text-the-name-is-too-long-for",
            n = n.to_string()
        ),
        None => tr!("volumes-too-long-text-the-name-is-too-long-for-2"),
    }
}

/// Why a drive named `name` with an `fs_type` file system kept its label, for the Rename box.
/// UDisks2's own reason is put in words where its shape is known.
pub(crate) fn relabel_failed_text(name: &str, fs_type: &str, e: &Error) -> String {
    match e.kind {
        ErrorKind::Changed => drive_changed(),
        ErrorKind::TimedOut | ErrorKind::GaveUp | ErrorKind::NoService => e.message.clone(),
        ErrorKind::NotAuthorized => tr!(
            "volumes-relabel-failed-text-you-do-not-have-permission-to",
            name = name
        ),
        ErrorKind::Busy => {
            tr!(
                "volumes-relabel-failed-text-name-is-in-use-close-any",
                name = name
            )
        }
        _ if label_too_long(&e.message) => too_long_text(label_limit(&e.message, fs_type)),
        _ => tr!(
            "volumes-relabel-failed-text-cannot-rename-name",
            name = name
        ),
    }
}

/// libblockdev's "Label for VFAT filesystem must be at most 11 characters long.", or a plain
/// "too long".
fn label_too_long(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("too long") || (m.contains("at most") && m.contains("characters long"))
}

/// The longest label in characters: the number UDisks2's `message` names, else `fs_type`'s own.
fn label_limit(message: &str, fs_type: &str) -> Option<usize> {
    let named =
        (message.split("at most ").nth(1)).and_then(|rest| rest.split(' ').next()?.parse().ok());
    named.or(reprisefs::udisks::label_limit(fs_type).map(|l| l.max()))
}

/// Whether `v` is the volume `was` was, a label written since or not.
fn same_volume(v: &Volume, was: &Volume) -> bool {
    v.uuid == was.uuid && v.fs_type == was.fs_type && v.size == was.size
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
