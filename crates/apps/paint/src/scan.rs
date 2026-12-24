//! File > From Scanner or Camera...: the scan dialog. Listing the scanners, reading a scanner's
//! choices, the preview and the scan each run `scanimage` on a thread ([`repriseapp::scan`]); the
//! scan opens as a new, unsaved picture. The cameras gvfs lists follow the scanners; Open...
//! mounts the picked one as Explorer does and shows Open's dialog in its folder.

use super::*;
use repriseapp::decode::Budget;
use repriseapp::scan::{self as sane, Caps, Device, Error, Mode, Request};
use reprisefs::netshare::Problem;
use reprisefs::portable::{self, Device as Camera};
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::combo::{COMBO_H, Combo};
use reprisekit::controls::form::{Control, Item};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

pub const CLIENT: (i32, i32) = (420, 240);

pub(crate) const DEVICE: &str = "device";
pub(crate) const SOURCE: &str = "source";
pub(crate) const MODE: &str = "mode";
pub(crate) const DPI: &str = "dpi";
pub(crate) const NOTE: &str = "note";
pub(crate) const PICTURE: &str = "picture";
pub(crate) const PREVIEW: &str = "preview";
pub(crate) const SCAN: &str = "scan";
pub(crate) const CANCEL: &str = "cancel";

/// The preview's sunken frame; the picture fills it inside the 2 px edge.
const PICTURE_AT: Rect = Rect::new(276, 10, 134, 184);
const FRAME: i32 = 2;
const COMBO_X: i32 = 92;
const COMBO_W: i32 = 170;
const DROP_ROWS: usize = 8;

/// What runs `scanimage` and reaches the cameras; tests put their own in.
#[derive(Clone, Copy)]
pub(crate) struct Backend {
    pub list: fn() -> Result<Vec<Device>, Error>,
    pub caps: fn(&str) -> Result<Caps, Error>,
    pub scan: fn(&Request, usize, &AtomicBool) -> Result<Vec<u8>, Error>,
    pub cameras: fn() -> Vec<Camera>,
    /// Mounts the camera at a `gphoto2://` URI and gives its folder.
    pub mount: fn(&str) -> Result<PathBuf, Problem>,
}

impl Backend {
    pub const SANE: Backend = Backend {
        list: sane::list,
        caps: sane::caps,
        scan: sane::scan,
        cameras: portable::cameras,
        mount: portable::mount,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Looking,
    Reading,
    Ready,
    Previewing,
    Scanning,
    /// Mounting the picked camera.
    Opening,
}

/// What a job sends back.
enum Landed {
    Devices(Result<Vec<Device>, Error>, Vec<Camera>),
    Caps(Result<Caps, Error>),
    Preview(Result<Canvas, String>),
    Scan(Result<Bitmap, String>),
    Mounted(Result<PathBuf, String>),
}

/// What the dialog ends with.
pub(crate) enum Got {
    /// The scanned picture.
    Picture(Bitmap),
    /// The picked camera's folder, for Open's dialog.
    Folder(PathBuf),
}

/// A job's end of the channel. Each send wakes the loop, so what lands shows before the job
/// ends; the job's end wakes it again once the channel is closed.
struct Out {
    tx: Sender<Landed>,
    waker: Option<Waker>,
}

impl Out {
    fn send(&self, landed: Landed) {
        let _ = self.tx.send(landed);
        if let Some(w) = &self.waker {
            w.wake();
        }
    }
}

/// The job running: dropping it sets `cancel`, which ends a scan and leaves the rest to land
/// on a channel no one reads.
struct Job {
    rx: Receiver<Landed>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// The dialog's state beside its form: the scanners and cameras found, the picked scanner's
/// choices, and the job running.
pub(crate) struct Scan {
    pub devices: Vec<Device>,
    /// Listed after the scanners.
    pub cameras: Vec<Camera>,
    pub caps: Caps,
    pub phase: Phase,
    /// Why the last job came back empty-handed, shown until the next one.
    pub error: Option<String>,
    pub preview: Option<Canvas>,
    job: Option<Job>,
    backend: Backend,
    waker: Option<Waker>,
}

impl Scan {
    /// The dialog's state as it opens, looking for scanners.
    pub fn open(backend: Backend, waker: Option<Waker>) -> Scan {
        let mut s = Scan {
            devices: Vec::new(),
            cameras: Vec::new(),
            caps: Caps::default(),
            phase: Phase::Looking,
            error: None,
            preview: None,
            job: None,
            backend,
            waker,
        };
        s.start(Phase::Looking, move |b, out, _| {
            let found = (b.list)();
            let first = found
                .as_ref()
                .ok()
                .and_then(|d| d.first())
                .map(|d| d.name.clone());
            out.send(Landed::Devices(found, (b.cameras)()));
            if let Some(name) = first {
                out.send(Landed::Caps((b.caps)(&name)));
            }
        });
        s
    }

    fn start(
        &mut self,
        phase: Phase,
        run: impl FnOnce(Backend, &Out, &AtomicBool) + Send + 'static,
    ) {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let out = Out {
            tx,
            waker: self.waker.clone(),
        };
        let (b, stop) = (self.backend, cancel.clone());
        std::thread::spawn(move || {
            run(b, &out, &stop);
            let Out { tx, waker } = out;
            drop(tx);
            if let Some(w) = waker {
                w.wake();
            }
        });
        self.job = Some(Job { rx, cancel });
        self.phase = phase;
        self.error = None;
    }

    /// The request the form's picks make, at `dpi` when given, else the picked resolution.
    pub fn request(&self, f: &Form, dpi: Option<u32>) -> Option<Request> {
        let device = self.devices.get(f.combo_selected(DEVICE)?)?;
        let pick = |id| f.combo_selected(id).unwrap_or(0);
        Some(Request {
            device: device.name.clone(),
            source: self.caps.sources.get(pick(SOURCE)).cloned(),
            mode: self.caps.modes.get(pick(MODE)).map(|(_, w)| w.clone()),
            dpi: dpi.or_else(|| self.caps.resolutions.offered().get(pick(DPI)).copied()),
        })
    }

    /// The camera row `f` has picked.
    fn camera(&self, f: &Form) -> Option<&Camera> {
        let row = f.combo_selected(DEVICE)?;
        self.cameras.get(row.checked_sub(self.devices.len())?)
    }

    /// Reads scanner `device`'s choices; a camera has none to read.
    pub fn pick_device(&mut self, device: usize) {
        self.caps = Caps::default();
        self.preview = None;
        let Some(name) = self.devices.get(device).map(|d| d.name.clone()) else {
            self.job = None;
            self.phase = Phase::Ready;
            self.error = None;
            return;
        };
        self.start(Phase::Reading, move |b, out, _| {
            out.send(Landed::Caps((b.caps)(&name)));
        });
    }

    /// Scans `req` for the preview, or for the picture when `preview` is false.
    pub fn run(&mut self, req: Request, preview: bool) {
        let phase = if preview {
            Phase::Previewing
        } else {
            Phase::Scanning
        };
        self.start(phase, move |b, out, cancel| {
            let cap = Budget::viewer().file as usize;
            let bytes = (b.scan)(&req, cap, cancel).map_err(|e| worded(&e));
            let pic = bytes.and_then(|b| file::decode_canvas(&Decoders::default_set(), &b));
            out.send(if preview {
                Landed::Preview(pic.map(|p| fitted(&p)))
            } else {
                Landed::Scan(pic.map(|p| Bitmap::from_canvas(&p)))
            });
        });
    }

    /// Mounts the picked camera.
    pub fn open_camera(&mut self, f: &Form) {
        let Some(uri) = self.camera(f).map(|c| c.uri.clone()) else {
            return;
        };
        self.start(Phase::Opening, move |b, out, _| {
            let at = (b.mount)(&uri).map_err(|e| camera_problem(&e));
            out.send(Landed::Mounted(at));
        });
    }

    /// Takes what the job sent, filling the form's lists as they land; the scanned picture or
    /// the camera's folder once it lands.
    pub fn land(&mut self, f: &mut Form) -> Option<Got> {
        let mut got = None;
        while let Some(job) = &self.job {
            match job.rx.try_recv() {
                Ok(Landed::Devices(found, cameras)) => {
                    self.cameras = cameras;
                    match found {
                        Ok(d) => self.devices = d,
                        // A camera listed makes up for scanimage, which only scanners need.
                        Err(e) if self.cameras.is_empty() => self.error = Some(worded(&e)),
                        Err(_) => {}
                    }
                    let mut rows = sane::labels(&self.devices);
                    rows.extend(self.cameras.iter().map(|c| c.name.clone()));
                    f.set_combo_rows(DEVICE, &rows, 0, DROP_ROWS);
                    if rows.is_empty() && self.error.is_none() {
                        self.error = Some(tr!("scan-none-found"));
                    }
                    self.phase = Phase::Reading;
                }
                Ok(Landed::Caps(c)) => {
                    self.caps = c.unwrap_or_else(|e| {
                        self.error = Some(worded(&e));
                        Caps::default()
                    });
                    self.fill(f);
                }
                Ok(Landed::Preview(p)) => match p {
                    Ok(c) => self.preview = Some(c),
                    Err(e) => self.error = Some(e),
                },
                Ok(Landed::Scan(p)) => match p {
                    Ok(b) => got = Some(Got::Picture(b)),
                    Err(e) => self.error = Some(e),
                },
                Ok(Landed::Mounted(at)) => match at {
                    Ok(at) => got = Some(Got::Folder(at)),
                    Err(e) => self.error = Some(e),
                },
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.phase = Phase::Ready;
                }
            }
        }
        self.sync(f);
        got
    }

    /// The source, mode and resolution lists for the picked scanner's choices.
    fn fill(&self, f: &mut Form) {
        let sources = self.caps.sources.clone();
        f.set_combo_rows(SOURCE, &sources, 0, DROP_ROWS);
        let modes: Vec<String> = self.caps.modes.iter().map(|(m, _)| mode_name(*m)).collect();
        let colour = self.caps.modes.iter().position(|(m, _)| *m == Mode::Colour);
        f.set_combo_rows(MODE, &modes, colour.unwrap_or(0), DROP_ROWS);
        let dpis = self.caps.resolutions.offered();
        let rows: Vec<String> = dpis.iter().map(|&d| tr!("scan-dpi", dpi = d)).collect();
        let at = dpis.iter().position(|&d| d >= sane::DEFAULT_DPI);
        f.set_combo_rows(
            DPI,
            &rows,
            at.unwrap_or(dpis.len().saturating_sub(1)),
            DROP_ROWS,
        );
    }

    /// Greys what cannot act in this phase, and puts the note and the preview in. A camera
    /// picked greys the scanner's choices and turns Scan into Open....
    pub fn sync(&self, f: &mut Form) {
        let camera = self.camera(f).map(|c| c.name.clone());
        let ready = self.phase == Phase::Ready;
        let scanner = ready && camera.is_none() && !self.devices.is_empty();
        let idle = !matches!(
            self.phase,
            Phase::Previewing | Phase::Scanning | Phase::Opening
        );
        f.set_enabled(DEVICE, idle && self.devices.len() + self.cameras.len() > 1);
        f.set_enabled(SOURCE, scanner && !self.caps.sources.is_empty());
        f.set_enabled(MODE, scanner && !self.caps.modes.is_empty());
        f.set_enabled(DPI, scanner && !self.caps.resolutions.offered().is_empty());
        f.set_enabled(PREVIEW, scanner);
        f.set_enabled(SCAN, scanner || (ready && camera.is_some()));
        if ready {
            // The scanner list greys while it is read; a lone device leaves it greyed.
            f.hand_on_parked();
        }
        let scan = match camera {
            Some(_) => tr!("scan-open"),
            None => tr!("scan-scan"),
        };
        f.set_text(SCAN, &scan);
        let note = match (self.phase, &self.error) {
            (Phase::Looking, _) => tr!("scan-looking"),
            (Phase::Reading, _) => tr!("scan-reading"),
            (Phase::Previewing, _) => tr!("scan-previewing"),
            (Phase::Scanning, _) => tr!("scan-scanning"),
            (Phase::Opening, _) => tr!("scan-opening-camera"),
            (Phase::Ready, Some(e)) => e.clone(),
            (Phase::Ready, None) => match camera {
                Some(name) => tr!("scan-camera", camera = name.as_str()),
                None => String::new(),
            },
        };
        f.set_lines(NOTE, &[note]);
        f.set_picture(PICTURE, self.preview.clone().unwrap_or_else(blank));
    }
}

fn mode_name(m: Mode) -> String {
    match m {
        Mode::Colour => tr!("scan-mode-colour"),
        Mode::Grey => tr!("scan-mode-grey"),
        Mode::BlackWhite => tr!("scan-mode-black-white"),
    }
}

fn worded(e: &Error) -> String {
    match e {
        Error::Missing => tr!("scan-missing"),
        Error::Failed(why) => tr!("scan-failed", error = why.as_str()),
        Error::Timeout => tr!("scan-timeout"),
        Error::Cancelled => tr!("scan-cancelled"),
        Error::TooLarge => tr!("picture-too-large"),
    }
}

fn camera_problem(p: &Problem) -> String {
    match p {
        Problem::Other(why) => tr!("scan-camera-failed-why", error = why.as_str()),
        Problem::NoGio => tr!("scan-camera-no-gio"),
        Problem::NoAnswer => tr!("scan-camera-no-answer"),
        _ => tr!("scan-camera-failed"),
    }
}

/// The preview's inside, white until a preview lands.
fn blank() -> Canvas {
    let mut c = Canvas::new(
        (PICTURE_AT.width - 2 * FRAME) as u32,
        (PICTURE_AT.height - 2 * FRAME) as u32,
    );
    c.fill_rect(c.bounds(), reprisekit::theme::Color::rgb(0xFF, 0xFF, 0xFF));
    c
}

/// `pic` shrunk to fit the preview and centred on white.
fn fitted(pic: &Canvas) -> Canvas {
    let mut out = blank();
    let (w, h) = reprisekit::raster::fit_size(pic.width, pic.height, (out.width, out.height));
    let small = pic.resample_box(w.max(1), h.max(1));
    let (x, y) = (
        (out.width - small.width) / 2,
        (out.height - small.height) / 2,
    );
    out.blit_over(x as i32, y as i32, &small);
    out
}

/// The dialog: scanner, source, colour and resolution down the left with the note under them,
/// the preview on the right, and Preview, Scan and Cancel along the bottom.
pub fn form() -> Form {
    let combo = |id, y| {
        let mut c = Combo::new(&[], 0, DROP_ROWS);
        c.elide = true;
        Item::new(
            id,
            Rect::new(COMBO_X, y, COMBO_W, COMBO_H),
            Control::Combo(c),
        )
        .enabled(false)
    };
    let (w, h) = CLIENT;
    let button = |id, i: i32, label: &str, default| {
        let x = w - 8 - BUTTON_W - i * (BUTTON_W + 6);
        Item::button(
            id,
            Rect::new(x, h - 8 - BUTTON_H, BUTTON_W, BUTTON_H),
            label,
            false,
            default,
        )
    };
    let picture = Control::Picture {
        canvas: Some(blank()),
        frame: FRAME,
        sharp: None,
    };
    Form::new(vec![
        Item::label_at("device-label", 10, 14, 80, &tr!("scan-scanner")),
        combo(DEVICE, 10),
        Item::label_at("source-label", 10, 44, 80, &tr!("scan-source")),
        combo(SOURCE, 40),
        Item::label_at("mode-label", 10, 74, 80, &tr!("scan-mode")),
        combo(MODE, 70),
        Item::label_at("dpi-label", 10, 104, 80, &tr!("scan-resolution")),
        combo(DPI, 100),
        Item::new(
            NOTE,
            Rect::new(10, 136, 252, 58),
            Control::Lines(Vec::new()),
        ),
        Item::new(PICTURE, PICTURE_AT, picture),
        button(PREVIEW, 2, &tr!("scan-preview"), false),
        button(SCAN, 1, &tr!("scan-scan"), true),
        button(CANCEL, 0, &reprisekit::kit_tr!("cancel"), false).enabled(true),
    ])
}

impl Paint {
    /// Opens the scan dialog, which starts looking for scanners.
    pub(crate) fn open_scan(&mut self) {
        let mut f = form();
        let scan = Scan::open(self.scan_backend, self.waker.clone());
        scan.sync(&mut f);
        self.dialog = Some((dialogs::Kind::Scan, f));
        self.scan = Some(scan);
    }

    /// Takes what the scan dialog's job sent on a wake.
    pub(crate) fn scan_woke(&mut self) -> Option<Reply> {
        let (scan, Some((dialogs::Kind::Scan, f))) = (self.scan.as_mut()?, self.dialog.as_mut())
        else {
            return None;
        };
        match scan.land(f) {
            Some(Got::Picture(pic)) => self.scanned(pic),
            Some(Got::Folder(at)) => self.camera_opened(&at),
            None => {}
        }
        Some(Reply::redraw_all())
    }

    pub(crate) fn scan_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let (Some(scan), Some((_, f))) = (self.scan.as_mut(), self.dialog.as_mut()) else {
            return Reply::none();
        };
        let out = match repriseapp::keys::form_input(f, &ev, ctx) {
            Some(form::Event::Cancel | form::Event::Pressed(CANCEL)) => {
                self.close_dialog();
                return Reply::redraw_all();
            }
            Some(form::Event::Changed(DEVICE)) => {
                if let Some(i) = f.combo_selected(DEVICE) {
                    scan.pick_device(i);
                }
                Reply::redraw()
            }
            Some(form::Event::Pressed(PREVIEW)) => {
                let dpi = scan.caps.resolutions.preview();
                if let Some(req) = (scan.phase == Phase::Ready)
                    .then(|| scan.request(f, dpi))
                    .flatten()
                {
                    scan.run(req, true);
                }
                Reply::redraw()
            }
            Some(form::Event::Default | form::Event::Pressed(SCAN))
                if scan.phase == Phase::Ready && scan.camera(f).is_some() =>
            {
                scan.open_camera(f);
                Reply::redraw()
            }
            Some(form::Event::Default | form::Event::Pressed(SCAN)) => {
                if let Some(req) = (scan.phase == Phase::Ready)
                    .then(|| scan.request(f, None))
                    .flatten()
                {
                    scan.run(req, false);
                }
                Reply::redraw()
            }
            Some(form::Event::None) | None => return Reply::none(),
            Some(_) => Reply::redraw(),
        };
        scan.sync(f);
        out
    }

    /// The camera's folder opens in Open's dialog in place of the scan dialog. A No to saving the
    /// picture shown stands for the pick there, as after File > Open.
    fn camera_opened(&mut self, at: &std::path::Path) {
        self.dialog = None;
        self.scan = None;
        self.open_dialog_in(at);
    }

    /// The scan lands as a new, unsaved picture, letting go of the one shown, which the save
    /// prompt before the dialog already settled.
    fn scanned(&mut self, pic: Bitmap) {
        self.dialog = None;
        self.scan = None;
        if self.discarding.take().is_some() {
            self.forget_rescued();
        }
        self.doc = Doc::new(pic);
        self.doc.dirty = true;
        self.path = None;
        self.stamp = None;
        self.zip_entry = None;
        self.zoom = view::ACTUAL;
        self.hscroll.top = 0;
        self.vscroll.top = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{key, test_ctx};
    use repriseapp::scan::Resolutions;
    use reprisekit::interface::Interface;
    use reprisekit::textedit::keysym;

    fn device(name: &str, model: &str) -> Device {
        Device {
            name: name.into(),
            vendor: "Acme".into(),
            model: model.into(),
            kind: "flatbed scanner".into(),
        }
    }

    fn two() -> Result<Vec<Device>, Error> {
        Ok(vec![
            device("acme:0", "Flat 100"),
            device("acme:1", "Feeder 200"),
        ])
    }

    fn caps(name: &str) -> Result<Caps, Error> {
        let feeder = name == "acme:1";
        Ok(Caps {
            sources: if feeder {
                vec!["ADF".into()]
            } else {
                vec!["Flatbed".into(), "ADF".into()]
            },
            modes: vec![(Mode::Grey, "Gray".into()), (Mode::Colour, "Color".into())],
            resolutions: Resolutions::List(vec![75, 150, 300]),
        })
    }

    /// A 6x4 red PNG, the size telling a preview's request from a scan's.
    fn red(req: &Request, _: usize, _: &AtomicBool) -> Result<Vec<u8>, Error> {
        let side = if req.dpi == Some(75) { 3 } else { 6 };
        let pic = Bitmap::new(side, side * 2 / 3, 0xFFFF_0000);
        let png = reprisefs::stillfile::Still::Png(reprisefs::stillfile::PngLevel::Fast);
        Ok(file::encode(&pic, &png, None).unwrap().bytes)
    }

    fn no_cameras() -> Vec<Camera> {
        Vec::new()
    }

    fn no_mount(_: &str) -> Result<PathBuf, Problem> {
        Err(Problem::NoFolder)
    }

    fn missing() -> Result<Vec<Device>, Error> {
        Err(Error::Missing)
    }

    const FAKE: Backend = Backend {
        list: two,
        caps,
        scan: red,
        cameras: no_cameras,
        mount: no_mount,
    };

    const CAMERA_URI: &str = "gphoto2://%5Busb%3A001%2C004%5D/";

    fn a_camera() -> Vec<Camera> {
        vec![Camera {
            name: "PowerShot".into(),
            kind: reprisefs::places::Gadget::Camera,
            uri: CAMERA_URI.into(),
            mount: None,
        }]
    }

    fn mounted(uri: &str) -> Result<PathBuf, Problem> {
        assert_eq!(uri, CAMERA_URI, "the picked camera mounts");
        Ok(std::env::temp_dir())
    }

    fn rows(f: &Form) -> Vec<String> {
        match &f.item(DEVICE).unwrap().control {
            Control::Combo(c) => c.items.iter().map(|i| i.text.clone()).collect(),
            _ => unreachable!(),
        }
    }

    fn note(f: &Form) -> String {
        match &f.item(NOTE).unwrap().control {
            Control::Lines(l) => l.concat(),
            _ => unreachable!(),
        }
    }

    fn label(f: &Form, id: &str) -> String {
        match &f.item(id).unwrap().control {
            Control::Button { label, .. } => label.clone(),
            _ => unreachable!(),
        }
    }

    fn land(p: &mut Paint, ctx: &mut Ctx) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while p.scan.as_ref().is_some_and(|s| s.job.is_some()) {
            p.event(MAIN, Event::Wake, ctx);
            assert!(std::time::Instant::now() < until, "the job lands");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn opened(backend: Backend, ctx: &mut Ctx) -> Paint {
        let mut p = Paint::new(None);
        p.scan_backend = backend;
        p.command(menu::title::FILE, menu::row::SCAN, ctx);
        land(&mut p, ctx);
        p
    }

    fn form(p: &Paint) -> &Form {
        match &p.dialog {
            Some((dialogs::Kind::Scan, f)) => f,
            _ => panic!("the scan dialog is up"),
        }
    }

    fn enabled(f: &Form, id: &str) -> bool {
        match &f.item(id).unwrap().control {
            Control::Combo(c) => c.enabled,
            Control::Button { enabled, .. } => *enabled,
            _ => unreachable!(),
        }
    }

    #[test]
    fn the_dialog_lists_the_scanners_and_the_first_one_s_choices() {
        let mut ctx = test_ctx();
        let p = opened(FAKE, &mut ctx);
        let f = form(&p);
        let scan = p.scan.as_ref().unwrap();
        assert_eq!(scan.phase, Phase::Ready);
        assert_eq!(f.combo_selected(MODE), Some(1), "colour first");
        assert_eq!(f.combo_selected(DPI), Some(1), "150 dpi first");
        for id in [DEVICE, SOURCE, MODE, DPI, PREVIEW, SCAN] {
            assert!(enabled(f, id), "{id} is live once the choices land");
        }
        let req = scan.request(f, None).unwrap();
        assert_eq!(
            req.args(),
            [
                "--device-name=acme:0",
                "--format=png",
                "--source=Flatbed",
                "--mode=Color",
                "--resolution=150"
            ]
        );
    }

    #[test]
    fn picking_another_scanner_reads_its_choices_and_greys_them_meanwhile() {
        let mut ctx = test_ctx();
        let mut p = opened(FAKE, &mut ctx);
        let (scan, Some((_, f))) = (p.scan.as_mut().unwrap(), p.dialog.as_mut()) else {
            unreachable!()
        };
        f.set_combo(DEVICE, 1);
        scan.pick_device(1);
        scan.sync(f);
        assert_eq!(scan.phase, Phase::Reading);
        assert!(!enabled(f, SCAN) && !enabled(f, SOURCE));
        land(&mut p, &mut ctx);
        let req = p.scan.as_ref().unwrap().request(form(&p), None).unwrap();
        assert_eq!(req.device, "acme:1");
        assert_eq!(req.source.as_deref(), Some("ADF"));
    }

    #[test]
    fn a_preview_fills_the_box_and_a_scan_opens_as_an_unsaved_picture() {
        let mut ctx = test_ctx();
        let mut p = opened(FAKE, &mut ctx);
        let (scan, Some((_, f))) = (p.scan.as_mut().unwrap(), p.dialog.as_ref()) else {
            unreachable!()
        };
        let dpi = scan.caps.resolutions.preview();
        assert_eq!(dpi, Some(75), "the lowest resolution at or past 50 dpi");
        let req = scan.request(f, dpi).unwrap();
        scan.run(req, true);
        land(&mut p, &mut ctx);
        let preview = p.scan.as_ref().unwrap().preview.clone().unwrap();
        let mid = preview.pixels[(preview.height / 2 * preview.width + preview.width / 2) as usize];
        assert_eq!(mid & 0xFF_FFFF, 0xFF_0000, "the preview shows the scan");

        p.event(DIALOG, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(p.scan.as_ref().unwrap().phase, Phase::Scanning);
        assert!(!enabled(form(&p), DEVICE), "nothing changes while it scans");
        land(&mut p, &mut ctx);
        assert!(p.dialog.is_none() && p.scan.is_none(), "the dialog closes");
        assert_eq!((p.doc.img.w, p.doc.img.h), (6, 4));
        assert_eq!(p.doc.img.get(0, 0), Some(0xFFFF_0000));
        assert!(
            p.doc.dirty && p.path.is_none(),
            "an unsaved Untitled picture"
        );
    }

    #[test]
    fn unsaved_changes_are_asked_about_before_the_dialog_opens() {
        let mut ctx = test_ctx();
        let mut p = Paint::new(None);
        p.scan_backend = FAKE;
        p.doc.dirty = true;
        p.command(menu::title::FILE, menu::row::SCAN, &ctx);
        assert!(p.dialog.is_none() && p.prompt.iter_mut().next().is_some());
        p.answered(Prompt::SaveChanges(Then::Scan), Some(1));
        land(&mut p, &mut ctx);
        assert!(p.scan.is_some(), "No opens the dialog");
        p.event(DIALOG, key(keysym::ESCAPE, false), &mut ctx);
        assert!(p.doc.dirty, "a cancelled scan keeps the changes");
        assert_eq!(p.discarding, None);
    }

    #[test]
    fn no_scanner_or_no_scanimage_leaves_a_note_and_scan_greyed() {
        fn none() -> Result<Vec<Device>, Error> {
            Ok(Vec::new())
        }
        let mut ctx = test_ctx();
        for (list, note) in [
            (none as fn() -> _, tr!("scan-none-found")),
            (missing, tr!("scan-missing")),
        ] {
            let p = opened(Backend { list, ..FAKE }, &mut ctx);
            let f = form(&p);
            assert!(!enabled(f, SCAN) && !enabled(f, PREVIEW) && !enabled(f, DEVICE));
            match &f.item(NOTE).unwrap().control {
                Control::Lines(l) => assert_eq!(l, &[note]),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn a_camera_follows_the_scanners_and_turns_scan_into_open() {
        let mut ctx = test_ctx();
        let backend = Backend {
            cameras: a_camera,
            ..FAKE
        };
        let mut p = opened(backend, &mut ctx);
        let (scan, Some((_, f))) = (p.scan.as_mut().unwrap(), p.dialog.as_mut()) else {
            unreachable!()
        };
        assert_eq!(rows(f).len(), 3);
        assert_eq!(rows(f)[2], "PowerShot", "the camera follows the scanners");
        assert_eq!(label(f, SCAN), tr!("scan-scan"));
        f.set_combo(DEVICE, 2);
        scan.pick_device(2);
        scan.sync(f);
        assert_eq!(scan.phase, Phase::Ready);
        assert!(scan.request(f, None).is_none(), "a camera is not scanned");
        assert_eq!(label(f, SCAN), tr!("scan-open"));
        assert!(enabled(f, SCAN) && enabled(f, DEVICE));
        for id in [SOURCE, MODE, DPI, PREVIEW] {
            assert!(!enabled(f, id), "{id} greys for a camera");
        }
        assert_eq!(note(f), tr!("scan-camera", camera = "PowerShot"));
    }

    #[test]
    fn without_scanimage_the_camera_is_listed_and_opens_in_open_s_dialog() {
        let mut ctx = test_ctx();
        let backend = Backend {
            list: missing,
            cameras: a_camera,
            mount: mounted,
            ..FAKE
        };
        let mut p = opened(backend, &mut ctx);
        let f = form(&p);
        assert_eq!(rows(f), ["PowerShot"]);
        assert_eq!(note(f), tr!("scan-camera", camera = "PowerShot"));
        assert!(enabled(f, SCAN));
        p.event(DIALOG, key(keysym::RETURN, false), &mut ctx);
        assert_eq!(p.scan.as_ref().unwrap().phase, Phase::Opening);
        assert_eq!(note(form(&p)), tr!("scan-opening-camera"));
        land(&mut p, &mut ctx);
        assert!(p.dialog.is_none() && p.scan.is_none(), "the dialog closes");
        let open = p.open.as_ref().expect("Open's dialog shows the camera");
        assert_eq!(open.title(), tr!("title-open"));
        assert!(!p.paste_from);
    }

    #[test]
    fn a_camera_that_does_not_mount_says_so_and_stays_picked() {
        let mut ctx = test_ctx();
        let backend = Backend {
            list: missing,
            cameras: a_camera,
            ..FAKE
        };
        let mut p = opened(backend, &mut ctx);
        p.event(DIALOG, key(keysym::RETURN, false), &mut ctx);
        land(&mut p, &mut ctx);
        let f = form(&p);
        assert_eq!(note(f), tr!("scan-camera-failed"));
        assert!(enabled(f, SCAN), "Open... can be tried again");
        assert!(p.open.is_none());
    }

    #[test]
    fn a_camera_problem_says_what_is_missing() {
        let worded = [
            Problem::NoGio,
            Problem::NoAnswer,
            Problem::NoFolder,
            Problem::Other("busy".into()),
        ]
        .map(|p| camera_problem(&p));
        assert_eq!(worded[0], tr!("scan-camera-no-gio"));
        assert_eq!(worded[1], tr!("scan-camera-no-answer"));
        assert_eq!(worded[2], tr!("scan-camera-failed"));
        assert_eq!(worded[3], tr!("scan-camera-failed-why", error = "busy"));
    }

    #[test]
    fn cancel_closes_the_dialog_and_ends_the_scan() {
        fn hang(_: &Request, _: usize, cancel: &AtomicBool) -> Result<Vec<u8>, Error> {
            while !cancel.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(Error::Cancelled)
        }
        let mut ctx = test_ctx();
        let mut p = opened(Backend { scan: hang, ..FAKE }, &mut ctx);
        p.event(DIALOG, key(keysym::RETURN, false), &mut ctx);
        let cancel = p
            .scan
            .as_ref()
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .cancel
            .clone();
        p.event(DIALOG, key(keysym::ESCAPE, false), &mut ctx);
        assert!(p.dialog.is_none() && p.scan.is_none());
        assert!(cancel.load(Ordering::Relaxed), "the scan is told to stop");
        assert_eq!((p.doc.img.w, p.doc.img.h), NEW_SIZE, "the picture stays");
    }

    #[test]
    fn a_long_source_keeps_the_four_combos_on_one_right_edge() {
        fn feeder(_: &str) -> Result<Caps, Error> {
            Ok(Caps {
                sources: vec!["Automatic Document Feeder".into(), "Flatbed".into()],
                modes: vec![(Mode::Colour, "Color".into())],
                resolutions: Resolutions::List(vec![150]),
            })
        }
        reprisekit::pins::fonts();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut p = opened(
                Backend {
                    caps: feeder,
                    ..FAKE
                },
                &mut ctx,
            );
            let size = (p.children().into_iter())
                .find(|c| c.id == DIALOG)
                .unwrap()
                .size;
            ctx.size = size;
            p.draw(DIALOG, &mut Canvas::new(size.0 as u32, size.1 as u32), &ctx);
            let f = form(&p);
            let rights: Vec<i32> = [DEVICE, SOURCE, MODE, DPI]
                .map(|id| f.rect(id).unwrap().right())
                .to_vec();
            assert!(
                rights.iter().all(|&r| r == rights[0]),
                "{look:?}: {rights:?}"
            );
        }
    }

    #[test]
    fn the_longest_scanner_error_fits_the_note_in_each_interface() {
        reprisekit::pins::fonts();
        let why: String = "open of device airscan:e0:Office failed: Error during device I/O; "
            .chars()
            .cycle()
            .take(sane::MAX_ERROR_CHARS)
            .collect();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut f = super::form();
            f.set_lines(NOTE, &[worded(&Error::Failed(why.clone()))]);
            let over = f.overflows(&ctx.text, ctx.theme.fonts.size_px);
            assert!(over.iter().all(|(id, _)| *id != NOTE), "{look:?}: {over:?}");
        }
    }

    #[test]
    fn the_scan_dialog_is_pinned_in_each_interface() {
        reprisekit::pins::fonts();
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut ctx = test_ctx();
            ctx.theme = reprisekit::interfaces::theme_for(look);
            let mut p = Paint::new(None);
            p.draw(DIALOG, &mut Canvas::new(1, 1), &ctx);
            p.scan_backend = FAKE;
            p.command(menu::title::FILE, menu::row::SCAN, &ctx);
            land(&mut p, &mut ctx);
            let (scan, Some((_, f))) = (p.scan.as_mut().unwrap(), p.dialog.as_mut()) else {
                unreachable!()
            };
            let mut pic = Canvas::new(60, 80);
            pic.fill_rect(
                pic.bounds(),
                reprisekit::theme::Color::rgb(0x40, 0x80, 0xC0),
            );
            scan.preview = Some(fitted(&pic));
            scan.sync(f);
            let size = p
                .children()
                .into_iter()
                .find(|c| c.id == DIALOG)
                .unwrap()
                .size;
            ctx.size = size;
            for s in [1, 2] {
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, s);
                ctx.at_scale(s, |ctx| p.draw(DIALOG, &mut c, ctx));
                if std::env::var_os("REPRISE_PAINT_PREVIEW").is_some() {
                    reprisekit::raster::write_preview(&c, &format!("paint-scan-{look:?}-{s}"));
                }
                got.push((format!("{look:?} @{s}"), reprisekit::pins::fnv(&c)));
            }
        }
        let path = reprisekit::crate_dir!().join("tests/pins/scan.txt");
        reprisekit::pins::check_file(&path, &got);
    }
}
