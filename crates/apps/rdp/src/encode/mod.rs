//! Encoders turn stream frames into what the client is sent. They run on their own thread, so
//! a frame on the GPU never holds up the connection. H.264 comes from `reprisevideo`; bitmaps are
//! the RDP fallback.

pub mod bitmap;

pub use reprisevideo::encode::{
    Codec, EncodeError, avc444, choice, ffmpeg, hwmap, probe, reads, reads_offered,
};

use crate::stream::Frame;
use bitmap::Bitmap;
use ironrdp_server::BitmapUpdate;
use probe::Backend;
use repriseconf::remote::Quality;
use reprisevideo::encode as video;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub trait Encoder {
    /// What changed in `frame`, or all of it on a `keyframe`.
    fn encode(&mut self, frame: &Frame, keyframe: bool) -> Result<Encoded, EncodeError>;

    /// `frame` again once the screen went still, clearing what P pictures left behind: a
    /// keyframe unless the encoder has a cheaper picture for it.
    fn refresh(&mut self, frame: &Frame) -> Result<Encoded, EncodeError> {
        self.encode(frame, true)
    }

    /// The quality to code at from now on, for an encoder coded at constant QP.
    fn set_quality(&mut self, _quality: Quality) {}

    /// Code both AVC444 views from the next frame on, or AVC420 only.
    fn set_avc444(&mut self, _on: bool) {}

    /// Code pictures scaled to `target` from the next frame on; None codes them at their own size.
    fn set_target(&mut self, _target: Option<(u32, u32)>) {}
}

impl<T: video::Encoder> Encoder for T {
    fn encode(&mut self, frame: &Frame, keyframe: bool) -> Result<Encoded, EncodeError> {
        video::Encoder::encode(self, frame, keyframe).map(Encoded::from)
    }

    fn refresh(&mut self, frame: &Frame) -> Result<Encoded, EncodeError> {
        video::Encoder::refresh(self, frame).map(Encoded::from)
    }

    fn set_quality(&mut self, quality: Quality) {
        video::Encoder::set_quality(self, quality);
    }

    fn set_avc444(&mut self, on: bool) {
        video::Encoder::set_avc444(self, on);
    }

    fn set_target(&mut self, target: Option<(u32, u32)>) {
        video::Encoder::set_target(self, target);
    }
}

pub enum Encoded {
    /// Pictures for IronRDP's bitmap codecs (RemoteFX, planar or plain bitmaps, as the client
    /// supports them).
    Bitmap(Vec<BitmapUpdate>),
    /// One H.264 access unit in Annex-B, and the parts of the picture it changes.
    Avc420 {
        data: Vec<u8>,
        regions: Vec<crate::stream::Rect>,
    },
    /// One picture's AVC444 views in Annex-B, and the parts of the picture they change.
    Avc444 {
        main: Vec<u8>,
        aux: Option<Vec<u8>>,
        regions: Vec<crate::stream::Rect>,
        layout: avc444::AuxLayout,
    },
    /// AVC444 views of a refresh, the auxiliary view an I picture.
    AuxRefresh {
        main: Vec<u8>,
        aux: Vec<u8>,
        regions: Vec<crate::stream::Rect>,
        layout: avc444::AuxLayout,
    },
    Nothing,
}

impl From<video::Encoded> for Encoded {
    fn from(e: video::Encoded) -> Encoded {
        match e {
            video::Encoded::Avc420 { data, regions } => Encoded::Avc420 { data, regions },
            video::Encoded::Avc444 {
                main,
                aux,
                regions,
                layout,
            } => Encoded::Avc444 {
                main,
                aux,
                regions,
                layout,
            },
            video::Encoded::AuxRefresh {
                main,
                aux,
                regions,
                layout,
            } => Encoded::AuxRefresh {
                main,
                aux,
                regions,
                layout,
            },
            video::Encoded::Nothing => Encoded::Nothing,
        }
    }
}

/// Builds the H.264 encoder of a backend, coding at a quality and a frame rate.
pub type Make = Box<dyn FnMut(Backend, Quality, u32) -> Result<Box<dyn Encoder>, EncodeError>>;

/// H.264 from the first backend of [`Switch::select`]'s order that starts and codes, each failure
/// handing on to the next; bitmaps after the last, or when the connection takes no H.264.
pub struct Switch {
    make: Make,
    order: Vec<Backend>,
    /// The index in `order` of the backend in use; past its end once all failed.
    at: usize,
    /// `order[at]`'s encoder, built on its first frame.
    h264: Option<Box<dyn Encoder>>,
    quality: Quality,
    /// The frame rate `h264` was opened at; its time base and level follow it.
    frame_rate: u32,
    avc444: bool,
    target: Option<(u32, u32)>,
    bitmap: Box<dyn Encoder>,
}

impl Switch {
    /// Bitmaps until [`Switch::select`] names backends.
    pub fn new(make: Make) -> Switch {
        Switch {
            make,
            order: Vec::new(),
            at: 0,
            h264: None,
            quality: Quality::Balanced,
            frame_rate: 60,
            avc444: false,
            target: None,
            bitmap: Box::new(Bitmap),
        }
    }

    /// A switch that never codes H.264.
    pub fn bitmaps() -> Switch {
        Switch::new(Box::new(|_, _, _| Err(EncodeError("no H.264 here".into()))))
    }

    #[cfg(test)]
    pub fn with_bitmap(mut self, bitmap: Box<dyn Encoder>) -> Switch {
        self.bitmap = bitmap;
        self
    }

    /// Code H.264 with `order`'s backends from the next frame on, starting over at the first;
    /// that frame opens a new encoder, so it is an IDR.
    pub fn select(&mut self, order: Vec<Backend>) {
        self.order = order;
        self.at = 0;
        self.h264 = None;
    }

    /// `frame` as H.264 when `h264` is asked for and a backend still works, else as bitmaps; as
    /// the encoder's [`Encoder::refresh`] on `refresh`.
    pub fn encode(
        &mut self,
        frame: &Frame,
        mut keyframe: bool,
        mut refresh: bool,
        h264: bool,
    ) -> Result<Encoded, EncodeError> {
        if !h264 {
            return self.bitmap.encode(frame, keyframe);
        }
        while let Some(&backend) = self.order.get(self.at) {
            let made = match self.h264.take() {
                Some(encoder) => Ok(encoder),
                None => (self.make)(backend, self.quality, self.frame_rate).map(|mut encoder| {
                    encoder.set_avc444(self.avc444);
                    encoder.set_target(self.target);
                    encoder
                }),
            };
            let error = match made {
                Ok(mut encoder) => match match refresh {
                    true => encoder.refresh(frame),
                    false => encoder.encode(frame, keyframe),
                } {
                    Ok(encoded) => {
                        self.h264 = Some(encoder);
                        return Ok(encoded);
                    }
                    Err(e) => e,
                },
                Err(e) => e,
            };
            self.at += 1;
            keyframe = true;
            refresh = false;
            let next = self.order.get(self.at).copied();
            match next {
                Some(next) => log::warn!(
                    "{} failed, using {} instead: {error}",
                    backend.label(Codec::H264),
                    next.label(Codec::H264)
                ),
                None => log::warn!("H.264 failed, sending bitmaps from now on: {error}"),
            }
            if !reads(next, frame) {
                return Err(error);
            }
        }
        self.bitmap.encode(frame, keyframe)
    }

    pub fn set_quality(&mut self, quality: Quality) {
        self.quality = quality;
        if let Some(h264) = &mut self.h264 {
            h264.set_quality(quality);
        }
    }

    /// Code at `frame_rate` from the next frame on; a new rate opens a new encoder there, an IDR.
    pub fn set_frame_rate(&mut self, frame_rate: u32) {
        if frame_rate != self.frame_rate {
            self.frame_rate = frame_rate;
            if self.h264.take().is_some() {
                log::info!("reopening the H.264 encoder at {frame_rate} frames a second");
            }
        }
    }

    pub fn set_avc444(&mut self, on: bool) {
        self.avc444 = on;
        if let Some(h264) = &mut self.h264 {
            h264.set_avc444(on);
        }
    }

    pub fn set_target(&mut self, target: Option<(u32, u32)>) {
        self.target = target;
        if let Some(h264) = &mut self.h264 {
            h264.set_target(target);
        }
    }

    /// The backend that codes the next H.264 frame; None for bitmaps only.
    pub fn using(&self) -> Option<Backend> {
        self.order.get(self.at).copied()
    }

    /// Every backend of the order failed.
    #[cfg(test)]
    pub fn fell_back(&self) -> bool {
        !self.order.is_empty() && self.using().is_none()
    }
}

pub struct Job {
    pub frame: Frame,
    pub keyframe: bool,
    /// The frame goes again through [`Encoder::refresh`].
    pub refresh: bool,
    pub h264: bool,
    pub quality: Quality,
    pub frame_rate: u32,
    /// Both AVC444 views are asked for.
    pub avc444: bool,
    /// The size the client shows the picture at; None for the frame's own.
    pub target: Option<(u32, u32)>,
    /// Handed back in [`Done`], to tell a result from before an activation apart.
    pub epoch: u64,
    /// A new encoder choice's backends, for [`Switch::select`].
    pub order: Option<Vec<Backend>>,
    /// Counts encoder choices; handed back in [`Done`].
    pub choice: u64,
}

pub struct Done {
    pub epoch: u64,
    /// The job asked for a keyframe.
    pub keyframe: bool,
    /// The job asked for a refresh.
    pub refresh: bool,
    pub encoded: Result<Encoded, EncodeError>,
    pub choice: u64,
    /// The backend that codes H.264 after this frame; None once every one failed.
    pub using: Option<Backend>,
}

/// The encoding thread: [`Job`]s in, [`Done`]s out in the same order. It ends when the
/// `Worker` drops.
pub struct Worker {
    jobs: std::sync::mpsc::Sender<Job>,
    pub done: UnboundedReceiver<Done>,
}

impl Worker {
    /// Start the thread with the [`Switch`] `make` builds there, so the encoder's GPU objects
    /// stay on one thread.
    pub fn spawn(make: impl FnOnce() -> Switch + Send + 'static) -> std::io::Result<Worker> {
        let (jobs, rx) = std::sync::mpsc::channel::<Job>();
        let (tx, done) = unbounded_channel();
        std::thread::Builder::new()
            .name("reprise-rdp-encode".into())
            .spawn(move || run(make(), rx, tx))?;
        Ok(Worker { jobs, done })
    }

    pub fn send(&self, job: Job) {
        let _ = self.jobs.send(job);
    }
}

fn run(mut switch: Switch, jobs: std::sync::mpsc::Receiver<Job>, done: UnboundedSender<Done>) {
    while let Ok(job) = jobs.recv() {
        if let Some(order) = job.order {
            switch.select(order);
        }
        switch.set_quality(job.quality);
        switch.set_frame_rate(job.frame_rate);
        switch.set_avc444(job.avc444);
        switch.set_target(job.target);
        let encoded = switch.encode(&job.frame, job.keyframe, job.refresh, job.h264);
        let finished = Done {
            epoch: job.epoch,
            keyframe: job.keyframe,
            refresh: job.refresh,
            encoded,
            choice: job.choice,
            using: switch.using(),
        };
        if done.send(finished).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::{DRM_FORMAT_MOD_LINEAR, FrameBuffer, Rect};
    use reprisevideo::encode::ffmpeg::Ffmpeg;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    /// DRM_FORMAT_NV12, a format the encoders don't take from the screen.
    const NV12: u32 = u32::from_le_bytes(*b"NV12");

    fn silence() {
        ::ffmpeg::util::log::set_level(::ffmpeg::util::log::Level::Quiet);
    }

    fn x264() -> Ffmpeg {
        silence();
        Ffmpeg::new(
            Backend::Software,
            Path::new(probe::RENDER_NODE),
            60,
            Quality::Balanced,
        )
        .unwrap()
    }

    /// A grey `size` frame with `damage`.
    fn frame(size: (u32, u32), damage: Vec<Rect>) -> Frame {
        let data = vec![0x80; (size.0 * size.1 * 4) as usize];
        Frame::detached(data, size, damage)
    }

    struct Broken;

    impl Encoder for Broken {
        fn encode(&mut self, _: &Frame, _: bool) -> Result<Encoded, EncodeError> {
            Err(EncodeError("the GPU hung".into()))
        }
    }

    fn sizes(encoded: Result<Encoded, EncodeError>) -> Vec<(u16, u16)> {
        match encoded {
            Ok(Encoded::Bitmap(updates)) => updates
                .iter()
                .map(|u| (u.width.get(), u.height.get()))
                .collect(),
            _ => panic!("a bitmap"),
        }
    }

    #[test]
    fn a_va_error_falls_back_to_bitmap() {
        let mut switch = Switch::new(Box::new(|_, _, _| Ok(Box::new(Broken))));
        switch.select(vec![Backend::Software]);
        let damage = Rect {
            x: 1,
            y: 0,
            width: 1,
            height: 1,
        };
        let frame = Frame::detached(vec![0; 4 * 2 * 4], (4, 2), vec![damage]);
        assert_eq!(
            sizes(switch.encode(&frame, false, false, true)),
            vec![(4, 2)],
            "the frame that failed goes whole as a bitmap"
        );
        assert!(switch.fell_back());
        assert_eq!(
            sizes(switch.encode(&frame, false, false, true)),
            vec![(1, 1)],
            "later frames go as bitmaps of their damage"
        );
    }

    /// Each frame a [`Recorder`] coded: its backend and whether a keyframe was asked for.
    type Coded = std::sync::Arc<std::sync::Mutex<Vec<(Backend, bool)>>>;

    /// Codes an empty access unit.
    struct Recorder(Backend, Coded);

    impl Encoder for Recorder {
        fn encode(&mut self, frame: &Frame, keyframe: bool) -> Result<Encoded, EncodeError> {
            self.1.lock().unwrap().push((self.0, keyframe));
            Ok(Encoded::Avc420 {
                data: vec![0, 0, 0, 1, 0x65],
                regions: vec![Rect::full(frame.size)],
            })
        }
    }

    #[test]
    fn a_refresh_goes_to_the_encoders_refresh() {
        let mut switch = Switch::new(Box::new(|_, _, _| Ok(Box::new(x264()))));
        switch.select(vec![Backend::Software]);
        switch.set_avc444(true);
        let frame = frame((192, 144), vec![Rect::full((192, 144))]);
        switch.encode(&frame, true, false, true).unwrap();
        assert!(matches!(
            switch.encode(&frame, false, true, true),
            Ok(Encoded::AuxRefresh { .. })
        ));

        let coded = Coded::default();
        let log = coded.clone();
        let mut switch = Switch::new(Box::new(move |b, _, _| {
            Ok(Box::new(Recorder(b, log.clone())))
        }));
        switch.select(vec![Backend::Software]);
        switch.encode(&frame, false, true, true).unwrap();
        assert_eq!(
            *coded.lock().unwrap(),
            [(Backend::Software, true)],
            "an encoder with no refresh of its own codes a keyframe"
        );
    }

    #[test]
    fn a_chosen_encoder_that_fails_to_open_hands_the_frame_to_the_next() {
        crate::listen::tests::capture_log();
        let coded = Coded::default();
        let log = coded.clone();
        let mut switch = Switch::new(Box::new(move |backend, _, _| match backend {
            Backend::Nvenc => Err(EncodeError("no CUDA".into())),
            _ => Ok(Box::new(Recorder(backend, log.clone()))),
        }));
        switch.select(vec![Backend::Nvenc, Backend::Software]);
        let frame = Frame::detached(vec![0; 4 * 2 * 4], (4, 2), vec![Rect::full((4, 2))]);
        assert!(matches!(
            switch.encode(&frame, false, false, true),
            Ok(Encoded::Avc420 { .. })
        ));
        switch.encode(&frame, false, false, true).unwrap();
        assert_eq!(
            *coded.lock().unwrap(),
            [(Backend::Software, true), (Backend::Software, false)],
            "the frame NVENC could not take is x264's first, a keyframe"
        );
        assert_eq!(switch.using(), Some(Backend::Software));
        assert_eq!(
            crate::listen::tests::times_logged(
                "NVENC H.264 failed, using Software H.264 instead: no CUDA"
            ),
            1
        );
    }

    /// A frame in a dma-buf of `modifier`, which no encoder here reads.
    fn dmabuf(modifier: u64) -> Frame {
        let mut frame = Frame::detached(Vec::new(), (4, 2), vec![Rect::full((4, 2))]);
        let fd = std::fs::File::open("/dev/null").unwrap();
        frame.buffer = FrameBuffer::Dmabuf {
            objects: vec![std::sync::Arc::new(fd.into())],
            fourcc: crate::stream::XRGB8888,
            modifier,
            planes: Vec::new(),
        };
        frame
    }

    const VAAPI: Backend = Backend::Vaapi { low_power: false };
    const Y_TILED: u64 = 0x0100_0000_0000_0002;

    #[test]
    fn a_tiled_frame_a_gpu_failed_on_is_not_handed_to_the_cpu() {
        let coded = Coded::default();
        let log = coded.clone();
        let mut switch = Switch::new(Box::new(move |backend, _, _| match backend {
            VAAPI => Ok(Box::new(Broken)),
            _ => Ok(Box::new(Recorder(backend, log.clone()))),
        }));
        switch.select(vec![VAAPI, Backend::Software]);
        assert!(switch.encode(&dmabuf(Y_TILED), false, false, true).is_err());
        assert_eq!(
            switch.using(),
            Some(Backend::Software),
            "x264 codes the next frame"
        );
        assert!(coded.lock().unwrap().is_empty(), "x264 got no tiled buffer");
        switch
            .encode(&dmabuf(DRM_FORMAT_MOD_LINEAR), true, false, true)
            .unwrap();
        assert_eq!(*coded.lock().unwrap(), [(Backend::Software, true)]);

        switch.select(vec![VAAPI]);
        assert!(
            switch.encode(&dmabuf(Y_TILED), false, false, true).is_err(),
            "nor to the bitmap encoder"
        );
        assert!(switch.fell_back());
    }

    #[test]
    fn a_shared_memory_frame_is_for_the_cpu_only() {
        let shm = Frame::detached(vec![0; 4 * 2 * 4], (4, 2), Vec::new());
        assert!(reads(Some(Backend::Software), &shm));
        assert!(reads(None, &shm));
        assert!(!reads(Some(VAAPI), &shm));
        assert!(reads(Some(VAAPI), &dmabuf(Y_TILED)));
        assert!(!reads(Some(Backend::Software), &dmabuf(Y_TILED)));
        assert!(reads(None, &dmabuf(DRM_FORMAT_MOD_LINEAR)));
    }

    #[test]
    fn va_api_takes_a_linear_frame_only_with_256_byte_rows() {
        let linear = |stride| {
            let mut frame = dmabuf(DRM_FORMAT_MOD_LINEAR);
            if let FrameBuffer::Dmabuf { planes, .. } = &mut frame.buffer {
                planes.push(crate::stream::Plane {
                    object: 0,
                    offset: 0,
                    stride,
                });
            }
            frame
        };
        for stride in [10648, 5464, 7684] {
            assert!(
                !reads(Some(VAAPI), &linear(stride)),
                "VA-API is not handed LINEAR rows of {stride} bytes"
            );
            assert!(
                reads(Some(Backend::Software), &linear(stride)),
                "x264 reads them"
            );
            assert!(
                reads(Some(Backend::Vulkan), &linear(stride)),
                "Vulkan maps them"
            );
        }
        assert!(reads(Some(VAAPI), &linear(10752)));
        assert!(reads(Some(VAAPI), &linear(7680)));
    }

    /// The targets each encoder a [`Switch`] made was given.
    type Targets = std::sync::Arc<std::sync::Mutex<Vec<Option<(u32, u32)>>>>;

    struct Sized(Targets);

    impl Encoder for Sized {
        fn encode(&mut self, frame: &Frame, _: bool) -> Result<Encoded, EncodeError> {
            Ok(Encoded::Avc420 {
                data: vec![0, 0, 0, 1, 0x65],
                regions: vec![Rect::full(frame.size)],
            })
        }

        fn set_target(&mut self, target: Option<(u32, u32)>) {
            self.0.lock().unwrap().push(target);
        }
    }

    #[test]
    fn a_frame_rate_reopen_keeps_the_target() {
        let targets = Targets::default();
        let given = targets.clone();
        let mut switch = Switch::new(Box::new(move |_, _, _| Ok(Box::new(Sized(given.clone())))));
        switch.select(vec![Backend::Software]);
        switch.set_target(Some((960, 540)));
        let frame = Frame::detached(vec![0; 4 * 2 * 4], (4, 2), vec![Rect::full((4, 2))]);
        switch.encode(&frame, false, false, true).unwrap();
        switch.set_frame_rate(30);
        switch.encode(&frame, false, false, true).unwrap();
        assert_eq!(
            *targets.lock().unwrap(),
            [Some((960, 540)), Some((960, 540))],
            "the encoder reopened at 30 frames a second codes at 960x540 too"
        );
    }

    #[test]
    fn an_encoder_that_failed_to_start_falls_back_on_the_first_h264_frame() {
        let worker = Worker::spawn(|| {
            Switch::new(Box::new(|_, _, _| {
                Err(EncodeError("no H.264 encoder".into()))
            }))
        })
        .unwrap();
        let mut done = worker.done;
        let frame = |damage| Frame::detached(vec![0; 4 * 2 * 4], (4, 2), vec![damage]);
        let small = Rect {
            x: 1,
            y: 0,
            width: 1,
            height: 1,
        };
        for (h264, epoch) in [(false, 1), (true, 2), (true, 3)] {
            let job = Job {
                frame: frame(small),
                keyframe: false,
                refresh: false,
                h264,
                quality: Quality::Balanced,
                frame_rate: 60,
                avc444: false,
                target: None,
                epoch,
                order: (epoch == 1).then(|| vec![Backend::Software]),
                choice: 1,
            };
            let _ = worker.jobs.send(job);
        }
        let bitmaps_only = done.blocking_recv().unwrap();
        assert_eq!(
            bitmaps_only.using,
            Some(Backend::Software),
            "a bitmap job leaves H.264 untried"
        );
        assert_eq!(sizes(bitmaps_only.encoded), vec![(1, 1)]);
        let first = done.blocking_recv().unwrap();
        assert_eq!(first.using, None, "the first H.264 job falls back");
        assert_eq!(sizes(first.encoded), vec![(4, 2)], "as one whole bitmap");
        let later = done.blocking_recv().unwrap();
        assert_eq!(later.using, None);
        assert_eq!(sizes(later.encoded), vec![(1, 1)]);
    }
    #[test]
    fn an_encoder_that_fails_to_open_falls_back_on_the_first_frame() {
        silence();
        let vaapi = Backend::Vaapi { low_power: false };
        let mut switch = Switch::new(Box::new(|backend, quality, frame_rate| {
            Ffmpeg::new(backend, Path::new("/dev/null"), frame_rate, quality)
                .map(|f| Box::new(f) as Box<dyn Encoder>)
        }));
        switch.select(vec![vaapi]);
        let damage = Rect {
            x: 1,
            y: 0,
            width: 1,
            height: 1,
        };
        let first = switch.encode(&frame((4, 2), vec![damage]), false, false, true);
        assert!(switch.fell_back());
        match first {
            Ok(Encoded::Bitmap(updates)) => {
                let sizes: Vec<_> = (updates.iter())
                    .map(|u| (u.width.get(), u.height.get()))
                    .collect();
                assert_eq!(sizes, [(4, 2)], "the first frame goes whole as a bitmap");
            }
            _ => panic!("bitmaps"),
        }
    }

    /// Records whether each bitmap frame was asked for as a keyframe.
    struct Keyframes(Arc<Mutex<Vec<bool>>>);

    impl Encoder for Keyframes {
        fn encode(&mut self, _: &Frame, keyframe: bool) -> Result<Encoded, EncodeError> {
            self.0.lock().unwrap().push(keyframe);
            Ok(Encoded::Nothing)
        }
    }

    #[test]
    fn an_encoder_that_fails_on_its_first_frame_falls_back_once() {
        crate::listen::tests::capture_log();
        let keyframes = Arc::default();
        let mut switch = Switch::new(Box::new(|_, _, _| Ok(Box::new(x264()))))
            .with_bitmap(Box::new(Keyframes(Arc::clone(&keyframes))));
        switch.select(vec![Backend::Software]);
        let size = (4, 2);
        let mut nv12 = frame(size, vec![Rect::full(size)]);
        if let FrameBuffer::Shm { fourcc, .. } = &mut nv12.buffer {
            *fourcc = NV12;
        }
        for _ in 0..3 {
            switch.encode(&nv12, false, false, true).unwrap();
        }
        assert!(switch.fell_back());
        assert_eq!(
            *keyframes.lock().unwrap(),
            [true, false, false],
            "one bitmap keyframe, then damage"
        );
        let line =
            format!("H.264 failed, sending bitmaps from now on: format {NV12:#x} is not supported");
        assert_eq!(
            crate::listen::tests::times_logged(&line),
            1,
            "one journal line"
        );
    }
}
