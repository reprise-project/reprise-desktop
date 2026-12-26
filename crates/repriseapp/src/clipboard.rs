//! Copy and paste: the clipboard, the primary selection and the text types a paste reads.

use crate::fielddrop::FILE_NAME;
use crate::pastewait::{Held, PASTE_HOLD, PasteId};
use crate::{Event, FileClip, Host, KeyInput, MAIN, Reply, WinId};
use reprisefs::dropdata::{self, FILE_TRANSFER, Mark};
use reprisefs::fileclip::Files;
use reprisefs::pipe::{PASTE_TIMEOUT, PasteBuf};
use reprisekit::controls::form::Event::Changed;
use reprisekit::textedit::EditKey;
use smithay_client_toolkit::{
    data_device_manager::{ReadPipe, data_offer::SelectionOffer},
    reexports::calloop::{LoopHandle, PostAction},
};
use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub(crate) const TEXT_MIME: &str = "text/plain;charset=utf-8";

impl Host {
    /// Read off the live offer, as `CLIPBOARD_TEXT` is.
    pub(crate) fn clipboard_text(&self) -> bool {
        self.selection_offer().is_some_and(|o| o.with_mime_types(text_mime).is_some())
    }

    /// The clipboard for a file dialog's File name
    /// ([`Extended::drop_file_dialog`](crate::Extended::drop_file_dialog)). Ctrl+C and Ctrl+X copy
    /// before the key reaches the dialog, so they return false. `true` when the program does not
    /// get `ev`.
    pub(crate) fn file_dialog_clipboard(&mut self, win: WinId, ev: &Event) -> bool {
        let Some(fd) = self.app.drop_file_dialog(win) else {
            return false;
        };
        match ev {
            Event::Key(KeyInput { edit: Some(EditKey::Copy | EditKey::Cut), .. }) => {
                let text = (fd.dlg.focused_edit())
                    .filter(|e| !e.is_secret())
                    .map(|e| e.selected_text().to_string())
                    .filter(|t| !t.is_empty());
                if let Some(t) = text {
                    self.copy(t);
                }
                false
            }
            Event::Key(KeyInput { edit: Some(EditKey::Paste), .. })
                if fd.dlg.focused_edit().is_some() =>
            {
                fd.dlg.ask_paste();
                self.apply(win, Reply { paste: true, ..Reply::none() });
                true
            }
            Event::Pasted(text) | Event::PastedPrimary(text) => {
                let pasted = fd.dlg.paste(text);
                let moved = pasted && fd.host.type_moved(fd.dlg);
                if pasted && let Some(s) = self.slot_mut(win) {
                    s.dirty = true;
                }
                if moved {
                    self.send(win, Event::FieldDropped(Changed(FILE_NAME)));
                }
                true
            }
            _ => false,
        }
    }

    /// What the program copies now is newer than every cut read and a copy still awaited.
    fn copies_anew(&mut self) {
        self.cut_reads.clear();
        self.copy_later.lose();
    }

    pub(crate) fn copy(&mut self, text: String) {
        self.copies_anew();
        let (Some(manager), Some(device)) = (&self.data_device_manager, &self.data_device) else {
            return;
        };
        let source =
            manager.create_copy_paste_source(&self.qh, [TEXT_MIME, "text/plain", "UTF8_STRING"]);
        source.set_selection(device, self.last_serial);
        self.copy_text = text.into_bytes().into();
        self.copy_clip = None;
        self.copy_source = Some(source);
    }

    pub(crate) fn copy_primary(&mut self, text: String) {
        self.primary.copy(&self.qh, text, self.last_serial);
    }

    pub(crate) fn paste_primary(&mut self, win: WinId) {
        if let Some(pipe) = self.primary.receive() {
            let id = self.await_paste(win);
            self.read_paste(id, pipe, PASTE_TIMEOUT, PasteBuf::default(), |buf| {
                buf.map(|b| Event::PastedPrimary(b.into_text().into()))
            });
        }
    }

    pub(crate) fn copy_files(&mut self, clip: FileClip) {
        if let Some(clip) = self.copy_later.land(clip, self.kb_on.is_some()) {
            self.copies_anew();
            self.offer_files(clip);
        }
    }

    /// Takes the clipboard with nothing in it to paste, so that `cancelled` tells when another
    /// program copies something before the files are there.
    pub(crate) fn copy_later(&mut self, taken: CopyLater) {
        self.copies_anew();
        self.offer(Vec::new());
        self.copy_later.wait(taken);
    }

    /// The keyboard is back, which the compositor requires for a change of the clipboard.
    pub(crate) fn offer_landed(&mut self) {
        if let Some(clip) = self.copy_later.take_landed() {
            self.offer_files(clip);
        }
    }

    /// Keeps the cut reads, for a trim of a cut this program offered.
    fn offer_files(&mut self, clip: FileClip) {
        if let Some(offers) = reprisefs::fileclip::offers(&clip) {
            self.offer(offers);
        }
    }

    fn offer(&mut self, offers: Vec<(&'static str, Vec<u8>)>) {
        let (Some(manager), Some(device)) = (&self.data_device_manager, &self.data_device) else {
            return;
        };
        let types = offers.iter().map(|(m, _)| *m).chain([own_files_mime()]);
        let source = manager.create_copy_paste_source(&self.qh, types);
        source.set_selection(device, self.last_serial);
        self.copy_clip = Some(offers);
        self.copy_text = Arc::default();
        self.copy_source = Some(source);
    }

    pub(crate) fn paste(&mut self, win: WinId) {
        let Some(offer) = self.selection_offer() else {
            return;
        };
        let Some(mime) = offer.with_mime_types(text_mime) else {
            return;
        };
        let Ok(read_pipe) = offer.receive(mime.to_string()) else {
            return;
        };
        let id = self.await_paste(win);
        self.read_paste(id, read_pipe, PASTE_TIMEOUT, PasteBuf::default(), move |buf| {
            buf.map(|b| Event::Pasted(pasted_text(mime, b).into()))
        });
    }

    /// A cut marked in [`reprisefs::fileclip::KDE_CUT`] is read first, then the files, both through
    /// the same offer.
    pub(crate) fn paste_files(&mut self, win: WinId) {
        use reprisefs::fileclip;
        let Some(offer) = self.selection_offer() else {
            return;
        };
        let mark = offer.with_mime_types(Mark::of);
        let source = match offer.with_mime_types(paste_source) {
            Some(Files::List(source)) => source,
            Some(Files::Portal) => return self.paste_portal_files(win, offer, mark),
            None => return,
        };
        if !source.kde_cut {
            return self.paste_files_as(win, &offer, None, source.files, false, mark);
        }
        let Ok(read_pipe) = offer.receive(fileclip::KDE_CUT.to_string()) else {
            return;
        };
        let id = self.await_paste(win);
        let asked = Instant::now();
        let reading = read_capped(
            &self.loop_handle,
            read_pipe,
            PASTE_TIMEOUT,
            move |host: &mut Host, buf| {
                let cut = buf.is_some_and(|b| fileclip::is_cut_marker(b.bytes()));
                let out = Some((id, asked));
                host.paste_files_as(win, &offer, out, source.files, cut, mark);
            },
        );
        if !reading {
            self.paste_wait.land(id, None);
        }
    }

    /// The list beside the key is read when the key brings no files, as one that was used up does.
    fn paste_portal_files(&mut self, win: WinId, offer: SelectionOffer, mark: Mark) {
        let Ok(pipe) = offer.receive(FILE_TRANSFER.to_string()) else {
            return;
        };
        let id = self.await_paste(win);
        let asked = Instant::now();
        let read = move |host: &mut Host, buf: Option<PasteBuf>| {
            let Some(buf) = buf else {
                return host.paste_landed(id, None);
            };
            host.retrieve(buf.bytes(), move |host, paths| {
                let list = offer.with_mime_types(reprisefs::fileclip::source);
                match (paths, list) {
                    (None, Some(list)) => {
                        let out = Some((id, asked));
                        host.paste_files_as(win, &offer, out, list.files, false, mark)
                    }
                    (paths, _) => {
                        let paths = paths.unwrap_or_default();
                        host.files_pasted(id, offer, FileClip { paths, cut: false })
                    }
                }
            });
        };
        if !read_capped(&self.loop_handle, pipe, PASTE_TIMEOUT, read) {
            self.paste_wait.land(id, None);
        }
    }

    /// `out` is a paste asked already, whose cut marker or portal key was read first: this read
    /// shares [`PASTE_TIMEOUT`] with that one's.
    fn paste_files_as(
        &mut self,
        win: WinId,
        offer: &SelectionOffer,
        out: Option<(PasteId, Instant)>,
        mime: &'static str,
        kde_cut: bool,
        mark: Mark,
    ) {
        let pipe = offer.receive(mime.to_string()).ok();
        let Some(pipe) = pipe else {
            if let Some((id, _)) = out {
                self.paste_landed(id, None);
            }
            return;
        };
        let (id, timeout) = match out {
            Some((id, asked)) => (id, PASTE_TIMEOUT.saturating_sub(asked.elapsed())),
            None => (self.await_paste(win), PASTE_TIMEOUT),
        };
        let offer = offer.clone();
        let reading = read_capped(&self.loop_handle, pipe, timeout, move |host: &mut Host, buf| {
            let Some(buf) = buf else {
                return host.paste_landed(id, None);
            };
            let Mark::Sandboxed(app) = mark else {
                let clip = pasted_files(mime, buf.bytes(), kde_cut);
                return host.files_pasted(id, offer, clip);
            };
            let bytes = buf.bytes().to_vec();
            host.off_loop(
                move || {
                    let clip = pasted_files(mime, &bytes, kde_cut);
                    let root = reprisefs::dropdata::document_root();
                    sandboxed_files(&root, app.as_deref(), clip)
                },
                move |host, clip| host.files_pasted(id, offer, clip),
            );
        });
        if !reading {
            self.paste_wait.land(id, None);
        }
    }

    fn files_pasted(&mut self, id: PasteId, offer: SelectionOffer, clip: FileClip) {
        let cut = (clip.cut).then(|| self.cut_reads.read(offer, clip.paths.clone()));
        self.paste_landed(id, Some(Event::PastedFiles(clip, cut)));
    }

    /// The compositor requires the keyboard for a change; without it the trim waits for
    /// [`Host::retry_cut_trim`].
    pub(crate) fn cut_moved(&mut self, done: CutMoved) {
        let Some((read, held)) = self.cut_reads.take(done.read) else {
            return;
        };
        let moved: HashSet<&PathBuf> = done.moved.iter().collect();
        let left: Vec<PathBuf> = (held.iter()).filter(|p| !moved.contains(p)).cloned().collect();
        let trim = Trim::of(left.clone(), offered_here(&read), self.exit);
        if trim == Trim::Keep {
            return;
        }
        if self.kb_on.is_some() && self.selection_offer().as_ref() == Some(&read) {
            return self.trim_cut(&held, trim);
        }
        self.cut_reads.defer(held, left);
        self.retry_cut_trim();
    }

    fn trim_cut(&mut self, held: &[PathBuf], trim: Trim) {
        match trim {
            Trim::Keep => {}
            Trim::Offer(paths) => {
                self.cut_reads.rekey(held, &paths);
                self.offer_files(FileClip { paths, cut: true });
            }
            Trim::Clear => {
                if let Some(device) = &self.data_device {
                    device.unset_selection(self.last_serial);
                }
            }
        }
    }

    /// With the keyboard, makes the deferred trim of the cut the clipboard still holds. Runs on
    /// each selection, which the compositor sends after every keyboard enter.
    pub(crate) fn retry_cut_trim(&mut self) {
        use reprisefs::fileclip;
        if !self.cut_reads.has_due() || self.kb_on.is_none() {
            return;
        }
        let Some(offer) = self.selection_offer() else {
            return;
        };
        let Some(source) = offer.with_mime_types(fileclip::source) else {
            return;
        };
        if !source.kde_cut {
            return self.settle_cut(offer, source.files, false);
        }
        let Ok(pipe) = offer.receive(fileclip::KDE_CUT.to_string()) else {
            return;
        };
        read_capped(&self.loop_handle, pipe, PASTE_TIMEOUT, move |host: &mut Host, buf| {
            let marked = buf.is_some_and(|b| fileclip::is_cut_marker(b.bytes()));
            host.settle_cut(offer, source.files, marked);
        });
    }

    /// [`Host::retry_cut_trim`] once the cut marker, if any, is read.
    fn settle_cut(&mut self, offer: SelectionOffer, mime: &'static str, marked: bool) {
        let Ok(pipe) = offer.receive(mime.to_string()) else {
            return;
        };
        read_capped(&self.loop_handle, pipe, PASTE_TIMEOUT, move |host: &mut Host, buf| {
            // A newer offer, or a leave, brings its own retry.
            let current = host.selection_offer().as_ref() == Some(&offer);
            let (Some(buf), true, true) = (buf, current, host.kb_on.is_some()) else {
                return;
            };
            let held = held_cut(reprisefs::fileclip::decode(mime, buf.bytes()), marked);
            if let Some(left) = host.cut_reads.settle(&held) {
                let trim = Trim::of(left, offered_here(&offer), host.exit);
                host.trim_cut(&held, trim);
            }
        });
    }

    pub(crate) fn copy_image(&mut self, png: Arc<Vec<u8>>) {
        self.copies_anew();
        let (Some(manager), Some(device)) = (&self.data_device_manager, &self.data_device) else {
            return;
        };
        let source = manager.create_copy_paste_source(&self.qh, [PNG_MIME]);
        source.set_selection(device, self.last_serial);
        self.copy_clip = Some(vec![(PNG_MIME, png.to_vec())]);
        self.copy_text = Arc::default();
        self.copy_source = Some(source);
    }

    /// Read the clipboard's picture for `win`; an empty `Event::PastedImage` when there is none
    /// or it is past [`MAX_IMAGE_BYTES`].
    pub(crate) fn paste_image(&mut self, win: WinId) {
        let pipe = self.selection_offer().and_then(|offer| {
            let mime = offer.with_mime_types(image_mime)?;
            offer.receive(mime.to_string()).ok()
        });
        let Some(pipe) = pipe else {
            self.send(win, Event::PastedImage(Vec::new()));
            return;
        };
        let id = self.await_paste(win);
        let buf = PasteBuf::capped(MAX_IMAGE_BYTES);
        self.read_paste(id, pipe, PASTE_TIMEOUT, buf, |buf| {
            Some(Event::PastedImage(buf.map(|b| b.bytes().to_vec()).unwrap_or_default()))
        });
    }

    pub(crate) fn selection_offer(&self) -> Option<SelectionOffer> {
        self.data_device.as_ref()?.data().selection_offer()
    }

    /// A paste for `win` is out: input waits on it until it lands, or for [`PASTE_HOLD`].
    fn await_paste(&mut self, win: WinId) -> PasteId {
        let id = self.paste_wait.begin(win);
        crate::timers::once(&self.loop_handle, PASTE_HOLD, move |host| {
            if host.paste_wait.release(id) {
                log::info!("paste: no answer in {PASTE_HOLD:?}; input goes on");
                host.replay_input();
            }
        });
        id
    }

    /// `make_event` gets None when the read failed. A pipe the loop refuses lands as nothing; the
    /// input it held goes on at the turn's end.
    fn read_paste(
        &mut self,
        id: PasteId,
        pipe: ReadPipe,
        timeout: Duration,
        buf: PasteBuf,
        make_event: impl FnOnce(Option<PasteBuf>) -> Option<Event> + 'static,
    ) {
        let reading =
            read_capped_in(&self.loop_handle, pipe, timeout, buf, move |host: &mut Host, buf| {
                host.paste_landed(id, make_event(buf))
            });
        if !reading {
            self.paste_wait.land(id, None);
        }
    }

    /// The answer goes to its window, then the input that waited on it.
    fn paste_landed(&mut self, id: PasteId, ev: Option<Event>) {
        self.paste_wait.land(id, ev);
        self.replay_input();
    }

    /// The pastes landed and the input that waited go on, up to one that asks for another paste.
    pub(crate) fn replay_input(&mut self) {
        while let Some((win, held)) = self.paste_wait.pop() {
            match held {
                Held::Event(ev) => self.send(win, ev),
                Held::Reader(req) => self.reader_request(win, req, false),
            }
        }
    }

    /// At a turn's end: drops the pastes out for closed windows, then hands on what none holds.
    pub(crate) fn settle_pastes(&mut self) {
        let open = |w: WinId| w == MAIN || self.slots.iter().any(|s| s.id == w);
        if self.paste_wait.close(open) {
            log::info!("paste: its window closed; dropped");
        }
        self.replay_input();
    }
}

/// Read `pipe` on the loop until its writer closes it. The writer is any client: an offer past the
/// cap, or still open after `timeout`, is dropped and `done` gets None. False when the loop refuses
/// the pipe; `done` then never runs.
pub(crate) fn read_capped<D: 'static>(
    handle: &LoopHandle<'static, D>,
    pipe: ReadPipe,
    timeout: Duration,
    done: impl FnOnce(&mut D, Option<PasteBuf>) + 'static,
) -> bool {
    read_capped_in(handle, pipe, timeout, PasteBuf::default(), done)
}

/// `buf`'s cap holds.
pub(crate) fn read_capped_in<D: 'static>(
    handle: &LoopHandle<'static, D>,
    pipe: ReadPipe,
    timeout: Duration,
    mut buf: PasteBuf,
    done: impl FnOnce(&mut D, Option<PasteBuf>) + 'static,
) -> bool {
    type Done<D> = Rc<RefCell<Option<Box<dyn FnOnce(&mut D, Option<PasteBuf>)>>>>;
    let done: Done<D> = Rc::new(RefCell::new(Some(Box::new(done))));
    let finish = |done: &Done<D>, data: &mut D, buf: Option<PasteBuf>| {
        let f = done.borrow_mut().take();
        if let Some(f) = f {
            f(data, buf);
        }
    };
    let on_read = done.clone();
    let token = handle.insert_source(pipe, move |_, pipe, data: &mut D| {
        let mut chunk = Zeroizing::new([0u8; 4096]);
        match (&**pipe).read(&mut chunk[..]) {
            Ok(0) | Err(_) => {
                finish(&on_read, data, Some(std::mem::take(&mut buf)));
                PostAction::Remove
            }
            Ok(n) if buf.push(&chunk[..n]) => PostAction::Continue,
            Ok(_) => {
                log::warn!("paste: offer too large; dropped");
                finish(&on_read, data, None);
                PostAction::Remove
            }
        }
    });
    let Ok(token) = token else {
        return false;
    };
    let remover = handle.clone();
    crate::timers::once(handle, timeout, move |data| {
        remover.remove(token);
        finish(&done, data, None);
    });
    true
}

const PNG_MIME: &str = "image/png";

const MAX_IMAGE_BYTES: usize = 256 << 20;

/// Best first: PNG, then the others the `image` crate reads, then JPEG XL and AVIF, which take a
/// reprise-decode run.
const IMAGE_MIMES: [&str; 11] = [
    PNG_MIME,
    "image/bmp",
    "image/x-bmp",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/tiff",
    "image/x-portable-pixmap",
    "image/x-icon",
    "image/jxl",
    "image/avif",
];

/// The type an image paste reads.
pub(crate) fn image_mime(types: &[String]) -> Option<&'static str> {
    IMAGE_MIMES.into_iter().find(|m| types.iter().any(|t| t == m))
}

/// Best first; `STRING` is X11's Latin-1.
const PASTE_MIMES: [&str; 5] = [TEXT_MIME, "text/plain", "UTF8_STRING", "TEXT", "STRING"];

pub(crate) fn pasted_text(mime: &str, buf: PasteBuf) -> String {
    if mime == "STRING" { buf.into_latin1_text() } else { buf.into_text() }
}

/// The type a text paste reads.
pub(crate) fn text_mime(types: &[String]) -> Option<&'static str> {
    PASTE_MIMES.into_iter().find(|m| types.iter().any(|t| t == m))
}

/// How a file paste reads what is offered.
pub(crate) fn paste_source(types: &[String]) -> Option<Files> {
    reprisefs::fileclip::files_from(types, dropdata::sandboxed(types))
}

/// What it holds as of the event being handled; nothing before a window first had the keyboard.
#[derive(Clone, Copy, Default)]
pub struct Clipboard {
    pub text: bool,
    pub files: bool,
    /// Offered by [`Reply::copy_files`], or the rest of a cut this program trimmed.
    pub own_files: bool,
    pub image: bool,
}

thread_local! {
    /// Set on the event loop's thread before each `App::event`.
    pub(crate) static CLIPBOARD: std::cell::Cell<Clipboard> = std::cell::Cell::default();
}

pub fn clipboard() -> Clipboard {
    CLIPBOARD.get()
}

/// For a program's tests, on the calling thread.
#[doc(hidden)]
pub fn fake_clipboard(set: impl FnOnce(&mut Clipboard)) {
    let mut c = CLIPBOARD.get();
    set(&mut c);
    CLIPBOARD.set(c);
}

fn pasted_files(mime: &str, bytes: &[u8], kde_cut: bool) -> FileClip {
    let mut clip = reprisefs::fileclip::decode(mime, bytes);
    clip.cut |= kde_cut;
    clip
}

/// None unless [`reprisefs::fileclip::sandboxed_list_taken`] takes the clip for the document portal
/// `app` below `root`. The check can wait on the portal's mount.
fn sandboxed_files(root: &Path, app: Option<&str>, clip: FileClip) -> FileClip {
    if !reprisefs::fileclip::sandboxed_list_taken(root, app, &clip) {
        log::info!("paste: a sandboxed program's file list is refused");
        return FileClip::default();
    }
    clip
}

/// A copy whose files are still to come ([`Reply::copy_later`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyLater(Rc<Cell<bool>>);

impl CopyLater {
    /// Something was copied since, in this program or another, so the files are not wanted.
    pub fn lost(&self) -> bool {
        self.0.get()
    }

    /// The host's part.
    pub fn lose(&self) {
        self.0.set(true);
    }
}

/// The copy the clipboard was taken for, with its files once they landed without the keyboard.
#[derive(Default)]
pub(crate) struct Awaited(Option<(CopyLater, Option<FileClip>)>);

impl Awaited {
    fn wait(&mut self, copy: CopyLater) {
        self.0 = Some((copy, None));
    }

    /// The files to offer now; without the `keyboard` a copy waited for keeps them.
    fn land(&mut self, clip: FileClip, keyboard: bool) -> Option<FileClip> {
        match &mut self.0 {
            Some((_, files)) if !keyboard => {
                *files = Some(clip);
                None
            }
            _ => Some(clip),
        }
    }

    fn take_landed(&mut self) -> Option<FileClip> {
        self.0.take_if(|(_, files)| files.is_some())?.1
    }

    pub(crate) fn lose(&mut self) {
        if let Some((copy, _)) = self.0.take() {
            copy.lose();
        }
    }
}

/// Names one read of a cut off the clipboard ([`Event::PastedFiles`]), which
/// [`crate::Reply::cut_moved`] then trims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CutId(pub u64);

/// The files a paste of the cut read as `read` moved, which the clipboard loses ([`Trim`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CutMoved {
    pub read: CutId,
    pub moved: Vec<PathBuf>,
}

/// What the end of a cut does with the clipboard.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Trim {
    Clear,
    /// The files that stayed.
    Offer(Vec<PathBuf>),
    Keep,
}

impl Trim {
    /// The trim leaving `left` on the clipboard. Only the program that offered the cut offers the
    /// rest, and not while quitting: the compositor keeps no file clipboard whose owner is gone.
    pub(crate) fn of(left: Vec<PathBuf>, owner: bool, exit: bool) -> Trim {
        match (left.is_empty(), owner && !exit) {
            (true, _) => Trim::Clear,
            (false, true) => Trim::Offer(left),
            (false, false) => Trim::Keep,
        }
    }
}

/// A type only this process's file offers carry, which tells its clipboard from another
/// program's, also when the compositor ignored a selection it set.
fn own_files_mime() -> &'static str {
    static MIME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    MIME.get_or_init(|| format!("application/x-reprise-files-of-{}", std::process::id()))
}

pub(crate) fn offered_here(offer: &SelectionOffer) -> bool {
    offer.with_mime_types(|types| types.iter().any(|t| t == own_files_mime()))
}

/// `marked`: the KDE cut marker was read. Empty for a copy.
fn held_cut(clip: FileClip, marked: bool) -> Vec<PathBuf> {
    match clip.cut || marked {
        true => clip.paths,
        false => Vec::new(),
    }
}

/// The latest cut reads and the files each held; a new selection always comes as a new offer.
pub(crate) struct CutReads<O> {
    last: u64,
    reads: VecDeque<(CutId, O, Vec<PathBuf>)>,
    /// Trims the compositor may have refused (it takes a clipboard change only from the focused
    /// program), as (the files the cut held, the files it keeps).
    due: VecDeque<(Vec<PathBuf>, Vec<PathBuf>)>,
}

impl<O> CutReads<O> {
    const KEPT: usize = 8;

    pub(crate) const fn new() -> CutReads<O> {
        CutReads { last: 0, reads: VecDeque::new(), due: VecDeque::new() }
    }

    pub(crate) fn read(&mut self, offer: O, held: Vec<PathBuf>) -> CutId {
        self.last += 1;
        let id = CutId(self.last);
        if self.reads.len() == Self::KEPT {
            self.reads.pop_front();
        }
        self.reads.push_back((id, offer, held));
        id
    }

    pub(crate) fn take(&mut self, id: CutId) -> Option<(O, Vec<PathBuf>)> {
        let i = self.reads.iter().position(|(read, ..)| *read == id)?;
        self.reads.remove(i).map(|(_, offer, held)| (offer, held))
    }

    /// Until the clipboard is seen holding `held` again ([`CutReads::settle`]).
    pub(crate) fn defer(&mut self, held: Vec<PathBuf>, left: Vec<PathBuf>) {
        if self.due.len() == Self::KEPT {
            self.due.pop_front();
        }
        self.due.push_back((held, left));
    }

    /// The other reads of the cut that held `held` hold only `left` after a trim.
    pub(crate) fn rekey(&mut self, held: &[PathBuf], left: &[PathBuf]) {
        for (_, _, h) in self.reads.iter_mut().filter(|(.., h)| h == held) {
            *h = left.to_vec();
        }
    }

    pub(crate) fn has_due(&self) -> bool {
        !self.due.is_empty()
    }

    /// The clipboard holds the cut of `held`: the files a deferred trim of it keeps. Every other
    /// deferred trim is dropped, its cut no longer being on the clipboard.
    pub(crate) fn settle(&mut self, held: &[PathBuf]) -> Option<Vec<PathBuf>> {
        let hit = self.due.iter().position(|(h, _)| h == held);
        let left = hit.and_then(|i| self.due.remove(i)).map(|(_, left)| left);
        self.due.clear();
        left
    }

    /// The program set the clipboard itself, so no cut read earlier is on it.
    pub(crate) fn clear(&mut self) {
        self.reads.clear();
        self.due.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_read_is_taken_by_its_own_id_and_a_copy_forgets_every_read() {
        let mut reads = CutReads::new();
        let held = vec![PathBuf::from("/a")];
        let (a, b) = (reads.read("a", held.clone()), reads.read("b", vec![]));
        assert_eq!(reads.take(a), Some(("a", held)), "an older read names its own offer and files");
        assert_eq!(reads.take(a), None, "once");
        reads.clear();
        assert_eq!(reads.take(b), None, "a copy forgets the cuts read before it");
        let first = reads.read("c", vec![]);
        for _ in 0..CutReads::<&str>::KEPT {
            reads.read("d", vec![]);
        }
        assert_eq!(reads.take(first), None, "only the latest reads are kept");
    }

    #[test]
    fn files_that_land_without_the_keyboard_wait_for_it_unless_something_was_copied_since() {
        let clip = || FileClip { paths: vec![PathBuf::from("/a")], cut: false };
        let mut awaited = Awaited::default();
        assert_eq!(awaited.land(clip(), false), Some(clip()), "a copy nothing waited for");
        for (keyboard, now, once_back) in [(true, Some(clip()), None), (false, None, Some(clip()))]
        {
            awaited.wait(CopyLater::default());
            assert_eq!(awaited.take_landed(), None, "nothing landed yet");
            assert_eq!(awaited.land(clip(), keyboard), now);
            assert_eq!(awaited.take_landed(), once_back, "with the keyboard: {keyboard}");
            assert_eq!(awaited.take_landed(), None, "once");
        }
        for landed in [false, true] {
            let copy = CopyLater::default();
            awaited.wait(copy.clone());
            if landed {
                awaited.land(clip(), false);
            }
            assert!(!copy.lost());
            awaited.lose();
            assert!(copy.lost(), "landed: {landed}");
            assert_eq!(awaited.take_landed(), None, "landed: {landed}");
        }
    }

    #[test]
    fn a_deferred_trim_lands_only_while_the_clipboard_holds_its_cut() {
        let p = |s: &str| PathBuf::from(s);
        let mut reads = CutReads::<&str>::new();
        reads.defer(vec![p("/a"), p("/b")], vec![p("/b")]);
        assert_eq!(
            reads.settle(&[p("/a"), p("/b")]),
            Some(vec![p("/b")]),
            "the cut still on the clipboard keeps /b"
        );
        assert!(!reads.has_due(), "a trim lands once");
        reads.defer(vec![p("/a")], vec![]);
        assert_eq!(reads.settle(&[p("/c")]), None, "another cut is left alone");
        assert!(!reads.has_due(), "and the trim of a cut gone is dropped");
        reads.defer(vec![p("/a")], vec![]);
        reads.clear();
        assert!(!reads.has_due(), "a copy drops every trim");
    }

    #[test]
    fn only_the_cuts_owner_offers_what_stayed_and_not_while_quitting() {
        let b = vec![PathBuf::from("/b")];
        assert_eq!(Trim::of(vec![], false, true), Trim::Clear, "all moved");
        assert_eq!(Trim::of(b.clone(), true, false), Trim::Offer(b.clone()));
        assert_eq!(
            Trim::of(b.clone(), false, false),
            Trim::Keep,
            "another program's cut stays whole"
        );
        assert_eq!(Trim::of(b, true, true), Trim::Keep, "a quitting owner");
    }

    #[test]
    fn a_copy_of_the_same_files_holds_no_cut() {
        let paths = vec![PathBuf::from("/a")];
        let clip = |cut| FileClip { paths: paths.clone(), cut };
        assert_eq!(held_cut(clip(true), false), paths, "a gnome cut");
        assert_eq!(held_cut(clip(false), true), paths, "a KDE cut marker");
        assert_eq!(held_cut(clip(false), false), [] as [PathBuf; 0], "a copy");
    }

    #[test]
    fn a_trim_leaves_the_other_reads_of_its_cut_holding_what_stayed() {
        let p = |s: &str| PathBuf::from(s);
        let mut reads = CutReads::new();
        let (first, second) =
            (reads.read("x", vec![p("/a"), p("/b")]), reads.read("y", vec![p("/a"), p("/b")]));
        let other = reads.read("z", vec![p("/c")]);
        reads.take(first);
        reads.rekey(&[p("/a"), p("/b")], &[p("/b")]);
        assert_eq!(reads.take(second), Some(("y", vec![p("/b")])));
        assert_eq!(reads.take(other), Some(("z", vec![p("/c")])), "another cut");
    }

    #[test]
    fn a_reply_joined_to_another_keeps_both_cuts_moved() {
        let moved = |read| CutMoved { read: CutId(read), moved: vec![PathBuf::from("/a")] };
        let reply = |read| Reply { cut_moved: vec![moved(read)], ..Reply::none() };
        assert_eq!(reply(1).and(reply(2)).cut_moved, [moved(1), moved(2)]);
    }

    #[test]
    fn a_sandboxed_programs_clip_pastes_only_a_copy_of_documents_lent_to_it() {
        use reprisefs::dropdata::{GNOME_FILES, URI_LIST};
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("doc");
        for (doc, app) in [("abc", "org.example.App"), ("def", "org.example.Other")] {
            std::fs::create_dir_all(root.join(doc)).unwrap();
            std::fs::write(root.join(doc).join("x.png"), "png").unwrap();
            std::fs::create_dir_all(root.join("by-app").join(app).join(doc)).unwrap();
        }
        let app = Some("org.example.App");
        let doc = root.join("abc/x.png");
        let doc_uri = format!("file://{}", doc.display());
        let other_uri = format!("file://{}", root.join("def/x.png").display());
        let key = "file:///home/u/.ssh/id_ed25519";
        let paste = |mime, body: &str, kde_cut, app| {
            sandboxed_files(&root, app, pasted_files(mime, body.as_bytes(), kde_cut))
        };
        let got = paste(GNOME_FILES, &format!("copy\n{doc_uri}"), false, app);
        assert_eq!(got.paths, [doc], "a copy of a document lent to it");
        assert!(!got.cut);
        for (mime, body, kde_cut, app, why) in [
            (GNOME_FILES, format!("copy\n{key}"), false, app, "a path in the sandbox"),
            (GNOME_FILES, format!("copy\n{doc_uri}\n{key}"), false, app, "one path outside"),
            (
                GNOME_FILES,
                format!("copy\n{other_uri}"),
                false,
                app,
                "a document lent to another app",
            ),
            (GNOME_FILES, format!("copy\n{doc_uri}"), false, None, "no app"),
            (GNOME_FILES, format!("cut\n{doc_uri}"), false, app, "a cut"),
            (URI_LIST, format!("{doc_uri}\r\n"), true, app, "a cut marked beside a URI list"),
        ] {
            assert_eq!(paste(mime, &body, kde_cut, app), FileClip::default(), "{why}");
        }
        let host = pasted_files(GNOME_FILES, format!("cut\n{key}").as_bytes(), false);
        assert!(host.cut && !host.paths.is_empty(), "a host program's cut");
    }

    fn types(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_image_paste_takes_png_first_and_skips_text() {
        let both = types(&["image/jpeg", TEXT_MIME, PNG_MIME]);
        assert_eq!(image_mime(&both), Some(PNG_MIME));
        assert_eq!(image_mime(&types(&["text/html", "image/bmp"])), Some("image/bmp"));
        assert_eq!(image_mime(&types(&[TEXT_MIME, "image/svg+xml"])), None);
    }

    #[test]
    fn an_image_paste_takes_jpeg_xl_and_avif_only_when_nothing_cheaper_is_offered() {
        for cheaper in [PNG_MIME, "image/bmp", "image/jpeg"] {
            let offered = types(&["image/jxl", "image/avif", cheaper]);
            assert_eq!(image_mime(&offered), Some(cheaper));
        }
        assert_eq!(image_mime(&types(&[TEXT_MIME, "image/avif", "image/jxl"])), Some("image/jxl"));
        assert_eq!(image_mime(&types(&[TEXT_MIME, "image/avif"])), Some("image/avif"));
    }
}
