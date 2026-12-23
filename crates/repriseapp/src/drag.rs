//! Drag and drop through the data device: drags this program starts and drops it takes.

use crate::clipboard::{read_capped, read_capped_in};
use crate::draw::copy_pixels;
use crate::shmpool;
use crate::sizing::MAX_SIDE;
use crate::{
    Accept, Actions, BTN_LEFT, DragAction, DragOut, DropId, DropKind, Dropped, Event, Host, Mods,
    Offered, PointerInput, URI_LIST, WinId, dnd,
};
use reprisefs::dropdata::Mark;
use reprisefs::pipe::PasteBuf;
use reprisekit::raster::Canvas;
use smithay_client_toolkit::{
    data_device_manager::{
        WritePipe,
        data_device::DataDeviceHandler,
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{DataSourceHandler, DragSource},
    },
    reexports::calloop::timer::{TimeoutAction, Timer},
    shm::{
        Shm,
        slot::{Buffer, SlotPool},
    },
};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction,
        wl_data_offer::WlDataOffer, wl_data_source::WlDataSource, wl_surface,
    },
};

pub(crate) struct Outgoing {
    win: WinId,
    paths: Vec<PathBuf>,
    action: Option<DragAction>,
    dropped: bool,
    transfers: reprisebus::filetransfer::Transfers,
    staged: Option<crate::Staged>,
    pub(crate) icon: Option<DragIcon>,
    source: DragSource,
    /// The mime naming this drag ([`dnd::drag_mark`]).
    mark: Option<String>,
    /// The mimes the source offers; a request for another gets nothing.
    offered: Vec<String>,
}

pub(crate) struct DragIcon {
    surface: wl_surface::WlSurface,
    buffer: Buffer,
    _pool: SlotPool,
    pub(crate) scale: i32,
    grab: (i32, i32),
}

impl Drop for DragIcon {
    fn drop(&mut self) {
        self.surface.destroy();
    }
}

/// An shm buffer holding `image`'s device pixels.
fn icon_buffer(image: &Canvas, shm: &Shm) -> Option<(Buffer, SlotPool)> {
    let (dw, dh) = image.device_size();
    if dw == 0 || dh == 0 || dw > MAX_SIDE as u32 || dh > MAX_SIDE as u32 {
        return None;
    }
    let (dw, dh) = (dw as i32, dh as i32);
    let mut pool = shmpool::new_pool((dw * dh * 4) as usize, shm).ok()?;
    let (buffer, pixels) = shmpool::create_buffer(&mut pool, dw, dh).ok()?;
    copy_pixels(pixels, &image.pixels);
    Some((buffer, pool))
}

impl DragIcon {
    /// Shows a buffer drawn at another scale; the grab, in logical px, stays where it was.
    fn redraw(&self) {
        self.surface.set_buffer_scale(self.scale);
        if self.buffer.attach_to(&self.surface).is_err() {
            return;
        }
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        self.surface.commit();
    }

    /// Runs after `start_drag`, so the compositor's icon sees the offset commit.
    fn show(&self) {
        let (gx, gy) = self.grab;
        self.surface.set_buffer_scale(self.scale);
        if self.surface.version() >= 5 {
            if self.buffer.attach_to(&self.surface).is_err() {
                return;
            }
            self.surface.offset(-gx, -gy);
        } else {
            self.surface.attach(Some(self.buffer.wl_buffer()), -gx, -gy);
        }
        self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        self.surface.commit();
    }
}

pub(crate) struct Asked {
    pub(crate) win: WinId,
    pub(crate) offer: WlDataOffer,
    source: Actions,
}

/// So the dragging program never waits on a menu nobody answers.
const ASK_TIMEOUT: Duration = Duration::from_secs(60);

/// The sandboxed drop checks that may wait at once: a check has no deadline, so a hung portal
/// mount holds each one's thread.
const DROP_CHECKS_MAX: usize = 4;

pub(crate) struct Incoming {
    win: WinId,
    /// Held raw: SCTK's `DragOffer` refuses requests once the drag has
    /// left, and the compositor sends `leave` right after `drop`.
    offer: WlDataOffer,
    /// The enter's serial, which every `accept` names.
    serial: u32,
    mimes: Vec<String>,
    pos: (i32, i32),
    /// What the dragging program allows.
    source: Actions,
    action: Option<DragAction>,
    accept: Option<(Accept, &'static str)>,
    /// Whether the files read ahead of the drop were there; None until
    /// that read lands. It picks the mime a `DropKind::Uris` drop is read
    /// in (`dnd::drop_mime`).
    files: Option<bool>,
    /// Its files come through the document portal (`dnd::through_portal`):
    /// a sandboxed program's drag. They are never moved.
    portal: bool,
    /// The compositor's mark ([`Mark`]): a sandboxed program's URI list is then held to
    /// [`dnd::held_drop`] for its app, and its files are never moved.
    mark: Mark,
}

impl Host {
    pub(crate) fn start_drag(&mut self, win: WinId, out: DragOut) {
        if let Some(old) = self.drag_out.take() {
            self.drag_ended(old, false);
        }
        let (Some(manager), Some(device)) = (&self.data_device_manager, &self.data_device) else {
            return;
        };
        let Some(origin) = self
            .slots
            .iter()
            .find(|s| s.id == win)
            .map(|s| s.window.wl_surface().clone())
        else {
            return;
        };
        let transfers = reprisebus::filetransfer::Transfers::for_drag();
        let (mut mimes, actions) = match out.staged {
            None if out.moves_only => (vec![dnd::BIN_FILES], DndAction::Move),
            None => (dnd::source_mimes(transfers.offered()), DndAction::all()),
            Some(_) => {
                let mimes = [dnd::STAGED].into_iter().chain(dnd::source_mimes(false));
                (mimes.collect(), DndAction::Copy)
            }
        };
        let mark = dnd::drag_mark();
        mimes.extend(mark.as_deref());
        let offered = mimes.iter().map(|m| m.to_string()).collect();
        let source = manager.create_drag_and_drop_source(&self.qh, mimes, actions);
        let icon = self.drag_icon(&out.image, out.grab);
        source.start_drag(
            device,
            &origin,
            icon.as_ref().map(|i| &i.surface),
            self.press_serial,
        );
        if let Some(i) = &icon {
            i.show();
        }
        self.drag_out = Some(Outgoing {
            win,
            paths: out.paths,
            action: None,
            dropped: false,
            transfers,
            staged: out.staged,
            icon,
            source,
            mark,
            offered,
        });
    }

    /// A pointer button came up on one of this program's surfaces. A running drag takes every
    /// button, so once none is held a drag that has not dropped never started.
    pub(crate) fn pointer_released(&mut self) {
        if self.buttons_held > 0 {
            return;
        }
        if let Some(out) = self.drag_out.take_if(|o| !o.dropped) {
            self.drag_ended(out, false);
        }
    }

    fn drag_icon(&self, image: &Canvas, grab: (i32, i32)) -> Option<DragIcon> {
        let (buffer, pool) = icon_buffer(image, &self.shm)?;
        Some(DragIcon {
            surface: self.compositor.create_surface(&self.qh),
            buffer,
            _pool: pool,
            scale: image.scale(),
            grab,
        })
    }

    /// The compositor shows drag icon `surface` at `factor` now: the program draws its image
    /// again at that scale. False when `surface` is no drag icon.
    pub(crate) fn rescale_drag_icon(
        &mut self,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) -> bool {
        let Some(out) = &self.drag_out else {
            return false;
        };
        let Some(icon) = out.icon.as_ref().filter(|i| &i.surface == surface) else {
            return false;
        };
        let scale = factor.max(1);
        if icon.scale != scale {
            self.draw_drag_icon(scale);
        }
        true
    }

    /// The running drag's icon shows the program's image drawn again at `scale`.
    pub(crate) fn draw_drag_icon(&mut self, scale: i32) {
        let Some(win) = self.drag_out.as_ref().map(|o| o.win) else {
            return;
        };
        self.ctx.icons.set_scale(scale);
        let image = self.app.drag_image(win, scale, &mut self.ctx);
        if let Some(image) = image.filter(|i| i.scale() == scale)
            && let Some((buffer, pool)) = icon_buffer(&image, &self.shm)
            && let Some(icon) = self.drag_out.as_mut().and_then(|o| o.icon.as_mut())
        {
            // The old buffer goes once the new one is committed.
            let _old = (
                std::mem::replace(&mut icon.buffer, buffer),
                std::mem::replace(&mut icon._pool, pool),
            );
            icon.scale = scale;
            icon.redraw();
        }
    }

    fn drag_ended(&mut self, out: Outgoing, finished: bool) {
        if let Some(staged) = &out.staged {
            staged.end(finished);
        }
        let dropped = out.dropped;
        let action = if finished { out.action } else { None };
        let win = out.win;
        drop(out);
        self.send(win, Event::DragEnd { dropped, action });
    }

    fn drag_of(&mut self, source: &WlDataSource) -> Option<&mut Outgoing> {
        self.drag_out
            .as_mut()
            .filter(|o| o.source.inner() == source)
    }

    /// The program answered a drag over window `win`. An answer that
    /// changes nothing is not resent: `set_actions` makes the compositor
    /// pick the action again.
    pub(crate) fn drag_accept(&mut self, win: WinId, accept: Option<Accept>) {
        let Some(inc) = self.drag_in.as_mut().filter(|i| i.win == win) else {
            return;
        };
        let files = inc.files == Some(true);
        let answer = accept.and_then(|a| {
            let mime = dnd::drop_mime(&inc.mimes, a.kind, files, inc.portal)?;
            let a = Accept {
                actions: a
                    .actions
                    .read_as(mime == dnd::FILE_TRANSFER || inc.mark.sandboxed()),
                ..a
            }
            .answering(&inc.mimes);
            (a.actions != Actions::default()).then_some((a, mime))
        });
        if answer == inc.accept {
            return;
        }
        inc.accept = answer;
        let (mime, (actions, preferred)) = match answer {
            Some((a, mime)) => (Some(mime.to_string()), a.wl_actions()),
            None => (None, (DndAction::empty(), DndAction::empty())),
        };
        inc.offer.accept(inc.serial, mime);
        inc.offer.set_actions(actions, preferred);
    }

    /// The data of drop `d` arrived (None when the read failed):
    /// hand it over, then finish the drop, unless it asks and waits for
    /// `Reply::answer_drop`. A drop whose offer is gone, whose read
    /// failed, or that the window cannot take (closed, or behind a modal
    /// child) is cancelled, and the window hears a `DragLeave` naming it instead.
    fn land(&mut self, d: Landing, data: Option<Dropped>) {
        let Landing {
            win,
            drop,
            offer,
            pos: (x, y),
            source,
            action,
            ..
        } = d;
        let ev = data
            .filter(|_| offer.is_alive())
            .map(|data| Event::DragDrop {
                x,
                y,
                data,
                action,
                source,
                drop,
            });
        let Some(ev) = ev.filter(|ev| self.slot_of_id(win) && !self.gated(win, ev)) else {
            offer.destroy();
            self.send(win, Event::DragLeave { landed: Some(drop) });
            return;
        };
        if action == DragAction::Ask {
            let asked = Asked {
                win,
                offer: offer.clone(),
                source,
            };
            if let Some(old) = self.asked_drop.replace(asked) {
                self.cancel_asked(old);
            }
            let timed = offer.clone();
            let _ = self.loop_handle.insert_source(
                Timer::from_duration(ASK_TIMEOUT),
                move |_, _, host| {
                    if host.asked_drop.as_ref().is_some_and(|a| a.offer == timed)
                        && let Some(a) = host.asked_drop.take()
                    {
                        host.cancel_asked(a);
                    }
                    TimeoutAction::Drop
                },
            );
        }
        self.send(win, ev);
        if action != DragAction::Ask {
            offer.finish();
            offer.destroy();
        }
    }

    /// Settle the `Ask` drop with the user's choice, or cancel it: an
    /// offer destroyed unfinished cancels the drag at its source. A
    /// choice the source does not allow would leave the compositor no
    /// action to finish with (a protocol error), so it cancels too, and
    /// so does an offer already gone; the window hears `DropCancelled`.
    pub(crate) fn answer_drop(&mut self, action: Option<DragAction>) {
        let Some(asked) = self.asked_drop.take() else {
            return;
        };
        match action {
            Some(a @ (DragAction::Copy | DragAction::Move))
                if asked.source.has(a) && asked.offer.is_alive() =>
            {
                asked.offer.set_actions(a.to_wl(), a.to_wl());
                asked.offer.finish();
                asked.offer.destroy();
            }
            None | Some(DragAction::Ask) => asked.offer.destroy(),
            Some(_) => self.cancel_asked(asked),
        }
    }

    fn cancel_asked(&mut self, asked: Asked) {
        asked.offer.destroy();
        self.send(asked.win, Event::DropCancelled);
    }

    fn peek_files(&mut self, offer: WlDataOffer, mime: &'static str) {
        let pipe = match smithay_client_toolkit::data_device_manager::data_offer::receive(
            &offer,
            mime.to_string(),
        ) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("drag: no pipe for {mime}: {e}");
                return;
            }
        };
        read_capped(
            &self.loop_handle,
            pipe,
            reprisefs::pipe::PASTE_TIMEOUT,
            move |host: &mut Host, buf| {
                let Some(buf) = buf else {
                    return;
                };
                if mime == dnd::FILE_TRANSFER {
                    host.retrieve(buf.bytes(), move |host, paths| match paths {
                        Some(paths) => host.peeked(&offer, paths),
                        // No files through the portal (a source that sends
                        // its key only at the drop): the URI list.
                        None => {
                            let uris = host.drag_in.as_ref().is_some_and(|i| {
                                i.offer == offer && i.mimes.iter().any(|m| m == URI_LIST)
                            });
                            if uris {
                                host.peek_files(offer, URI_LIST);
                            }
                        }
                    });
                } else {
                    let paths = reprisefs::fileclip::decode(URI_LIST, buf.bytes()).paths;
                    let mark = (host.drag_in.as_ref())
                        .filter(|i| i.offer == offer)
                        .map_or(Mark::Host, |i| i.mark.clone());
                    let Mark::Sandboxed(app) = mark else {
                        return host.peeked(&offer, paths);
                    };
                    host.off_loop(
                        move || {
                            let root = reprisefs::dropdata::document_root();
                            if dnd::held_paths(&root, app.as_deref(), &paths) {
                                paths
                            } else {
                                Vec::new()
                            }
                        },
                        move |host, paths| host.peeked(&offer, paths),
                    );
                }
            },
        );
    }

    fn peeked(&mut self, offer: &WlDataOffer, paths: Vec<PathBuf>) {
        let Some(inc) = self.drag_in.as_mut().filter(|i| &i.offer == offer) else {
            return;
        };
        inc.files = Some(!paths.is_empty());
        let win = inc.win;
        self.send(win, Event::DragFiles { paths });
    }

    fn retrieve(
        &self,
        bytes: &[u8],
        done: impl FnOnce(&mut Host, Option<Vec<PathBuf>>) + Send + 'static,
    ) {
        let tx = self.portal_done.clone();
        reprisebus::filetransfer::retrieve_key(bytes, move |paths| {
            let _ = tx.send(Box::new(move |host| done(host, paths)));
        });
    }

    /// Runs `check` on a thread of its own and `done` on the loop with its answer: a check that
    /// opens files under the document portal can wait on the portal's mount. When no thread
    /// starts, or [`DROP_CHECKS_MAX`] still wait on a hung mount, `done` takes the refusal,
    /// `T::default()`.
    pub(crate) fn off_loop<T: Default + Send + 'static>(
        &mut self,
        check: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Host, T) + Send + 'static,
    ) {
        if self.drop_checks >= DROP_CHECKS_MAX {
            return done(self, T::default());
        }
        // The job crosses a channel once the thread runs, so a failed spawn still holds `done`.
        let (job_tx, job) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let spawned = std::thread::Builder::new()
            .name("drop check".into())
            .spawn(move || {
                if let Ok(run) = job.recv() {
                    run();
                }
            });
        if let Err(e) = spawned {
            log::warn!("drop check thread: {e}");
            return done(self, T::default());
        }
        self.drop_checks += 1;
        let tx = self.portal_done.clone();
        let _ = job_tx.send(Box::new(move || {
            let answer = check();
            let _ = tx.send(Box::new(move |host: &mut Host| {
                host.drop_checks -= 1;
                done(host, answer)
            }));
        }));
    }

    /// Reads the picture offered beside `link`: whole it is the drop, else the link is.
    fn read_picture(&mut self, d: Landing, mime: String, link: Dropped) {
        let pipe = (d.offer.is_alive())
            .then(|| {
                smithay_client_toolkit::data_device_manager::data_offer::receive(
                    &d.offer,
                    mime.clone(),
                )
            })
            .and_then(|pipe| pipe.map_err(|e| log::warn!("drop: no pipe: {e}")).ok());
        let Some(pipe) = pipe else {
            return self.hold_drop(d, Some(link));
        };
        read_capped_in(
            &self.loop_handle,
            pipe,
            reprisefs::pipe::PASTE_TIMEOUT,
            PasteBuf::capped(reprisefs::dragpicture::MAX_BYTES),
            move |host: &mut Host, buf| {
                let Some(buf) = buf else {
                    return host.hold_drop(d, Some(link));
                };
                let (beside, mark) = (link.clone(), d.mark.clone());
                host.off_loop(
                    move || {
                        let root = reprisefs::dropdata::document_root();
                        dnd::picture_drop(&root, &mark, &mime, buf.bytes(), beside)
                    },
                    move |host, picture| match picture {
                        Some(picture) => host.land(d, Some(picture)),
                        None => host.hold_drop(d, Some(link)),
                    },
                );
            },
        );
    }

    /// Lands `data`, a sandboxed program's only as [`dnd::held_drop`] holds it.
    fn hold_drop(&mut self, d: Landing, data: Option<Dropped>) {
        let Mark::Sandboxed(app) = d.mark.clone() else {
            return self.land(d, data);
        };
        self.off_loop(
            move || {
                let root = reprisefs::dropdata::document_root();
                data.and_then(|data| dnd::held_drop(&root, data, app.as_deref()))
            },
            move |host, data| host.land(d, data),
        );
    }

    fn read_drop(&mut self, mut d: Landing, mime: &'static str) {
        let pipe = match smithay_client_toolkit::data_device_manager::data_offer::receive(
            &d.offer,
            mime.to_string(),
        ) {
            Ok(p) => p,
            Err(e) => {
                log::warn!("drop: no pipe for {mime}: {e}");
                d.offer.destroy();
                let landed = Some(d.drop);
                self.send(d.win, Event::DragLeave { landed });
                return;
            }
        };
        let wait = match d.staged {
            true => reprisefs::dropdata::STAGED_WAIT,
            false => reprisefs::pipe::PASTE_TIMEOUT,
        };
        read_capped(
            &self.loop_handle,
            pipe,
            wait,
            move |host: &mut Host, buf| match buf {
                Some(b) if mime == dnd::FILE_TRANSFER => {
                    host.retrieve(b.bytes(), move |host, paths| match paths {
                        Some(p) => {
                            let data = dnd::portal_drop(p, d.kind);
                            host.land(d, Some(data));
                        }
                        None if d.uris && d.offer.is_alive() => host.read_drop(d, URI_LIST),
                        None => host.land(d, None),
                    });
                }
                buf => {
                    let data = buf.map(|b| dnd::decode_drop(b.bytes(), d.kind, mime));
                    match (d.picture.take(), data) {
                        (Some(picture), Some(link)) => host.read_picture(d, picture, link),
                        (_, data) => host.hold_drop(d, data),
                    }
                }
            },
        );
    }
}

impl DataDeviceHandler for Host {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &wl_surface::WlSurface,
    ) {
        let Some(offer) = self
            .data_device
            .as_ref()
            .and_then(|d| d.data().drag_offer())
        else {
            return;
        };
        offer.accept_mime_type(offer.serial, None);
        // A v1 or v2 offer has no actions and no finish: the host takes
        // only drops it can settle, so such a drag is refused.
        if offer.inner().version() < 3 {
            return;
        }
        let Some(win) = self.slot_of(surface) else {
            return;
        };
        let mimes = offer.with_mime_types(|m| m.to_vec());
        let offered = Offered::from_mimes(&mimes);
        let action = DragAction::from_wl(offer.selected_action);
        let source = Actions::from_wl(offer.source_actions);
        let (x, y) = (x as i32, y as i32);
        // One dropped elsewhere and awaiting its finish is over.
        let mark = self.drag_out.as_ref().filter(|o| !o.dropped);
        let own = dnd::own_drag(&mimes, mark.and_then(|o| o.mark.as_deref()));
        let portal = dnd::through_portal(&mimes, own);
        let mark = Mark::of(&mimes);
        let source = source.read_as(portal || mark.sandboxed());
        let peek = dnd::peek_mime(&mimes, portal);
        self.drag_in = Some(Incoming {
            win,
            offer: offer.inner().clone(),
            serial: offer.serial,
            mimes,
            pos: (x, y),
            source,
            action,
            accept: None,
            files: None,
            portal,
            mark,
        });
        self.send(
            win,
            Event::DragEnter {
                x,
                y,
                offered,
                source,
                action,
                own,
            },
        );
        if let Some(mime) = peek.filter(|_| !own) {
            self.peek_files(offer.inner().clone(), mime);
        }
        // The program knows its own drag's files, the field or file dialog under the drag does not.
        if own
            && self.field_drag.is_some_and(|(over, _)| over == win)
            && let Some(paths) = self.drag_out.as_ref().map(|o| o.paths.clone())
        {
            self.send(win, Event::DragFiles { paths });
        }
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if let Some(inc) = self.drag_in.take() {
            self.send(inc.win, Event::DragLeave { landed: None });
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        let Some(inc) = self.drag_in.as_mut() else {
            return;
        };
        let (x, y) = (x as i32, y as i32);
        inc.pos = (x, y);
        let (win, action) = (inc.win, inc.action);
        self.send(win, Event::DragMotion { x, y, action });
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.retry_cut_trim();
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(inc) = self.drag_in.take() else {
            return;
        };
        // The window's wait judges the drop as the press it is, when the button comes up.
        let (x, y) = inc.pos;
        let press = Event::Pointer(PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        });
        let drop = DropId(self.next_drop);
        let landed = Event::DragLanded { x, y, drop };
        // A window behind a modal child refuses the drop now: it ends its drag as it lands.
        let held = self.app.holds_back(inc.win, &press) || self.gated(inc.win, &landed);
        let (Some((accept, mime)), Some(action), false) = (inc.accept, inc.action, held) else {
            inc.offer.destroy();
            self.send(inc.win, Event::DragLeave { landed: None });
            return;
        };
        self.next_drop += 1;
        let landing = Landing {
            win: inc.win,
            drop,
            uris: inc.mimes.iter().any(|m| m == URI_LIST),
            offer: inc.offer,
            pos: inc.pos,
            source: inc.source,
            kind: accept.kind,
            action,
            staged: !inc.mark.sandboxed() && reprisefs::dropdata::staged(&inc.mimes),
            mark: inc.mark,
            picture: (accept.kind == DropKind::Web && mime == dnd::MOZ_URL)
                .then(|| reprisefs::dragpicture::mime(&inc.mimes).map(str::to_string))
                .flatten(),
        };
        self.send(inc.win, landed);
        self.read_drop(landing, mime);
    }
}

struct Landing {
    win: WinId,
    drop: DropId,
    offer: WlDataOffer,
    pos: (i32, i32),
    source: Actions,
    kind: DropKind,
    action: DragAction,
    uris: bool,
    mark: Mark,
    /// Its files come out after the drag started, so the read waits for them longer.
    staged: bool,
    /// The type the picture beside a dropped link is read as, once the link is in.
    picture: Option<String>,
}

impl DataOfferHandler for Host {
    /// The dragging program changed what it allows. SCTK holds the
    /// offer's lock here, so only the raw offer is touched.
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        actions: DndAction,
    ) {
        if let Some(inc) = self.drag_in.as_mut().filter(|i| &i.offer == offer.inner()) {
            inc.source = Actions::from_wl(actions).read_as(inc.portal || inc.mark.sandboxed());
        }
    }

    /// The compositor picked another action for the drag over us. SCTK
    /// holds the offer's lock here, so only the raw offer is touched.
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        action: DndAction,
    ) {
        let Some(inc) = self.drag_in.as_mut().filter(|i| &i.offer == offer.inner()) else {
            return;
        };
        let action = DragAction::from_wl(action);
        if inc.action == action {
            return;
        }
        inc.action = action;
        let (win, (x, y)) = (inc.win, inc.pos);
        self.send(win, Event::DragMotion { x, y, action });
    }
}

impl DataSourceHandler for Host {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        mime: String,
        fd: WritePipe,
    ) {
        let clipboard = self
            .copy_source
            .as_ref()
            .is_some_and(|s| s.inner() == source);
        // A drag source that is no longer ours sends nothing, never the clipboard.
        let bytes: Arc<[u8]> = if clipboard {
            if let Some(offers) = &self.copy_clip {
                match offers.iter().find(|(m, _)| *m == mime) {
                    Some((_, bytes)) => bytes.as_slice().into(),
                    None => return,
                }
            } else {
                self.copy_text.clone()
            }
        } else if let Some(out) = self.drag_of(source) {
            if !out.offered.contains(&mime) {
                return;
            }
            // Each request is its own transfer: a target may read the key
            // while the drag passes over it and again at the drop.
            if let Some(staged) = out.staged.clone() {
                let names = mime == dnd::STAGED;
                let as_mime = if names { URI_LIST } else { &mime };
                let Some(bytes) = dnd::encode_files(&out.paths, as_mime) else {
                    return;
                };
                let files = mime == URI_LIST || mime == reprisefs::dropdata::GNOME_FILES;
                match names {
                    true => reprisefs::pipe::write_detached(fd.into(), bytes.into()),
                    false => staged.send(fd.into(), bytes.into(), files),
                }
                return;
            }
            if mime == dnd::FILE_TRANSFER {
                let fd: std::os::fd::OwnedFd = fd.into();
                out.transfers.send_key(out.paths.clone(), move |key| {
                    reprisefs::pipe::write_detached(fd, key.into())
                });
                return;
            }
            match dnd::encode_files(&out.paths, &mime) {
                Some(b) => b.into(),
                None => return,
            }
        } else {
            return;
        };
        // The receiver owns the pipe; the write must not stall the loop.
        reprisefs::pipe::write_detached(fd.into(), bytes);
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.drag_of(source).is_some() {
            if let Some(out) = self.drag_out.take() {
                self.drag_ended(out, false);
            }
        } else if self
            .copy_source
            .as_ref()
            .is_some_and(|s| s.inner() == source)
        {
            self.copy_source = None;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if let Some(out) = self.drag_of(source) {
            out.dropped = true;
        }
    }
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.drag_of(source).is_some()
            && let Some(out) = self.drag_out.take()
        {
            self.drag_ended(out, true);
        }
    }
    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        action: DndAction,
    ) {
        if let Some(out) = self.drag_of(source) {
            out.action = DragAction::from_wl(action);
        }
    }
}
