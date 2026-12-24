//! The seat's selections: clipboard and primary selection. Reprise's own edit
//! fields copy by offering text ([`State::clip_copy`]) and paste by asking the
//! owner over a pipe ([`State::clip_paste`]); the event loop hands the text over
//! once it has all arrived, since reading in place would deadlock against a
//! client waiting on our flush. Desktop icons Cut or Copied go out as a selection
//! too ([`file_offers`]). X11 programs share both selections through Xwayland's
//! window manager (`xwayland`), held as [`Owner::X11`].

use std::sync::Arc;

use smithay::{
    input::Seat,
    reexports::calloop::{
        Interest, Mode, PostAction, RegistrationToken,
        generic::Generic,
        timer::{TimeoutAction, Timer},
    },
    wayland::selection::{
        SelectionHandler, SelectionSource, SelectionTarget,
        data_device::{
            clear_data_device_selection, current_data_device_selection_userdata,
            data_device_selection_alive, request_data_device_client_selection,
            set_data_device_selection,
        },
        primary_selection::{
            PrimarySelectionHandler, PrimarySelectionState, current_primary_selection_userdata,
            request_primary_client_selection, set_primary_selection,
        },
    },
    xwayland::xwm::XwmId,
};

use reprisefs::dropdata::{GNOME_FILES, Mark};
pub use reprisefs::fileclip::FileClip;
use reprisefs::fileclip::{self, KDE_CUT};
use reprisefs::pipe::{PASTE_TIMEOUT, PasteBuf};
use reprisescene::TreeId;

use crate::compositor::State;

pub const TEXT_MIMES: [&str; 4] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "TEXT",
];

pub type Offer = (String, Arc<[u8]>);

pub type Offers = Arc<[Offer]>;

#[derive(Clone, Debug)]
pub enum Owner {
    Reprise(Offers),
    /// An X11 claim, as the seat offered it (`xwayland::claims`).
    X11(XwmId, crate::xwayland::Offered),
}

impl Owner {
    pub fn is_x11(&self, xwm: XwmId) -> bool {
        matches!(self, Owner::X11(id, _) if *id == xwm)
    }
}

/// What a paste does with the clipboard's files once they are in.
type FilesDone = Box<dyn FnOnce(&mut State, FileClip)>;

pub struct Clip {
    pub primary: PrimarySelectionState,
    /// Read through [`State::clip_offered`].
    pub(crate) offered: Vec<String>,
    /// Who set the clipboard, or the recorded entry Reprise offers again: a sandboxed program's
    /// mark names its portal app.
    pub(crate) mark: Mark,
    /// The types a client's or an X11 program's primary selection offers.
    pub(crate) primary_offered: Vec<String>,
    /// The field whose pick [`State::settle_pick`] offers ([`State::follow_pick_field`]).
    pick_field: Option<PasteTarget>,
    paste: Option<Paste>,
    /// Counts clipboard changes, so a paste read in steps reads all from one selection.
    changes: u64,
    dirty: bool,
    #[cfg(test)]
    relayouts: usize,
    /// The newest paste waiting for its files off the loop (a portal key's, or a sandboxed list's
    /// check), by serial.
    portal_paste: Option<(u64, FilesDone)>,
    portal_serial: u64,
}

impl Clip {
    pub fn new(dh: &smithay::reexports::wayland_server::DisplayHandle) -> Clip {
        Clip {
            primary: PrimarySelectionState::new::<State>(dh),
            offered: Vec::new(),
            mark: Mark::Host,
            primary_offered: Vec::new(),
            pick_field: None,
            paste: None,
            changes: 0,
            dirty: false,
            #[cfg(test)]
            relayouts: 0,
            portal_paste: None,
            portal_serial: 0,
        }
    }
}

/// One opening of a field of Reprise's own that asked for a paste: the dialog's id, the panel's
/// scene tree, the rename's serial, the balloon's serial. A paste answered once it closed is dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteTarget {
    Dialog(u64),
    Rename(u64),
    Launcher(TreeId),
    StartPanel(TreeId),
    ClipView(TreeId),
    EmojiView(TreeId),
    NotifyReply(u64),
    /// A Start menu row's rename box, by its menu's tree.
    StartRename(TreeId),
}

pub fn file_offers(clip: &FileClip) -> Option<Vec<Offer>> {
    let offers = fileclip::offers(clip)?;
    Some(
        offers
            .into_iter()
            .map(|(m, b)| (m.to_string(), Arc::from(b)))
            .collect(),
    )
}

/// Where a paste reads the selection's files from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Files {
    List(fileclip::Source),
    Portal,
}

/// `x11_app` is the focused X11 window's Flatpak app (`Some(Ok(None))` for a host window, an
/// error when its X client has no pid), `None` when no X11 window has focus; then
/// `wayland_focus` answers for the keyboard focus's client. An X11 window not told apart counts
/// as sandboxed, as an X11 drag does.
fn owner_sandboxed(
    x11_app: Option<Result<Option<String>, ()>>,
    wayland_focus: impl FnOnce() -> bool,
) -> bool {
    match x11_app {
        Some(Ok(app)) => app.is_some(),
        Some(Err(())) => true,
        None => wayland_focus(),
    }
}

/// A sandboxed program's files come through its document portal key when it offers one;
/// its file list is held to [`fileclip::sandboxed_list_taken`] once read.
fn files_from(offered: &[String], sandboxed: bool) -> Option<Files> {
    if sandboxed
        && offered
            .iter()
            .any(|m| m == reprisefs::dropdata::FILE_TRANSFER)
    {
        return Some(Files::Portal);
    }
    fileclip::source(offered).map(Files::List)
}

/// The waiting paste's `done` when `serial` is still the newest paste; an older paste's answer
/// leaves it waiting.
fn take_paste(slot: &mut Option<(u64, FilesDone)>, serial: u64) -> Option<FilesDone> {
    slot.take_if(|(s, _)| *s == serial).map(|(_, done)| done)
}

/// The largest picture a paste reads.
const MAX_IMAGE_BYTES: usize = 256 << 20;

/// The picture type a paste reads out of `offered`.
fn image_mime(offered: &[String]) -> Option<&'static str> {
    (reprisefs::stillfile::PASTE_MIMES.into_iter()).find(|m| offered.iter().any(|o| o == m))
}

fn own_image(offers: &[Offer]) -> Option<(&'static str, &Arc<[u8]>)> {
    (reprisefs::stillfile::PASTE_MIMES.into_iter()).find_map(|m| Some((m, answer(offers, m)?)))
}

pub fn own_files(offers: &[Offer]) -> Option<FileClip> {
    answer(offers, GNOME_FILES).map(|b| fileclip::decode(GNOME_FILES, b))
}

struct Paste {
    pipe: RegistrationToken,
    timer: RegistrationToken,
}

pub fn text_mime(offered: &[String]) -> Option<&'static str> {
    TEXT_MIMES
        .into_iter()
        .find(|m| offered.iter().any(|o| o == m))
}

pub fn text_offers(text: &Arc<[u8]>) -> Vec<Offer> {
    TEXT_MIMES
        .iter()
        .map(|m| (m.to_string(), text.clone()))
        .collect()
}

pub fn answer<'a>(offers: &'a [Offer], mime: &str) -> Option<&'a Arc<[u8]>> {
    offers.iter().find(|(m, _)| m == mime).map(|(_, b)| b)
}

#[derive(Debug, PartialEq, Eq)]
enum Got {
    More,
    Done,
    TooLarge,
}

fn read_some(mut pipe: impl std::io::Read, buf: &mut PasteBuf) -> Got {
    let mut chunk = [0u8; 16 * 1024];
    let read = match pipe.read(&mut chunk) {
        Ok(0) => Got::Done,
        Ok(n) if buf.push(&chunk[..n]) => Got::More,
        Ok(_) => Got::TooLarge,
        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => Got::More,
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Got::More,
        Err(e) => {
            log::debug!("paste: read: {e}");
            Got::Done
        }
    };
    zeroize::Zeroize::zeroize(&mut chunk);
    read
}

impl SelectionHandler for State {
    type SelectionUserData = Owner;

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        let mark = match source.as_ref().map(|s| s.client()) {
            Some(Some(c)) => crate::sandbox::client_mark(&c),
            Some(None) if self.clip_owner_sandboxed() => Mark::Sandboxed(None),
            Some(None) | None => Mark::Host,
        };
        // Smithay offers the selection to clients after this returns, so they see the mark.
        if let Some(s) = &source {
            s.edit_mime_types(|m| reprisefs::dropdata::mark_sandboxed(m, &mark));
        }
        let mimes = source.as_ref().map(|s| s.mime_types());
        match ty {
            SelectionTarget::Clipboard => {
                self.clip.offered = mimes.clone().unwrap_or_default();
                self.clip.mark = mark;
            }
            SelectionTarget::Primary => {
                self.clip.primary_offered = mimes.clone().unwrap_or_default()
            }
        }
        self.wayland_selection_to_x11(ty, mimes);
        if ty == SelectionTarget::Clipboard {
            self.clipboard_changed();
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: std::os::fd::OwnedFd,
        _: Seat<Self>,
        owner: &Owner,
    ) {
        match owner {
            Owner::Reprise(offers) => {
                if let Some(bytes) = answer(offers, &mime_type) {
                    reprisefs::pipe::write_detached(fd, bytes.clone());
                }
            }
            Owner::X11(_, from) => self.x11_selection_to_wayland(ty, *from, mime_type, fd),
        }
    }
}

impl PrimarySelectionHandler for State {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.clip.primary
    }
}

impl State {
    pub fn clip_copy(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.clip_offer(&TEXT_MIMES, Arc::from(text.as_bytes()));
    }

    pub fn clip_offer(&mut self, mimes: &[&str], bytes: Arc<[u8]>) {
        let offers = mimes
            .iter()
            .map(|m| (m.to_string(), bytes.clone()))
            .collect();
        self.clip_offer_each(offers, Mark::Host);
    }

    /// Offers `offers` as a copy of the program `mark` tells of, `Host` for Reprise's own.
    pub fn clip_offer_each(&mut self, offers: Vec<Offer>, mark: Mark) {
        let mimes: Vec<String> = offers.iter().map(|(m, _)| m.clone()).collect();
        self.clip.offered.clear();
        self.clip.mark = mark;
        self.wayland_selection_to_x11(SelectionTarget::Clipboard, Some(mimes.clone()));
        set_data_device_selection(
            &self.dh,
            &self.seat,
            mimes,
            Owner::Reprise(Offers::from(offers)),
        );
        self.clipboard_changed();
    }

    /// Offers `text`, a pick in one of Reprise's own fields, as the primary selection.
    pub fn clip_offer_primary(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let bytes: Arc<[u8]> = Arc::from(text.as_bytes());
        let offers: Offers = (TEXT_MIMES.iter())
            .map(|m| (m.to_string(), bytes.clone()))
            .collect();
        let mimes: Vec<String> = TEXT_MIMES.iter().map(|m| m.to_string()).collect();
        self.clip.primary_offered.clear();
        self.wayland_selection_to_x11(SelectionTarget::Primary, Some(mimes.clone()));
        set_primary_selection(&self.dh, &self.seat, mimes, Owner::Reprise(offers));
    }

    pub fn clip_clear(&mut self) {
        self.clip.offered.clear();
        self.wayland_selection_to_x11(SelectionTarget::Clipboard, None);
        clear_data_device_selection(&self.dh, &self.seat);
        self.clipboard_changed();
    }

    /// Someone else's selection or a new one of Reprise's. Smithay tells
    /// `new_selection` before the seat holds the new source, so the relayout and
    /// the history record wait for the next idle pass, once for every change before it.
    pub(crate) fn clipboard_changed(&mut self) {
        self.clip.changes += 1;
        self.abandon_history_read();
        if std::mem::replace(&mut self.clip.dirty, true) {
            return;
        }
        self.handle.insert_idle(|state| {
            state.clip.dirty = false;
            #[cfg(test)]
            {
                state.clip.relayouts += 1;
            }
            state.relayout_desktop();
            state.record_selection();
        });
    }

    /// The types a client's clipboard offers. Smithay drops a destroyed source (its client
    /// gone) without a `new_selection`, so a source no longer held offers nothing.
    pub(crate) fn clip_offered(&self) -> &[String] {
        if data_device_selection_alive(&self.seat) {
            &self.clip.offered
        } else {
            &[]
        }
    }

    /// Whether the focused window's program runs sandboxed: the focus rule for an X11 selection
    /// (a file list's mark also waits for a census, `xwayland::claims`), and the owner of a
    /// Wayland source whose client is gone.
    pub(crate) fn clip_owner_sandboxed(&self) -> bool {
        owner_sandboxed(self.focused_x11_app(), || {
            // Smithay takes a data device selection only from the client holding the keyboard.
            let focus = self.seat.get_keyboard().and_then(|k| k.current_focus());
            focus.is_some_and(|f| crate::sandbox::resource_sandboxed(&f))
        })
    }

    /// The focused window's [`crate::sandbox::window_app`], None when no X11 window has focus.
    pub(crate) fn focused_x11_app(&self) -> Option<Result<Option<String>, ()>> {
        self.focused
            .and_then(|w| self.win(w))
            .filter(|w| w.x11().is_some())
            .map(crate::sandbox::window_app)
    }

    /// The files Reprise's clipboard holds; None for a sandboxed program's list, which is never
    /// carried out as a cut.
    pub fn own_file_clip(&self) -> Option<FileClip> {
        if self.clip.mark.sandboxed() {
            return None;
        }
        own_files(&self.own_offers()?)
    }

    pub fn clip_has_files(&self) -> bool {
        match self.own_offers() {
            // No stat: a file gone since is skipped by the paste. A sandboxed list greys Paste, as
            // only the portal's mount tells whether it lends the documents to the list's program.
            Some(offers) => own_files(&offers)
                .is_some_and(|c| !c.paths.is_empty() && !self.clip.mark.sandboxed()),
            // A sandboxed list is refused unless every path is in a document the portal lends its
            // program, which only reading the offer tells, so Paste greys for it.
            None => match files_from(self.clip_offered(), self.clip.mark.sandboxed()) {
                Some(Files::List(_)) => !self.clip.mark.sandboxed(),
                Some(Files::Portal) => true,
                None => false,
            },
        }
    }

    /// What the clipboard offers the desktop's and a file's Paste rows.
    pub fn clip_pastable(&self) -> crate::desktopview::Pastable {
        use crate::desktopview::Pastable;
        if self.clip_has_files() {
            Pastable::Files
        } else if self.clip_has_image() {
            Pastable::Picture
        } else {
            Pastable::Nothing
        }
    }

    /// Whether the clipboard holds a picture a paste saves ([`reprisefs::stillfile::PASTE_MIMES`]).
    pub fn clip_has_image(&self) -> bool {
        match self.own_offers() {
            Some(offers) => own_image(&offers).is_some(),
            None => image_mime(self.clip_offered()).is_some(),
        }
    }

    /// Hand the clipboard's picture and its type to `done`: Reprise's own at once, a client's once
    /// read. Nothing without one.
    pub fn clip_image(&mut self, done: impl FnOnce(&mut State, &'static str, Vec<u8>) + 'static) {
        if let Some(offers) = self.own_offers() {
            if let Some((mime, bytes)) = own_image(&offers) {
                done(self, mime, bytes.to_vec());
            }
            return;
        }
        let Some(mime) = image_mime(self.clip_offered()) else {
            return;
        };
        self.clip_read_capped(mime, MAX_IMAGE_BYTES, move |state, buf| {
            done(state, mime, buf.bytes().to_vec())
        });
    }

    /// Read the files on the clipboard and hand them to `done` once all arrived. A cut marked
    /// in [`KDE_CUT`] is read first, then the files.
    pub fn clip_files(&mut self, done: impl FnOnce(&mut State, FileClip) + 'static) {
        let mark = self.clip.mark.clone();
        if let Some(offers) = self.own_offers() {
            if let Some(clip) = own_files(&offers) {
                self.clip_taken_files(clip, mark, done);
            }
            return;
        }
        let source = match files_from(self.clip_offered(), mark.sandboxed()) {
            Some(Files::List(source)) => source,
            Some(Files::Portal) => return self.clip_portal_files(done),
            None => {
                log::debug!("paste: the clipboard offers no files");
                return;
            }
        };
        let changes = self.clip.changes;
        let read_files = move |state: &mut State, kde_cut: bool| {
            if state.clip.changes != changes {
                log::debug!("paste: the clipboard changed while its files were read");
                return;
            }
            state.clip_read(source.files, move |state, buf| {
                if state.clip.changes != changes {
                    log::debug!("paste: the clipboard changed while its files were read");
                    return;
                }
                let mut clip = fileclip::decode(source.files, buf.bytes());
                clip.cut |= kde_cut;
                state.clip_taken_files(clip, mark, done)
            });
        };
        if source.kde_cut {
            self.clip_read(KDE_CUT, move |state, buf| {
                read_files(state, fileclip::is_cut_marker(buf.bytes()))
            });
        } else {
            read_files(self, false);
        }
    }

    /// Trade the clipboard's document portal key for its files off the loop. The portal lends
    /// them read-only, so they are only ever copied.
    fn clip_portal_files(&mut self, done: impl FnOnce(&mut State, FileClip) + 'static) {
        self.clip.portal_serial += 1;
        let serial = self.clip.portal_serial;
        self.clip.portal_paste = Some((serial, Box::new(done)));
        self.clip_read(reprisefs::dropdata::FILE_TRANSFER, move |state, buf| {
            let bytes = buf.bytes().to_vec();
            state.spawn_fs_job(move || {
                let got = crate::dnddrop::portal_files(&bytes);
                Box::new(move |state| state.portal_answered(serial, got))
            });
        });
    }

    /// Hands `clip`, from a selection marked `mark`, to `done`. A sandboxed program's goes only
    /// once [`fileclip::sandboxed_list_taken`] took it, which reads the document portal's mount, so
    /// it is checked off the loop and ends as a portal paste.
    fn clip_taken_files(
        &mut self,
        clip: FileClip,
        mark: Mark,
        done: impl FnOnce(&mut State, FileClip) + 'static,
    ) {
        let Mark::Sandboxed(app) = mark else {
            return done(self, clip);
        };
        self.clip.portal_serial += 1;
        let serial = self.clip.portal_serial;
        self.clip.portal_paste = Some((serial, Box::new(done)));
        self.spawn_fs_job(move || {
            let root = crate::dnddrop::document_root();
            let got = match fileclip::sandboxed_list_taken(&root, app.as_deref(), &clip) {
                true => Ok(clip.paths),
                false => Err(std::io::Error::other(
                    "a sandboxed program's file list is refused",
                )),
            };
            Box::new(move |state| state.portal_answered(serial, got))
        });
    }

    /// Ends portal paste `serial`, running it with the files when the portal lent them.
    fn portal_answered(&mut self, serial: u64, got: std::io::Result<Vec<std::path::PathBuf>>) {
        let done = take_paste(&mut self.clip.portal_paste, serial);
        match got {
            Ok(paths) => {
                if let Some(done) = done {
                    done(self, FileClip { paths, cut: false });
                }
            }
            Err(e) => log::warn!("paste: {e}"),
        }
    }

    /// Who holds selection `ty`, when Reprise or an X11 program does.
    fn holder(&self, ty: SelectionTarget) -> Option<Owner> {
        match ty {
            SelectionTarget::Clipboard => {
                current_data_device_selection_userdata(&self.seat).map(|o| o.clone())
            }
            SelectionTarget::Primary => {
                current_primary_selection_userdata(&self.seat).map(|o| o.clone())
            }
        }
    }

    /// What Reprise answers a read of `mime` from selection `ty` with, while it holds it.
    pub(crate) fn own_answer(&self, ty: SelectionTarget, mime: &str) -> Option<Arc<[u8]>> {
        match self.holder(ty)? {
            Owner::Reprise(offers) => answer(&offers, mime).cloned(),
            Owner::X11(..) => None,
        }
    }

    pub fn own_offers(&self) -> Option<Offers> {
        match self.holder(SelectionTarget::Clipboard)? {
            Owner::Reprise(offers) => Some(offers),
            Owner::X11(..) => None,
        }
    }

    pub fn clip_paste(&mut self, target: PasteTarget) {
        self.selection_paste(SelectionTarget::Clipboard, target);
    }

    /// Pastes the primary selection's text into `target`, a field that took a middle press.
    pub fn clip_paste_primary(&mut self, target: PasteTarget) {
        self.selection_paste(SelectionTarget::Primary, target);
    }

    fn selection_paste(&mut self, ty: SelectionTarget, target: PasteTarget) {
        if let Some(Owner::Reprise(offers)) = self.holder(ty) {
            self.abandon_paste();
            if let Some(text) = TEXT_MIMES.into_iter().find_map(|m| answer(&offers, m)) {
                let text = String::from_utf8_lossy(text).into_owned();
                self.deliver_paste(target, text);
            }
            return;
        }
        let offered = match ty {
            SelectionTarget::Clipboard => self.clip_offered(),
            SelectionTarget::Primary => &self.clip.primary_offered,
        };
        let Some(mime) = text_mime(offered) else {
            log::debug!("paste: the {ty:?} selection offers no text ({offered:?})");
            return;
        };
        let done = move |state: &mut State, buf: PasteBuf| {
            let text = buf.into_text();
            if !text.is_empty() {
                state.deliver_paste(target, text);
            }
        };
        self.selection_read(ty, mime, reprisefs::pipe::MAX_PASTE_BYTES, done);
    }

    fn clip_read(&mut self, mime: &str, done: impl FnOnce(&mut State, PasteBuf) + 'static) {
        self.clip_read_capped(mime, reprisefs::pipe::MAX_PASTE_BYTES, done);
    }

    /// [`Self::clip_read`] of at most `cap` bytes.
    fn clip_read_capped(
        &mut self,
        mime: &str,
        cap: usize,
        done: impl FnOnce(&mut State, PasteBuf) + 'static,
    ) {
        self.selection_read(SelectionTarget::Clipboard, mime, cap, done);
    }

    /// Reads `mime` from selection `ty`, at most `cap` bytes, handing the bytes to `done` once
    /// its owner closes the pipe. The read under way ends only once the owner took this one.
    fn selection_read(
        &mut self,
        ty: SelectionTarget,
        mime: &str,
        cap: usize,
        done: impl FnOnce(&mut State, PasteBuf) + 'static,
    ) {
        let (read, write) = match std::io::pipe() {
            Ok(p) => p,
            Err(e) => {
                log::warn!("paste: pipe: {e}");
                return;
            }
        };
        if let Err(e) = self.request_selection(ty, mime, write.into()) {
            log::debug!("paste: {e}");
            return;
        }
        self.abandon_paste();
        let mut buf = PasteBuf::capped(cap);
        let mut done = Some(done);
        let pipe = self.handle.insert_source(
            Generic::new(read, Interest::READ, Mode::Level),
            move |_, pipe, state| {
                let got = read_some(&**pipe, &mut buf);
                if got == Got::More {
                    return Ok(PostAction::Continue);
                }
                // Before `done`, which may start the next read.
                if let Some(p) = state.clip.paste.take() {
                    state.handle.remove(p.timer);
                }
                if got == Got::TooLarge {
                    log::warn!("paste: the {ty:?} selection is larger than a paste; dropped");
                } else if let Some(done) = done.take() {
                    done(state, std::mem::take(&mut buf));
                }
                Ok(PostAction::Remove)
            },
        );
        let timer =
            self.handle
                .insert_source(Timer::from_duration(PASTE_TIMEOUT), move |_, _, state| {
                    log::warn!("paste: the {ty:?} selection's owner did not finish in time");
                    if let Some(p) = state.clip.paste.take() {
                        state.handle.remove(p.pipe);
                    }
                    TimeoutAction::Drop
                });
        match (pipe, timer) {
            (Ok(pipe), Ok(timer)) => self.clip.paste = Some(Paste { pipe, timer }),
            (pipe, timer) => {
                log::warn!("paste: cannot watch the pipe");
                for t in [pipe.ok(), timer.ok()].into_iter().flatten() {
                    self.handle.remove(t);
                }
            }
        }
    }

    pub(crate) fn request_clipboard(
        &mut self,
        mime: &str,
        fd: std::os::fd::OwnedFd,
    ) -> Result<(), String> {
        self.request_selection(SelectionTarget::Clipboard, mime, fd)
    }

    fn request_selection(
        &mut self,
        ty: SelectionTarget,
        mime: &str,
        fd: std::os::fd::OwnedFd,
    ) -> Result<(), String> {
        if let Some(Owner::X11(_, from)) = self.holder(ty) {
            self.x11_selection_to_wayland(ty, from, mime.into(), fd);
            return Ok(());
        }
        match ty {
            SelectionTarget::Clipboard => {
                request_data_device_client_selection(&self.seat, mime.into(), fd)
                    .map_err(|e| e.to_string())
            }
            SelectionTarget::Primary => {
                request_primary_client_selection(&self.seat, mime.into(), fd)
                    .map_err(|e| e.to_string())
            }
        }
    }

    fn abandon_paste(&mut self) {
        if let Some(p) = self.clip.paste.take() {
            self.handle.remove(p.pipe);
            self.handle.remove(p.timer);
        }
    }

    fn focused_paste_target(&self) -> Option<PasteTarget> {
        use crate::caret::Editor;
        match self.editor()? {
            Editor::Dialog => Some(PasteTarget::Dialog(self.dialogs.views.last()?.id)),
            Editor::Rename => self
                .desktop
                .as_ref()
                .filter(|d| d.rename.is_some())
                .map(|d| PasteTarget::Rename(d.rename_serial)),
            Editor::StartRename => Some(PasteTarget::StartRename(
                self.menus.get(self.start_renaming()?)?.tree,
            )),
            Editor::Launcher => Some(PasteTarget::Launcher(self.launcher.as_ref()?.tree)),
            Editor::StartPanel => Some(PasteTarget::StartPanel(self.start_panel.as_ref()?.tree)),
            Editor::ClipView => Some(PasteTarget::ClipView(self.panels.clipview.as_ref()?.tree)),
            Editor::EmojiView => Some(PasteTarget::EmojiView(self.panels.emojiview.as_ref()?.tree)),
            Editor::NotifyReply => {
                crate::notifyview::reply_serial(self).map(PasteTarget::NotifyReply)
            }
        }
    }

    fn selected_text(&self) -> String {
        use crate::caret::Editor;
        match self.editor() {
            Some(Editor::Dialog) => self
                .dialogs
                .views
                .last()
                .and_then(|v| v.dialog.focused_edit())
                .and_then(|e| e.copy_text()),
            Some(Editor::Rename) => self
                .desktop
                .as_ref()
                .and_then(|d| d.rename.as_ref())
                .map(|(_, edit)| edit.selected_text().to_string()),
            Some(Editor::StartRename) => (self.menus.iter())
                .find_map(|m| m.rename.as_ref())
                .map(|(_, edit)| edit.selected_text().to_string()),
            Some(Editor::Launcher) => self
                .launcher
                .as_ref()
                .map(|v| v.model.edit().selected_text().to_string()),
            Some(Editor::StartPanel) => self
                .start_panel
                .as_ref()
                .map(|v| v.model.edit().selected_text().to_string()),
            Some(Editor::ClipView) => self
                .panels
                .clipview
                .as_ref()
                .map(|v| v.model.edit().selected_text().to_string()),
            Some(Editor::EmojiView) => self
                .panels
                .emojiview
                .as_ref()
                .map(|v| v.model.edit().selected_text().to_string()),
            Some(Editor::NotifyReply) => {
                crate::notifyview::reply_edit(self).map(|e| e.selected_text().to_string())
            }
            None => None,
        }
        .unwrap_or_default()
    }

    pub fn clip_edit_key(&mut self, key: &reprisekit::textedit::EditKey) {
        use reprisekit::textedit::EditKey;
        match key {
            EditKey::Paste => {
                if let Some(target) = self.focused_paste_target() {
                    self.clip_paste(target);
                }
            }
            EditKey::Copy | EditKey::Cut => {
                let text = self.selected_text();
                self.clip_copy(&text);
            }
            _ => {}
        }
    }

    /// Offers the focused field's settled pick as the primary selection; called on the left
    /// button's release and on Shift's. Nothing is offered under the lock or in the greeter.
    pub fn settle_pick(&mut self) {
        self.follow_pick_field();
        let Some(target) = self.clip.pick_field else {
            return;
        };
        if let Some(text) = self.take_pick(target) {
            self.clip_offer_primary(&text);
        }
    }

    /// The field that may offer a pick: the one with the keyboard, none under the lock or in
    /// the greeter. A field that stops being it drops the pick it has not offered yet, so a
    /// later release cannot offer stale text over a newer primary selection.
    pub(crate) fn follow_pick_field(&mut self) {
        let now = match self.desktop_locked() || self.host == crate::compositor::Host::Greeter {
            true => None,
            false => self.focused_paste_target(),
        };
        if let Some(was) = self.clip.pick_field.filter(|&was| Some(was) != now) {
            self.take_pick(was);
        }
        self.clip.pick_field = now;
    }

    /// Field `target`'s pick, once it settles; None once the field closed.
    fn take_pick(&mut self, target: PasteTarget) -> Option<String> {
        match target {
            PasteTarget::Dialog(id) => (self.dialogs.views.iter_mut())
                .find(|v| v.id == id)?
                .dialog
                .settle_pick(),
            PasteTarget::Rename(serial) => (self.desktop.as_mut())
                .filter(|d| d.rename_serial == serial)?
                .rename
                .as_mut()?
                .1
                .settle_pick(),
            PasteTarget::Launcher(tree) => (self.launcher.as_mut())
                .filter(|v| v.tree == tree)?
                .model
                .settle_pick(),
            PasteTarget::StartPanel(tree) => (self.start_panel.as_mut())
                .filter(|v| v.tree == tree)?
                .model
                .settle_pick(),
            PasteTarget::ClipView(tree) => (self.panels.clipview.as_mut())
                .filter(|v| v.tree == tree)?
                .model
                .settle_pick(),
            PasteTarget::EmojiView(tree) => (self.panels.emojiview.as_mut())
                .filter(|v| v.tree == tree)?
                .model
                .settle_pick(),
            PasteTarget::NotifyReply(serial) => crate::notifyview::take_pick(self, serial),
            PasteTarget::StartRename(tree) => (self.menus.iter_mut())
                .find(|m| m.tree == tree)?
                .rename
                .as_mut()?
                .1
                .settle_pick(),
        }
    }

    fn deliver_paste(&mut self, target: PasteTarget, text: String) {
        let mut text = text;
        if self.focused_paste_target() != Some(target) {
            log::debug!("paste: the field it was asked for closed or lost the keyboard; dropped");
        } else {
            match target {
                PasteTarget::Dialog(_) => self.dialog_paste(&text),
                PasteTarget::Rename(_) => self.rename_paste(&text),
                PasteTarget::Launcher(_) => self.launcher_paste(&text),
                PasteTarget::StartPanel(_) => self.start_panel_paste(&text),
                PasteTarget::ClipView(_) => self.clipview_paste(&text),
                PasteTarget::EmojiView(_) => self.emoji_paste(&text),
                PasteTarget::NotifyReply(_) => crate::notifyview::paste(self, &text),
                PasteTarget::StartRename(_) => self.start_rename_edit(|e| {
                    e.paste(&text, &[]);
                }),
            }
        }
        zeroize::Zeroize::zeroize(&mut text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_portal_answer_runs_only_its_own_paste() {
        let mut slot: Option<(u64, FilesDone)> = Some((2, Box::new(|_, _| {})));
        assert!(take_paste(&mut slot, 1).is_none());
        assert!(slot.is_some(), "the newer paste still waits");
        assert!(take_paste(&mut slot, 2).is_some());
        assert!(slot.is_none());
    }

    #[test]
    fn a_failed_portal_answer_ends_its_paste() {
        let mut h = crate::harness::Harness::new();
        h.state.clip.portal_paste = Some((3, Box::new(|_, _| panic!("no files were lent"))));
        h.state
            .portal_answered(3, Err(std::io::Error::other("no file transfer key")));
        assert!(h.state.clip.portal_paste.is_none());
    }

    #[test]
    fn a_paste_asks_for_the_best_text_type_offered() {
        assert_eq!(
            text_mime(&strs(&["TEXT", "text/plain", "image/png"])),
            Some("text/plain")
        );
        assert_eq!(
            text_mime(&strs(&["UTF8_STRING", "text/plain;charset=utf-8"])),
            Some("text/plain;charset=utf-8")
        );
        assert_eq!(text_mime(&strs(&["image/png", "text/uri-list"])), None);
    }

    #[test]
    fn each_offered_type_answers_with_its_own_bytes() {
        let text: Arc<[u8]> = Arc::from(&b"hello"[..]);
        let png: Arc<[u8]> = Arc::from(&b"\x89PNG"[..]);
        let mut offers = text_offers(&text);
        offers.push(("image/png".into(), png.clone()));
        assert_eq!(offers.len(), TEXT_MIMES.len() + 1);
        for m in TEXT_MIMES {
            assert_eq!(answer(&offers, m).map(|b| &b[..]), Some(&b"hello"[..]));
        }
        assert_eq!(answer(&offers, "image/png"), Some(&png));
        assert_eq!(answer(&offers, "text/html"), None);
    }

    #[test]
    fn desktop_files_are_offered_in_every_form_and_read_back_as_cut() {
        let clip = FileClip {
            paths: vec!["/d/a b.txt".into()],
            cut: true,
        };
        let offers = file_offers(&clip).expect("one path");
        assert_eq!(answer(&offers, KDE_CUT).map(|b| &b[..]), Some(&b"1"[..]));
        assert_eq!(own_files(&offers), Some(clip));
        assert_eq!(file_offers(&FileClip::default()), None, "nothing to offer");
    }

    /// Turns the loop until the clipboard history holds `n` entries.
    fn recorded(h: &mut crate::harness::Harness, n: usize) {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while h.state.panels.history.history.entries().count() < n {
            assert!(std::time::Instant::now() < end, "never recorded");
            h.run_for(5);
        }
    }

    #[test]
    fn a_destroyed_source_leaves_its_recorded_copy_and_paste_greys_without_one() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let source = c.copy(&["text/plain"], b"kept");
        h.roundtrip(&mut c);
        recorded(&mut h, 1);
        source.destroy();
        h.roundtrip(&mut c);
        assert!(h.state.clip_has_text(), "the recorded copy stays pastable");
        let own = h.state.own_offers().expect("Reprise holds the clipboard");
        assert_eq!(
            answer(&own, "text/plain").map(|b| &b[..]),
            Some(&b"kept"[..])
        );

        let source = c.copy(&["text/plain"], b"");
        h.roundtrip(&mut c);
        assert!(h.state.clip_has_text(), "the client's text is pastable");
        h.run_for(20);
        source.destroy();
        h.roundtrip(&mut c);
        assert!(
            !h.state.clip_has_text(),
            "a destroyed source with nothing recorded offers no text"
        );

        c.copy(&["text/uri-list"], b"file:///tmp/a\r\n");
        h.roundtrip(&mut c);
        assert!(h.state.clip_has_files(), "the client's files are pastable");
        c.hang_up();
        h.run_for(50);
        assert!(!h.state.clip_has_files(), "a gone client offers no files");
        assert!(!h.state.clip_has_text(), "nor the older recorded text");
    }

    #[test]
    fn a_held_selection_is_never_sent_a_probe_and_a_destroyed_one_offers_nothing() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let source = c.copy(&["", "text/plain"], b"");
        h.roundtrip(&mut c);
        h.run_for(20);
        h.roundtrip(&mut c);
        assert_eq!(h.state.clip_offered(), strs(&["", "text/plain"]));
        source.destroy();
        h.roundtrip(&mut c);
        assert!(h.state.clip_offered().is_empty(), "Paste offers nothing");
        assert!(h.state.clip.offered.is_empty(), "the record is cleared");
        assert_eq!(h.state.panels.history.history.entries().count(), 0);
        h.roundtrip(&mut c);
        assert!(
            !c.side.source_sends.iter().any(|m| m.is_empty()),
            "the source is never asked for the empty type: {:?}",
            c.side.source_sends
        );
    }

    #[test]
    fn a_thousand_copies_in_one_roundtrip_relayout_and_record_once() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        h.run_for(20);
        let before = h.state.clip.relayouts;
        let _sources: Vec<_> = (0..1000)
            .map(|i| c.copy(&["text/plain"], format!("copy {i}").as_bytes()))
            .collect();
        h.roundtrip(&mut c);
        recorded(&mut h, 1);
        h.run_for(50);
        assert_eq!(h.state.clip.relayouts - before, 1, "one relayout");
        let entries: Vec<_> = h.state.panels.history.history.entries().collect();
        assert_eq!(entries.len(), 1, "one history entry");
        assert_eq!(
            answer(&entries[0].offers, "text/plain").map(|b| &b[..]),
            Some(&b"copy 999"[..])
        );
    }

    #[test]
    fn a_sandboxed_programs_host_file_lists_are_refused_and_its_portal_key_taken() {
        use reprisefs::dropdata::{FILE_TRANSFER, URI_LIST};
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let root = crate::harness::scratch().join("sandboxed-paste");
        let desk = root.join("Desktop");
        std::fs::create_dir_all(&desk).unwrap();
        let host = root.join("thesis.odt");
        std::fs::write(&host, "host").unwrap();
        crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
        let mut c = h.connect_sandboxed();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let uri = format!("file://{}", host.display());
        let lists = [
            (vec![GNOME_FILES], format!("cut\n{uri}")),
            (vec![URI_LIST, KDE_CUT], format!("{uri}\r\n")),
        ];
        for (mimes, body) in &lists {
            c.copy(mimes, body.as_bytes());
            h.roundtrip(&mut c);
            assert!(!h.state.clip_has_files(), "{mimes:?} greys Paste");
            h.state.paste_on_desktop();
            h.wait_out(100);
            h.roundtrip(&mut c);
            h.wait_out(100);
            assert!(host.exists(), "{mimes:?} leaves the host file where it is");
            assert_eq!(std::fs::read_dir(&desk).unwrap().count(), 0, "{mimes:?}");
        }
        c.copy(&[FILE_TRANSFER, URI_LIST], uri.as_bytes());
        h.roundtrip(&mut c);
        assert!(h.state.clip_has_files(), "the portal key is pastable");
        assert_eq!(
            files_from(h.state.clip_offered(), h.state.clip.mark.sandboxed()),
            Some(Files::Portal)
        );
        let mut host_client = h.connect();
        h.map_toplevel(&mut host_client, "host.app", 300, 200);
        host_client.copy(&[URI_LIST], uri.as_bytes());
        h.roundtrip(&mut host_client);
        assert!(
            h.state.clip_has_files(),
            "a host program's list is pastable"
        );
    }

    #[test]
    fn a_gone_source_is_sandboxed_by_the_focused_x11_windows_app_whatever_the_wayland_focus() {
        let flatpak = Some(Ok(Some("org.example.App".to_string())));
        assert!(
            owner_sandboxed(flatpak.clone(), || false),
            "Flatpak X11 window"
        );
        assert!(owner_sandboxed(flatpak, || true));
        assert!(!owner_sandboxed(Some(Ok(None)), || true), "host X11 window");
        assert!(!owner_sandboxed(Some(Ok(None)), || false));
        assert!(owner_sandboxed(None, || true), "sandboxed Wayland focus");
        assert!(!owner_sandboxed(None, || false), "host Wayland focus");
    }

    #[test]
    fn a_gone_source_under_an_x11_window_with_no_pid_counts_as_sandboxed() {
        assert!(owner_sandboxed(Some(Err(())), || false));
    }

    #[test]
    fn a_sandboxed_programs_file_list_is_taken_only_for_uncut_documents_lent_to_it() {
        use reprisefs::dropdata::URI_LIST;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        let root = crate::dnddrop::test_document_root();
        let mut c = h.connect_in_flatpak("org.example.App");
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let exported = root.join("abc/x.png");
        let exported_uri = format!("file://{}", exported.display());
        let cases = [
            (
                vec![URI_LIST],
                format!("{exported_uri}\r\n"),
                true,
                "lent to it",
            ),
            (
                vec![URI_LIST],
                format!("file://{}\r\n", root.join("def/x.png").display()),
                false,
                "a document lent to another app",
            ),
            (
                vec![URI_LIST],
                format!("{exported_uri}\r\nfile:///home/u/.ssh/id_ed25519\r\n"),
                false,
                "a path outside the document portal",
            ),
            (
                vec![GNOME_FILES],
                format!("cut\n{exported_uri}"),
                false,
                "a cut",
            ),
        ];
        for (mimes, body, taken, what) in cases {
            c.copy(&mimes, body.as_bytes());
            h.roundtrip(&mut c);
            let expected = taken.then(|| vec![exported.clone()]);
            assert_eq!(clip_paths(&mut h, &mut c), expected, "{what}");
        }
    }

    /// The paths `clip_files` hands over for the clipboard selection `c` holds, or `None`.
    fn clip_paths(
        h: &mut crate::harness::Harness,
        c: &mut crate::harness::TestClient,
    ) -> Option<Vec<std::path::PathBuf>> {
        let got = std::rc::Rc::new(std::cell::RefCell::new(None));
        let sink = got.clone();
        h.state
            .clip_files(move |_, clip| *sink.borrow_mut() = Some(clip.paths));
        // A refused list never calls back: wait for the reads to end instead.
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            h.roundtrip(c);
            let reading = h.state.clip.paste.is_some() || h.state.clip.portal_paste.is_some();
            if got.borrow().is_some() || !reading {
                break;
            }
            assert!(
                std::time::Instant::now() < end,
                "the paste ends within 10 s"
            );
            h.run_for(5);
        }
        got.take()
    }

    const CUT_THESIS: &[u8] = b"cut\nfile:///home/u/thesis.odt";

    #[test]
    fn a_sandboxed_clipboard_managers_cut_host_files_are_refused_while_a_host_window_has_focus() {
        crate::sandbox::set_trusted(&["org.example.ClipManager".to_string()]);
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut manager = h.connect_in_flatpak("org.example.ClipManager");
        let mut host = h.connect();
        h.map_toplevel(&mut host, "host.app", 300, 200);
        manager.control_copy(&[GNOME_FILES], CUT_THESIS);
        h.roundtrip(&mut manager);
        assert!(
            h.state.clip.mark.sandboxed(),
            "the selection is the sandboxed manager's"
        );
        assert_eq!(clip_paths(&mut h, &mut manager), None);
    }

    #[test]
    fn a_host_clipboard_managers_files_are_taken_while_a_sandboxed_window_has_focus() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut manager = h.connect();
        let mut app = h.connect_sandboxed();
        h.map_toplevel(&mut app, "test.app", 300, 200);
        manager.control_copy(&[GNOME_FILES], CUT_THESIS);
        h.roundtrip(&mut manager);
        assert!(
            !h.state.clip.mark.sandboxed(),
            "the selection is the host manager's"
        );
        assert_eq!(
            clip_paths(&mut h, &mut manager),
            Some(vec![std::path::PathBuf::from("/home/u/thesis.odt")])
        );
    }

    #[test]
    fn a_recorded_cut_list_offered_again_keeps_its_owners_sandbox_rule() {
        use std::path::PathBuf;
        const THESIS: &str = "/home/u/thesis.odt";
        const NOTES: &str = "/home/u/notes.odt";
        const CUT_TWO: &[u8] = b"cut\nfile:///home/u/thesis.odt\nfile:///home/u/notes.odt";
        for sandboxed in [true, false] {
            let mut h = crate::harness::Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut c = if sandboxed {
                h.connect_sandboxed()
            } else {
                h.connect()
            };
            h.map_toplevel(&mut c, "test.app", 300, 200);
            let source = c.copy(&["text/plain", GNOME_FILES], CUT_TWO);
            h.roundtrip(&mut c);
            recorded(&mut h, 1);
            let entry = h.state.panels.history.history.entries().next().unwrap();
            assert_eq!(entry.mark.sandboxed(), sandboxed);
            assert!(
                answer(&entry.offers, GNOME_FILES).is_some(),
                "the list is recorded"
            );
            source.destroy();
            h.roundtrip(&mut c);
            assert!(h.state.own_offers().is_some(), "Reprise offers the entry");
            assert_eq!(h.state.clip.mark.sandboxed(), sandboxed);
            let expected = (!sandboxed).then(|| vec![PathBuf::from(THESIS), PathBuf::from(NOTES)]);
            assert_eq!(h.state.clip_has_files(), !sandboxed);
            assert_eq!(
                clip_paths(&mut h, &mut c),
                expected,
                "sandboxed: {sandboxed}"
            );

            h.state.cut_moved(&[PathBuf::from(THESIS)]);
            assert_eq!(h.state.clip.mark.sandboxed(), sandboxed);
            assert_eq!(h.state.clip_has_files(), !sandboxed);
            let left = (!sandboxed).then(|| FileClip {
                cut: true,
                paths: vec![PathBuf::from(NOTES)],
            });
            assert_eq!(h.state.own_file_clip(), left, "sandboxed: {sandboxed}");
        }
    }

    #[test]
    fn a_copy_outlives_the_program_that_made_it_unless_history_is_off() {
        const UTF8: &str = "text/plain;charset=utf-8";
        for history in [true, false] {
            let text = if history {
                ""
            } else {
                "[clipboard]\nhistory = false\n"
            };
            let config = crate::config::Config::parse(text).unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", 1024, 768);
            let mut a = h.connect();
            h.map_toplevel(&mut a, "test.a", 300, 200);
            a.copy(&[UTF8], b"from a");
            h.roundtrip(&mut a);
            if history {
                recorded(&mut h, 1);
            } else {
                h.run_for(20);
            }
            a.hang_up();
            h.run_for(50);

            let mut b = h.connect();
            b.data_device();
            h.map_toplevel(&mut b, "test.b", 300, 200);
            h.roundtrip(&mut b);
            if history {
                assert!(
                    b.selection_mimes().iter().any(|m| m == UTF8),
                    "b hears a text selection: {:?}",
                    b.selection_mimes()
                );
                assert_eq!(h.paste(&mut b, UTF8), b"from a");
            } else {
                assert_eq!(
                    b.side.selection, None,
                    "nothing is offered with history off"
                );
            }
        }
    }

    #[test]
    fn a_sandboxed_programs_selection_reaches_other_programs_marked_its_history_copy_too() {
        use reprisefs::dropdata::{SANDBOXED, SANDBOXED_APP, URI_LIST};
        const UTF8: &str = "text/plain;charset=utf-8";
        let app_mark = Mark::Sandboxed(Some("org.example.App".into()));
        let marked = |mimes: Vec<String>| Mark::of(&mimes) == app_mark;
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut app = h.connect_in_flatpak("org.example.App");
        h.map_toplevel(&mut app, "test.app", 300, 200);
        let list = b"copy\nfile:///home/u/.ssh/id_ed25519";
        app.copy_each(&[(UTF8, b"id_ed25519"), (GNOME_FILES, list)]);
        h.roundtrip(&mut app);
        recorded(&mut h, 1);

        let mut host = h.connect();
        host.data_device();
        h.map_toplevel(&mut host, "test.host", 300, 200);
        h.roundtrip(&mut host);
        let mimes = host.selection_mimes();
        assert!(mimes.iter().any(|m| m == GNOME_FILES), "{mimes:?}");
        assert!(marked(mimes), "the sandboxed program's own selection");

        app.hang_up();
        h.run_for(50);
        h.roundtrip(&mut host);
        let mimes = host.selection_mimes();
        assert!(mimes.iter().any(|m| m == GNOME_FILES), "{mimes:?}");
        assert!(marked(mimes), "the history's copy of it");

        let forged = format!("{SANDBOXED_APP}org.example.App");
        host.copy(&[URI_LIST, SANDBOXED, &forged], b"file:///home/u/x.png\r\n");
        h.roundtrip(&mut host);
        let mut other = h.connect();
        other.data_device();
        h.map_toplevel(&mut other, "test.other", 300, 200);
        h.roundtrip(&mut other);
        let mimes = other.selection_mimes();
        assert!(mimes.iter().any(|m| m == URI_LIST), "{mimes:?}");
        assert_eq!(
            Mark::of(&mimes),
            Mark::Host,
            "a host program's forged marks are taken off"
        );
    }

    #[test]
    fn a_paste_reads_until_the_owner_closes() {
        let (r, mut w) = std::io::pipe().unwrap();
        let mut buf = PasteBuf::default();
        std::io::Write::write_all(&mut w, b"abc").unwrap();
        assert_eq!(read_some(&r, &mut buf), Got::More);
        std::io::Write::write_all(&mut w, b"def").unwrap();
        drop(w);
        assert_eq!(read_some(&r, &mut buf), Got::More);
        assert_eq!(read_some(&r, &mut buf), Got::Done);
        assert_eq!(buf.bytes(), b"abcdef");
    }

    #[test]
    fn a_paste_past_the_limit_is_dropped() {
        let mut buf = PasteBuf::default();
        let big = vec![b'x'; reprisefs::pipe::MAX_PASTE_BYTES];
        assert!(buf.push(&big));
        assert_eq!(read_some(&b"y"[..], &mut buf), Got::TooLarge);
        assert_eq!(buf.bytes().len(), reprisefs::pipe::MAX_PASTE_BYTES);
    }
    /// Ctrl+V in the field `open` leaves with the keyboard, the copying client's answer held
    /// until `reopen` has closed that field and opened another of its kind.
    fn paste_answered_after(
        h: &mut crate::harness::Harness,
        open: impl FnOnce(&mut State),
        reopen: impl FnOnce(&mut State),
    ) -> crate::harness::TestClient {
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        c.copy(&["text/plain"], b"late");
        h.roundtrip(&mut c);
        recorded(h, 1);
        open(&mut h.state);
        h.state.clip_edit_key(&reprisekit::textedit::EditKey::Paste);
        h.dispatch();
        reopen(&mut h.state);
        answered(h, &mut c);
        c
    }

    /// The copying client answers the paste asked of it, and the loop reads it.
    fn answered(h: &mut crate::harness::Harness, c: &mut crate::harness::TestClient) {
        h.roundtrip(c);
        h.run_for(50);
        h.roundtrip(c);
    }

    #[test]
    fn a_paste_answered_after_its_box_closed_stays_out_of_the_next_box_of_its_kind() {
        type Open = fn(&mut State);
        type Text = fn(&State) -> Option<String>;
        let boxes: [(&str, Open, Open, Text); 4] = [
            (
                "Run",
                |s| {
                    s.config.launcher_files = false;
                    s.toggle_launcher();
                },
                |s| {
                    s.close_launcher();
                    s.toggle_launcher();
                },
                |s| {
                    s.launcher
                        .as_ref()
                        .map(|v| v.model.edit().text().to_string())
                },
            ),
            (
                "Start search",
                |s| s.toggle_start_panel_from_keys(),
                |s| {
                    s.close_start_panel();
                    s.toggle_start_panel_from_keys();
                },
                |s| {
                    s.start_panel
                        .as_ref()
                        .map(|v| v.model.edit().text().to_string())
                },
            ),
            (
                "clipboard history",
                |s| s.toggle_clipview(),
                |s| {
                    s.close_clipview();
                    s.toggle_clipview();
                },
                |s| (s.panels.clipview.as_ref()).map(|v| v.model.edit().text().to_string()),
            ),
            (
                "emoji picker",
                |s| s.toggle_emoji(),
                |s| {
                    s.close_emoji();
                    s.toggle_emoji();
                },
                |s| (s.panels.emojiview.as_ref()).map(|v| v.model.edit().text().to_string()),
            ),
        ];
        let mut wrong = Vec::new();
        for (name, open, reopen, text) in boxes {
            let mut config = crate::config::Config::default();
            config.startmenu_style = crate::config::StartMenuStyle::Glass;
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", 1024, 768);
            let mut c = paste_answered_after(&mut h, open, reopen);
            let late = text(&h.state);
            h.state.clip_edit_key(&reprisekit::textedit::EditKey::Paste);
            answered(&mut h, &mut c);
            let own = text(&h.state);
            if late.as_deref() != Some("") || own.as_deref() != Some("late") {
                wrong.push((name, late, own));
            }
        }
        assert!(
            wrong.is_empty(),
            "each second box stays empty, then takes its own paste: {wrong:?}"
        );
    }

    #[test]
    fn a_paste_answered_after_its_rename_ended_stays_out_of_the_next_rename_there() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let desk = crate::harness::scratch().join("late-rename-paste");
        std::fs::create_dir_all(&desk).unwrap();
        std::fs::write(desk.join("notes"), "").unwrap();
        crate::desktopview::create(&mut h.state, desk.clone(), Default::default(), None);
        h.state.rescan_desktop();
        let listed = |s: &State| {
            (s.desktop.as_ref()?.entries.iter()).position(|e| e.path == desk.join("notes"))
        };
        h.until("the file listed", |s| listed(s).is_some());
        let i = listed(&h.state).unwrap();
        paste_answered_after(
            &mut h,
            |s| s.begin_rename(i),
            |s| {
                s.cancel_rename();
                s.begin_rename(i);
            },
        );
        let rename = h.state.desktop.as_ref().and_then(|d| d.rename.as_ref());
        assert_eq!(rename.map(|(_, e)| e.text()), Some("notes"));
    }

    #[test]
    fn a_paste_answered_after_its_reply_was_sent_stays_out_of_the_next_reply() {
        use crate::tray::notify::INLINE_REPLY;
        let replies = |id: u32| {
            let mut n = crate::tray::Notification::new(id, format!("n{id}"), String::new());
            n.actions = vec![(INLINE_REPLY.into(), "Reply".into())];
            n.reply = Some(Box::new(crate::tray::Reply {
                placeholder: String::new(),
                send: crate::tray::reply_send(),
            }));
            n
        };
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        paste_answered_after(
            &mut h,
            |s| {
                crate::notifyview::show(s, replies(1));
                crate::notifyview::show(s, replies(2));
                crate::notifyview::invoke(s, 1, INLINE_REPLY);
                crate::notifyview::paste(s, "see you");
            },
            |s| {
                let enter = crate::dialogview::DialogKey {
                    syms: vec![crate::keys::KEY_Return],
                    mods: 0,
                    edit: None,
                };
                crate::notifyview::key(s, &enter);
                assert!(
                    s.notify.log.get(1).is_some_and(|e| e.replied),
                    "reply 1 sent"
                );
                crate::notifyview::invoke(s, 2, INLINE_REPLY);
            },
        );
        let typed = crate::notifyview::reply_edit(&h.state).map(|e| e.text());
        assert_eq!(typed, Some(""), "notification 2's reply field");
    }

    const KEY_LEFTSHIFT: u32 = 42;
    const KEY_LEFT: u32 = 105;
    const KEY_END: u32 = 107;

    fn tap(h: &mut crate::harness::Harness, code: u32) {
        h.key(code, true);
        h.key(code, false);
    }

    fn run_text(h: &crate::harness::Harness) -> String {
        let d = &h.state.dialogs.views[0].dialog;
        let edit = d.field_edit().expect("Run's field");
        edit.text().to_string()
    }

    /// Run's field at text offset `dx` from its left edge, in layout pixels.
    fn in_run_field(h: &crate::harness::Harness, dx: i32) -> (f64, f64) {
        let v = &h.state.dialogs.views[0];
        let field = v.dialog.field_rect().expect("a field");
        (
            f64::from(v.x + field.x + dx),
            f64::from(v.y + field.y + field.height / 2),
        )
    }

    #[test]
    fn a_pick_in_runs_field_becomes_the_primary_selection_clients_read() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state
            .open_dialog(crate::dialog::Dialog::run(&["hello world".into()]));
        let mut c = h.connect();
        c.control_device();
        h.roundtrip(&mut c);
        tap(&mut h, KEY_END);
        h.key(KEY_LEFTSHIFT, true);
        for _ in 0..5 {
            tap(&mut h, KEY_LEFT);
        }
        h.roundtrip(&mut c);
        assert!(
            c.side.primary.is_none(),
            "nothing offered while Shift is held"
        );
        h.key(KEY_LEFTSHIFT, false);
        h.roundtrip(&mut c);
        assert_eq!(
            h.paste_primary(&mut c, "text/plain;charset=utf-8"),
            b"world"
        );
        let (x, y) = in_run_field(&h, 6);
        h.click(x, y);
        h.click(x, y);
        h.roundtrip(&mut c);
        assert_eq!(h.paste_primary(&mut c, "UTF8_STRING"), b"hello ");
    }

    #[test]
    fn a_middle_click_in_runs_field_pastes_a_clients_primary_selection() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state
            .open_dialog(crate::dialog::Dialog::run(&["ab".into()]));
        let mut c = h.connect();
        let _source = c.control_primary(&["text/plain;charset=utf-8"], b"cd");
        h.roundtrip(&mut c);
        h.state.clip_copy("clipboard");
        let (x, y) = in_run_field(&h, 60);
        h.pointer_to(x, y);
        h.button(crate::input::BTN_MIDDLE, true);
        h.button(crate::input::BTN_MIDDLE, false);
        answered(&mut h, &mut c);
        assert_eq!(run_text(&h), "abcd");
    }

    /// Run opened with "hello world" and its last five letters picked by Shift, which is still
    /// held.
    fn run_with_a_held_pick() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state
            .open_dialog(crate::dialog::Dialog::run(&["hello world".into()]));
        tap(&mut h, KEY_END);
        h.key(KEY_LEFTSHIFT, true);
        for _ in 0..5 {
            tap(&mut h, KEY_LEFT);
        }
        h
    }

    #[test]
    fn a_pick_held_when_the_desktop_locks_is_dropped_and_never_offered() {
        let mut h = run_with_a_held_pick();
        crate::lockview::lock(&mut h.state);
        h.key(KEY_LEFTSHIFT, false);
        h.button(crate::input::BTN_LEFT, true);
        h.button(crate::input::BTN_LEFT, false);
        assert_eq!(
            h.state.own_answer(SelectionTarget::Primary, TEXT_MIMES[0]),
            None
        );
        let run = &mut h.state.dialogs.views[0].dialog;
        assert_eq!(run.settle_pick(), None, "the pick was dropped");
    }

    #[test]
    fn a_pick_held_when_its_field_loses_the_keyboard_is_never_offered_later() {
        let mut h = run_with_a_held_pick();
        let mut c = h.connect();
        let window = h.map_toplevel(&mut c, "test.app", 200, 150).id;
        let r = h.state.win(window).expect("the window").frame_rect();
        h.click(f64::from(r.x + r.width / 2), f64::from(r.y + r.height / 2));
        assert_eq!(
            h.state.focused,
            Some(window),
            "the click focuses the window"
        );
        h.key(KEY_LEFTSHIFT, false);
        let v = &h.state.dialogs.views[0];
        let (id, caption) = (v.id, v.layout.caption);
        let at = (
            v.x + caption.x + caption.width / 3,
            v.y + caption.y + caption.height / 2,
        );
        h.click(f64::from(at.0), f64::from(at.1));
        assert_eq!(
            h.state.focused_paste_target(),
            Some(PasteTarget::Dialog(id))
        );
        assert_eq!(
            h.state.own_answer(SelectionTarget::Primary, TEXT_MIMES[0]),
            None
        );
    }

    #[test]
    fn a_middle_click_on_a_gone_primary_selection_leaves_the_clipboard_paste_under_way() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        c.copy(&["text/plain"], b"late");
        let primary = c.control_primary(&["text/plain;charset=utf-8"], b"gone");
        h.roundtrip(&mut c);
        primary.destroy();
        h.roundtrip(&mut c);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        h.state.clip_edit_key(&reprisekit::textedit::EditKey::Paste);
        h.dispatch();
        let (x, y) = in_run_field(&h, 20);
        h.pointer_to(x, y);
        h.button(crate::input::BTN_MIDDLE, true);
        h.button(crate::input::BTN_MIDDLE, false);
        answered(&mut h, &mut c);
        assert_eq!(run_text(&h), "late");
    }

    #[test]
    fn a_middle_press_pastes_only_into_the_field_it_landed_on() {
        let mut config = crate::config::Config::default();
        config.startmenu_style = crate::config::StartMenuStyle::Glass;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.state.open_dialog(crate::dialog::Dialog::run(&[]));
        h.state.toggle_start_panel_from_keys();
        assert_eq!(
            h.state
                .focused_paste_target()
                .map(|t| matches!(t, PasteTarget::StartPanel(_))),
            Some(true),
            "the Start menu's search has the keys",
        );
        h.state.clip_offer_primary("cd");
        let d = &h.state.dialogs.views[0].dialog;
        let item = (d.form().unwrap().form.items.iter())
            .position(|it| it.id == reprisekit::controls::dlgtemplate::FIELD_IDS[1])
            .expect("Run's field");
        let hit = reprisekit::controls::form::Hit {
            item,
            part: reprisekit::controls::form::Part::Edit(0),
            x: 0,
        };
        h.state
            .dialog_middle_press(0, Some(crate::dialog::DialogHit::Control(hit)));
        h.dispatch();
        let search = h
            .state
            .start_panel
            .as_ref()
            .map(|v| v.model.edit().text().to_string());
        assert_eq!(search.as_deref(), Some(""));
    }

    fn connected(h: &crate::harness::Harness, c: &crate::harness::TestClient) -> bool {
        (h.state.dh.backend_handle())
            .get_client_data(c.server.id())
            .is_ok()
    }

    #[test]
    fn a_huge_offer_list_does_not_disconnect_the_next_program() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut next = h.connect();
        next.data_device();
        let next_window = h.map_toplevel(&mut next, "test.next", 300, 200);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let source = c.data_source(&["text/plain"], b"x");
        let long = "x".repeat(990);
        for i in 0..10_000 {
            source.offer(format!("application/x-{i:05}-{long}"));
            if i % 50 == 49 {
                h.roundtrip(&mut c);
            }
        }
        c.data_device().set_selection(Some(&source), 0);
        h.roundtrip(&mut c);

        h.state.focus_window(next_window.id);
        h.roundtrip(&mut next);
        h.roundtrip(&mut next);
        assert!(
            connected(&h, &next),
            "the program given the keyboard stays connected"
        );
        let heard = next.selection_mimes();
        assert!(
            heard.len() <= smithay::wayland::selection::MAX_MIME_TYPES,
            "at most 64 types are offered, got {}",
            heard.len()
        );
        assert_eq!(heard.first().map(String::as_str), Some("text/plain"));
    }

    #[test]
    fn a_source_set_as_the_selection_takes_no_more_types() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        h.map_toplevel(&mut c, "test.app", 300, 200);
        let source = c.copy(&["text/plain"], b"x");
        h.roundtrip(&mut c);
        source.offer("application/x-later".into());
        h.roundtrip(&mut c);

        let mut next = h.connect();
        next.data_device();
        h.map_toplevel(&mut next, "test.next", 300, 200);
        h.roundtrip(&mut next);
        assert_eq!(next.selection_mimes(), strs(&["text/plain"]));
    }

    #[test]
    fn a_primary_selection_set_through_data_control_takes_no_more_types() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let source = c.control_primary(&["text/plain"], b"x");
        h.roundtrip(&mut c);
        source.offer("application/x-later".into());
        h.roundtrip(&mut c);

        let mut manager = h.connect();
        manager.control_device();
        h.roundtrip(&mut manager);
        assert_eq!(manager.primary_mimes(), strs(&["text/plain"]));
    }

    #[test]
    fn a_drag_source_offers_at_most_64_types_and_none_once_dragged() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut b = h.connect();
        let target = h.map_toplevel(&mut b, "target.app", 300, 200);
        b.data_device();
        h.roundtrip(&mut b);
        let mut a = h.connect();
        let origin = h.map_toplevel(&mut a, "source.app", 300, 200);
        h.state.move_to(origin.id, 40, 40);
        h.state.move_to(target.id, 600, 400);
        let centre = |h: &crate::harness::Harness, id| {
            let w = h.state.win(id).expect("the window");
            let c = w.geom.client;
            (
                f64::from(w.x + c.x + c.width / 2),
                f64::from(w.y + c.y + c.height / 2),
            )
        };
        let (sx, sy) = centre(&h, origin.id);
        h.pointer_to(sx, sy);
        h.button(crate::input::BTN_LEFT, true);
        h.roundtrip(&mut a);
        let source = a.data_source(&["text/plain"], b"x");
        for i in 0..100 {
            source.offer(format!("application/x-{i}"));
        }
        source.set_actions(wayland_client::protocol::wl_data_device_manager::DndAction::Copy);
        let surface = a.side.shells[origin.shell].surface.clone();
        let serial = a.side.button_serial;
        a.data_device()
            .start_drag(Some(&source), &surface, None, serial);
        source.offer("application/x-later".into());
        h.roundtrip(&mut a);
        assert!(h.state.drag_running(), "the drag started");

        let (tx, ty) = centre(&h, target.id);
        h.pointer_to(tx, ty);
        h.roundtrip(&mut b);
        let heard = b.last_offer_mimes();
        assert_eq!(
            heard.len(),
            smithay::wayland::selection::MAX_MIME_TYPES,
            "the drag offers 64 types"
        );
        assert_eq!(heard.first().map(String::as_str), Some("text/plain"));
        assert!(!heard.iter().any(|m| m == "application/x-later"));
    }
}
