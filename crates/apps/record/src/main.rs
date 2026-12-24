//! reprise-record: records a screen, or an area of it, and with `--sound` what plays (with
//! `--microphone` the default source mixed in), into an MP4 file the compositor made and handed it
//! open, until SIGINT or SIGTERM or until the screen goes.
//! On failure, or exiting [`ENDED_EARLY`] or [`SOUND_STOPPED`], its last line on stderr is the
//! reason; exiting [`MICROPHONE_STOPPED`], the saved notice's line. Its settings are `[recording]`.
//!
//! Exits: 0 once the file is closed; [`ENDED_EARLY`] when the recording stopped by itself after
//! its file was started (the screen changed size or format, the encoder or a write failed, the
//! file could not be closed, or frames the encoder cannot read lasted `UNREADABLE_FOR`), the file
//! playable up to there; [`SOUND_STOPPED`] when a `--sound` recording ran to its end and closed
//! its file but the capture of what plays stopped before; [`MICROPHONE_STOPPED`] likewise when the
//! microphone's did, or never opened; [`STOPPED_UNSTARTED`] when a stop came before its file was
//! started, the file left empty; 1 on any other failure, before the file was started.
//!
//! The file is written as fragments of [`FRAGMENT`] and becomes a plain MP4, its index at the
//! end, as it closes: one never closed, its recorder killed or its disk full, plays up to its last
//! whole fragment. When the screen goes still, its last picture is repeated until the encoder has
//! given it out and a fragment has it; from then on only the sound goes on.
//!
//! `--probe` prints what codes here and exits 0, or 1 when FFmpeg fails to start: a `video CODEC
//! ENCODER` line for each encoder choice that codes a test frame in that codec (`video h265
//! vaapi`), then an `audio CODEC` line for each audio codec the MP4 muxer takes (`audio opus`).
//! Settings greys what it leaves out.

mod args;
mod fallback;
mod movie;
mod pace;
mod portal;
mod refresh;
mod sound;

use args::{Area, Args, Command};
use fallback::{Ask, Backends, Step};
use ffmpeg::Packet;
use movie::{CodeError, Coding, Movie};
use pace::{Pace, Pacer, Want};
use repriseconf::recording::{AudioCodec, CLOSING, Probed, RateMode, Recording};
use repriseconf::remote::EncoderChoice;
use reprisekit::tr;
use reprisevideo::encode::probe::{self, Backend};
use reprisevideo::encode::rate::RateControl;
use reprisevideo::encode::{Codec, choice};
use reprisevideo::monitor::{Ended, Tap};
use reprisevideo::stream::{self, Frame, FrameBuffer};
use sound::{Sound, Source};
use std::io::Write;
use std::os::fd::RawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

reprisekit::strings!("record");

/// What PipeWire's streams name the program.
const APP: &str = "Screen Recorder";

fn main() -> ExitCode {
    if std::env::var_os("SVT_LOG").is_none() {
        // SAFETY: no other thread runs yet. SVT-AV1 prints its settings and warnings otherwise.
        unsafe { std::env::set_var("SVT_LOG", "1") };
    }
    reprisebus::journal::init_logger(reprisebus::journal::PROGRAM_FILTER);
    reprisebus::journal::log_panics();
    let args = match args::parse(std::env::args_os().skip(1)) {
        Ok(Command::Record(a)) => a,
        Ok(Command::Probe) => return probe_command(),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    // Blocked before any thread starts, so only `signals` takes them.
    let stop = block_stop_signals();
    match record(&args, stop) {
        Ok(Outcome::Saved) => ExitCode::SUCCESS,
        Ok(Outcome::EndedEarly(e)) => {
            log::warn!("the recording ended early: {e}");
            eprintln!("{e}");
            ExitCode::from(ENDED_EARLY)
        }
        Ok(Outcome::SoundStopped(e)) => {
            eprintln!("{e}");
            ExitCode::from(SOUND_STOPPED)
        }
        Ok(Outcome::MicrophoneStopped(e)) => {
            eprintln!("{e}");
            ExitCode::from(MICROPHONE_STOPPED)
        }
        Ok(Outcome::Stopped) => {
            log::info!("stopped before the recording started");
            ExitCode::from(STOPPED_UNSTARTED)
        }
        Err(e) => {
            log::warn!("recording failed: {e}");
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// `--probe`: what [`probe_text`] finds, on stdout.
fn probe_command() -> ExitCode {
    if let Err(e) = ffmpeg::init() {
        eprintln!("FFmpeg: {e}");
        return ExitCode::FAILURE;
    }
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
    let conn = wayland_client::Connection::connect_to_env().ok();
    print!("{}", probe_text(conn.as_ref()));
    ExitCode::SUCCESS
}

/// The encoder choices that code each codec, in [`Backend::ALL`]'s order, and the audio codecs
/// that record into MP4, as [`Probed::to_text`] writes them.
fn probe_text(conn: Option<&wayland_client::Connection>) -> String {
    let (_, working) = probe::probe(conn, &Codec::ALL, probe::file_test);
    let working: Vec<_> = working.into_iter().map(|(c, b, _)| (c, b)).collect();
    probed(&working, sound::accepted).to_text()
}

/// `working` as one encoder choice a codec, and the audio codecs `accepted` takes.
fn probed(working: &[(Codec, Backend)], accepted: impl Fn(AudioCodec) -> bool) -> Probed {
    let mut video = Vec::new();
    for codec in Codec::ALL {
        for backend in Backend::ALL {
            let pair = (codec, backend.choice());
            if working.contains(&(codec, backend)) && !video.contains(&pair) {
                video.push(pair);
            }
        }
    }
    let audio = AudioCodec::ALL
        .into_iter()
        .filter(|&a| accepted(a))
        .collect();
    Probed { video, audio }
}

enum Event {
    Frame(Frame, Instant),
    Sound(Source, Vec<u8>, Instant),
    /// SIGINT or SIGTERM.
    Stop,
    /// The screen's stream ended.
    Ended,
    /// The capture of what plays ended before the recording, and why.
    SoundStopped(String),
    /// The microphone's capture ended before the recording, and why; the recording goes on.
    MicrophoneStopped(String),
}

/// Why coding ended without an error.
#[derive(Debug, PartialEq)]
enum End {
    Stopped,
    StreamEnded,
}

/// The exit status of a recording that stopped by itself after its file was started; the file
/// plays up to there.
const ENDED_EARLY: u8 = 3;
/// The exit status of a recording saved whole whose sound stopped before its end.
const SOUND_STOPPED: u8 = 4;
/// The exit status of a recorder stopped before its file was started; nothing was written.
const STOPPED_UNSTARTED: u8 = 5;
/// The exit status of a recording saved whole whose microphone stopped before its end.
const MICROPHONE_STOPPED: u8 = 6;

#[derive(Debug, PartialEq)]
enum Outcome {
    Saved,
    /// Why the recording stopped by itself.
    EndedEarly(String),
    /// Why the sound stopped in a recording that ran to its end.
    SoundStopped(String),
    /// The saved notice's line for a microphone that stopped, or never opened, in a recording that
    /// ran to its end with what plays.
    MicrophoneStopped(String),
    /// A stop came before the file was started.
    Stopped,
}

fn record(args: &Args, stop: libc::sigset_t) -> Result<Outcome, String> {
    let into = movie_url(args.fd)?;
    ffmpeg::init().map_err(|e| format!("FFmpeg: {e}"))?;
    ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Error);
    let settings = repriseconf::current().recording;
    let codec = settings.codec;
    let sound = args
        .sound
        .then(|| open_sound(&settings, Sound::open))
        .transpose()?
        .map(|s| match args.microphone {
            true => s.with_microphone(),
            false => s,
        });
    let (tx, events) = mpsc::channel();
    let stopping = Arc::new(AtomicBool::new(false));
    signals(stop, tx.clone(), stopping.clone());
    let picked = std::thread::spawn({
        let (area, output) = (args.area, args.output.clone());
        move || {
            let conn = wayland_client::Connection::connect_to_env().ok();
            let refresh = conn.as_ref().and_then(|c| refresh::refresh_hz(c, &output));
            let found = encoders(conn.as_ref(), area, codec, settings.encoder);
            (found, refresh)
        }
    });
    let cast = portal::Cast::start().map_err(|e| tr!("share-failed", error = e.to_string()))?;
    let screen = (cast.screen(&args.output).cloned())
        .ok_or_else(|| tr!("screen-not-shared", name = args.output.as_str()))?;
    let ((device, order), refresh) = picked.join().map_err(|_| tr!("encoder-search-failed"))?;
    #[cfg(feature = "fallback-test")]
    let (order, forced) = forced::order(order);
    let (first, modifiers) = first_encoder(&order, codec)?;
    let making = making(&settings, refresh, sound);
    log::info!(
        "recording {}, {} first, {:?} at {} Hz",
        args.output,
        first.label(codec),
        making.coding.rate,
        making.coding.rate_hint
    );
    let fd = cast.pipewire()?;
    let (stream, mut frames, _sizes) =
        stream::spawn(fd, screen.node, modifiers, making.stream_rate, APP, || {})?;
    let video_tx = tx.clone();
    std::thread::Builder::new()
        .name("reprise-record-frames".into())
        .spawn(move || {
            while let Some(frame) = frames.blocking_recv() {
                if video_tx.send(Event::Frame(frame, Instant::now())).is_err() {
                    return;
                }
            }
            let _ = video_tx.send(Event::Ended);
        })
        .map_err(|e| e.to_string())?;
    let offer = stream.offer();
    let ask = move |a: &Ask| match a.again {
        false => offer.modifiers(&a.modifiers),
        true => offer.again(&a.modifiers),
    };
    let mut file = File::new(&into, &device, order, args.area, screen.size, making);
    file.ask = Box::new(ask);
    file.stopping = stopping;
    #[cfg(feature = "fallback-test")]
    {
        file.forced = forced;
    }
    if args.sound {
        let played = capture_sound(tx.clone(), Source::Played)?;
        file.captures.push((Source::Played, played));
    }
    if args.microphone {
        let tx = tx.clone();
        file.listen = Some(Box::new(move || capture_sound(tx, Source::Microphone)));
    }
    let ended = file.run(&events);
    // From here on the recorder only finishes the file: the compositor waits while it works.
    drop((stream, cast));
    let closed = file.finish();
    let heard = file.sound.as_ref().is_some_and(Sound::heard_microphone);
    if args.microphone && !heard && file.microphone_stopped.is_none() {
        log::info!("the microphone sent no sound; the recording has what plays only");
    }
    let lost = (file.sound_stopped.take(), file.microphone_stopped.take());
    outcome(file.started(), file.started_writing(), ended, lost, closed)
}

/// What a recording comes to: `ended` is how coding ended, `lost` why the sound and why the
/// microphone stopped when they did, `closed` how the file closed; a file started but not closed
/// plays up to its last whole fragment.
fn outcome(
    started: bool,
    writing: bool,
    ended: Result<End, String>,
    lost: (Option<String>, Option<String>),
    closed: Result<(), String>,
) -> Result<Outcome, String> {
    let none = || tr!("no-picture");
    match (started, writing, ended, closed) {
        (_, false, Ok(End::Stopped), _) => Ok(Outcome::Stopped),
        (false, ..) | (true, false, Ok(_), _) => Err(none()),
        (true, false, Err(e), _) => Err(e),
        (true, true, _, Err(e)) | (true, true, Err(e), Ok(())) => Ok(Outcome::EndedEarly(e)),
        (true, true, Ok(End::StreamEnded), Ok(())) => Ok(Outcome::EndedEarly(tr!("screen-gone"))),
        (true, true, Ok(End::Stopped), Ok(())) => Ok(match lost {
            (Some(why), _) => Outcome::SoundStopped(why),
            (None, Some(why)) => Outcome::MicrophoneStopped(why),
            (None, None) => Outcome::Saved,
        }),
    }
}

/// The path FFmpeg opens to write the movie into `fd`, an inherited regular file. Through
/// /proc the open reaches the descriptor's own file, so a name swapped in the folder meanwhile
/// is never followed.
fn movie_url(fd: RawFd) -> Result<PathBuf, String> {
    // SAFETY: all-zero is a valid stat, and fstat only fills it; a closed `fd` fails.
    let (done, st) = unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        (libc::fstat(fd, &mut st), st)
    };
    if done != 0 || st.st_mode & libc::S_IFMT != libc::S_IFREG {
        return Err(tr!("not-a-file", fd = fd.to_string()));
    }
    Ok(PathBuf::from(format!("/proc/self/fd/{fd}")))
}

/// The first encoder of `order`, or the reason the recording cannot start.
fn first_encoder(
    order: &[(Backend, Vec<u64>)],
    codec: Codec,
) -> Result<&(Backend, Vec<u64>), String> {
    (order.first()).ok_or_else(|| tr!("no-video-encoder", codec = codec.label()))
}

/// The sound encoder `r` asks for, opened by `open`, or the reason the recording cannot start.
fn open_sound(
    r: &Recording,
    open: impl FnOnce(AudioCodec, u32, bool, u8) -> Result<Sound, String>,
) -> Result<Sound, String> {
    open(
        r.audio_codec,
        r.audio_bitrate,
        r.audio_vbr,
        r.flac_compression,
    )
    .map_err(|e| {
        log::warn!("{e}");
        tr!("no-audio-encoder", codec = r.audio_codec.label())
    })
}

/// How the movie is made.
struct Making {
    coding: Coding,
    pacer: Pacer,
    /// The most frames a second the screen stream is asked for.
    stream_rate: u32,
    /// What plays is recorded with this encoder; None records no sound.
    sound: Option<Sound>,
}

/// The most a second Constant bitrate codes at the screen's rate, so a CPU encoder keeps up on
/// a 144 or 240 Hz screen.
const CONSTANT_SCREEN_HZ: u32 = 60;

/// The portal asks for each frame a period after the last ask, so its frames come a little
/// slower than the rate asked: a stream feeding a grid of `hz` slots a second asks for this many
/// more, so each slot gets a frame.
fn stream_margin(hz: u32) -> u32 {
    hz.div_ceil(10)
}

/// `settings` for a screen refreshing at `refresh_hz` (60 when unknown): the rate hint and the
/// pacer's grid are the frame rate cap or the refresh, and Constant bitrate codes every slot of
/// it, at most [`CONSTANT_SCREEN_HZ`] when no cap is set. The stream is asked for a little more
/// than that grid's rate, or with neither a cap nor Constant bitrate for every frame.
fn making(settings: &Recording, refresh_hz: Option<u32>, sound: Option<Sound>) -> Making {
    let screen_hz = refresh_hz.unwrap_or(60);
    let rate_hint = match (settings.frame_rate, settings.rate) {
        (0, RateMode::Constant) => screen_hz.min(CONSTANT_SCREEN_HZ),
        (0, _) => screen_hz,
        (cap, _) => cap,
    };
    let rate = match settings.rate {
        RateMode::Constant => RateControl::Constant(settings.bitrate),
        RateMode::Average => RateControl::Average(settings.bitrate),
        RateMode::Quality => RateControl::Quality(settings.quality),
    };
    let pacer = Pacer::new(rate_hint, settings.rate == RateMode::Constant);
    let stream_rate = match (settings.frame_rate, settings.rate) {
        (0, RateMode::Constant) | (1.., _) => rate_hint + stream_margin(rate_hint),
        (0, _) => stream::MAX_RATE,
    };
    let coding = Coding {
        codec: settings.codec,
        rate,
        rate_hint,
        keyframe_s: settings.keyframe_interval,
    };
    Making {
        coding,
        pacer,
        stream_rate,
        sound,
    }
}

/// The render node, and the backends that code `codec` to try for `choice` in Remote Desktop's
/// order, with the stream modifiers each maps. A hardware encoder gets an area cut out on its
/// GPU; one too small for it codes on the CPU from shared memory or linear buffers.
fn encoders(
    conn: Option<&wayland_client::Connection>,
    area: Option<Area>,
    codec: Codec,
    choice: EncoderChoice,
) -> (PathBuf, Vec<(Backend, Vec<u64>)>) {
    if !hardware_takes(area) {
        log::info!(
            "the area is under {} pixels a side, so {} codes it",
            probe::TEST_SIDE,
            Backend::Software.label(codec)
        );
        let node = PathBuf::from(probe::RENDER_NODE);
        let modifiers = probe::cpu_modifiers(&node);
        return (node, vec![(Backend::Software, modifiers)]);
    }
    let (device, working) = probe::probe(conn, &[codec], probe::file_test);
    let working: Vec<_> = (working.into_iter()).map(|(_, b, m)| (b, m)).collect();
    let backends: Vec<_> = working.iter().map(|(b, _)| *b).collect();
    let order = choice::order(choice, &backends);
    let with_modifiers = (order.into_iter())
        .filter_map(|b| working.iter().find(|(w, _)| *w == b).cloned())
        .collect();
    (device, with_modifiers)
}

/// Whether a hardware encoder may code `area` (None: the whole screen): the probe proved each at
/// [`probe::TEST_SIDE`] a side, and some refuse pictures much smaller.
fn hardware_takes(area: Option<Area>) -> bool {
    let side = probe::TEST_SIDE as i32;
    area.is_none_or(|a| a.width >= side && a.height >= side)
}

/// How long dropping a [`Capture`] waits for its stream to close.
const CAPTURE_CLOSE: Duration = Duration::from_secs(1);

/// A capture of sound on a thread of its own. Dropping it stops the capture and waits up to
/// [`CAPTURE_CLOSE`] for the thread to end, its stream closed.
struct Capture {
    stop: pipewire::channel::Sender<()>,
    /// Disconnects as the thread ends.
    ended: mpsc::Receiver<()>,
}

impl Capture {
    /// Run `body` on a thread called `name`, handing it the receiver the stop comes on.
    fn spawn(
        name: &str,
        body: impl FnOnce(pipewire::channel::Receiver<()>) + Send + 'static,
    ) -> Result<Capture, String> {
        let (stop, stopped) = pipewire::channel::channel();
        let (ends, ended) = mpsc::channel::<()>();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _ends = ends;
                body(stopped);
            })
            .map_err(|e| e.to_string())?;
        Ok(Capture { stop, ended })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let _ = self.ended.recv_timeout(CAPTURE_CLOSE);
    }
}

/// The default sink's monitor, or for [`Source::Microphone`] the default source, captured into
/// `tx` until the returned [`Capture`] is dropped. The microphone's stream, linked from a source,
/// shows the taskbar's microphone for as long as it runs.
fn capture_sound(tx: mpsc::Sender<Event>, source: Source) -> Result<Capture, String> {
    let (thread, tap, name) = match source {
        Source::Played => (
            "reprise-record-sound",
            Tap::Monitor(None),
            "Screen recording",
        ),
        Source::Microphone => (
            "reprise-record-mic",
            Tap::Microphone,
            "Screen recording microphone",
        ),
    };
    Capture::spawn(thread, move |stopped| {
        pipewire::init();
        let sound_tx = tx.clone();
        let samples = Box::new(move |pcm: &[u8], at| {
            let _ = sound_tx.send(Event::Sound(source, pcm.to_vec(), at));
        });
        let captured =
            reprisevideo::monitor::capture(tap, APP, name, sound::RATE, samples, stopped);
        // After a stop from the recorder nothing reads this, or `File::run` passes it over.
        let why = capture_why(source, captured);
        let _ = tx.send(match source {
            Source::Played => Event::SoundStopped(why),
            Source::Microphone => Event::MicrophoneStopped(why),
        });
    })
}

/// The saved notice's line for why `source`'s capture ended. PipeWire's own error stands as it
/// came for what plays; for the microphone a plain line stands in and the error goes to the log.
fn capture_why(source: Source, captured: Result<(), Ended>) -> String {
    match (captured, source) {
        (Err(Ended::NoMicrophone), _) => tr!("no-microphone"),
        (Err(Ended::MicrophoneLost), _) => tr!("microphone-lost"),
        (Err(Ended::NoSink), _) => tr!("no-sound-output"),
        (Err(Ended::SinkLost), _) => tr!("sound-output-lost"),
        (Err(Ended::Failed(e)), Source::Played) => e,
        (Ok(()), Source::Played) => tr!("capture-ended"),
        (end, Source::Microphone) => {
            log::warn!("the microphone stopped: {end:?}");
            tr!("microphone-stopped")
        }
    }
}

/// The movie being written: its encoders open and its header written on the first frame.
struct File<'a> {
    path: &'a Path,
    device: &'a Path,
    backends: Backends,
    /// Asks the screen's stream for other buffers.
    ask: Box<dyn FnMut(&Ask)>,
    #[cfg(any(test, feature = "fallback-test"))]
    forced: Option<Forced>,
    area: Option<Area>,
    /// The screen's logical size, which the area is in.
    logical: (i32, i32),
    coding: Coding,
    pacer: Pacer,
    /// The newest frame the pacer holds for its next slot.
    held: Option<Frame>,
    sound: Option<Sound>,
    /// The captures running and what each hears; dropping one stops it.
    captures: Vec<(Source, Capture)>,
    /// Opens the microphone's capture once the file is started; None without the microphone or
    /// once called.
    listen: Option<Box<dyn FnOnce() -> Result<Capture, String>>>,
    /// Set before a stop is sent, so a stop not yet read keeps the microphone shut.
    stopping: Arc<AtomicBool>,
    /// Why the capture of what plays ended while the recording ran.
    sound_stopped: Option<String>,
    /// Why the microphone's capture ended, or did not open, while the recording ran.
    microphone_stopped: Option<String>,
    movie: Option<Movie>,
    output: Option<ffmpeg::format::context::Output>,
    /// When the first frame came: the movie's time 0.
    start: Option<Instant>,
    /// Whether the picture stream and the sound stream have had a packet.
    begun: [bool; 2],
    /// The file as the muxer began it, see [`unclose`].
    header: Vec<u8>,
    /// When the frames the encoder cannot read began, once the file is started.
    unreadable: Option<Instant>,
}

/// A part of a frame: its size and top-left, in frame pixels.
type Cut = ((u32, u32), (u32, u32));

const VIDEO: usize = 0;
const AUDIO: usize = 1;
/// The MP4 sample entry of H.265 with its parameter sets in the header.
const HVC1: u32 = u32::from_le_bytes(*b"hvc1");
/// How much of the movie each fragment holds. A recorder that is killed loses the one it gathers
/// and the pictures its encoder holds.
const FRAGMENT: Duration = Duration::from_secs(2);
/// How much sound is kept back for pictures still to come, which a still screen has none of.
const SOUND_WAITS: Duration = Duration::from_secs(2);
/// How long frames the encoder cannot read are dropped before the recording ends.
const UNREADABLE_FOR: Duration = Duration::from_secs(2);

impl<'a> File<'a> {
    fn new(
        path: &'a Path,
        device: &'a Path,
        backends: Vec<(Backend, Vec<u64>)>,
        area: Option<Area>,
        logical: (i32, i32),
        making: Making,
    ) -> File<'a> {
        File {
            path,
            device,
            backends: Backends::new(making.coding.codec, backends),
            ask: Box::new(|_| {}),
            #[cfg(any(test, feature = "fallback-test"))]
            forced: None,
            area,
            logical,
            coding: making.coding,
            pacer: making.pacer,
            held: None,
            sound: making.sound,
            captures: Vec::new(),
            listen: None,
            stopping: Arc::default(),
            sound_stopped: None,
            microphone_stopped: None,
            movie: None,
            output: None,
            start: None,
            begun: [false; 2],
            header: Vec::new(),
            unreadable: None,
        }
    }

    fn started(&self) -> bool {
        self.start.is_some()
    }

    fn started_writing(&self) -> bool {
        self.output.is_some()
    }

    /// Code what comes until a stop, the stream's end or an error, waking for the pacer's slots
    /// between. A backlog of frames is skipped to the newest, the sound among them coded in turn,
    /// so a slow encoder drops pictures rather than falling behind.
    fn run(&mut self, events: &mpsc::Receiver<Event>) -> Result<End, String> {
        let mut held = None;
        loop {
            if held.is_none() {
                self.listen();
            }
            let event = match (held.take(), self.wake()) {
                (Some(e), _) => e,
                (None, None) => events.recv().map_err(|_| "every source ended")?,
                // An event that waits goes first, even past the slot: an encoder slower than the
                // slots else codes repeats for ever.
                (None, Some(due)) => {
                    match events.recv_timeout(due.saturating_duration_since(Instant::now())) {
                        Ok(e) => e,
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            return Err("every source ended".into());
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            self.tick(Instant::now())?;
                            continue;
                        }
                    }
                }
            };
            match event {
                Event::Frame(mut frame, mut at) => {
                    while let Ok(next) = events.try_recv() {
                        match next {
                            Event::Frame(f, t) => (frame, at) = (f, t),
                            Event::Sound(source, pcm, t) => self.sound(source, &pcm, t)?,
                            other => {
                                held = Some(other);
                                break;
                            }
                        }
                    }
                    self.frame(frame, at)?;
                }
                Event::Sound(source, pcm, at) => self.sound(source, &pcm, at)?,
                Event::Stop => return Ok(End::Stopped),
                Event::Ended => {
                    log::info!("the screen's stream ended");
                    return Ok(End::StreamEnded);
                }
                Event::SoundStopped(why) => {
                    log::warn!("recording what plays: {why}");
                    self.sound_stopped.get_or_insert(why);
                    // The microphone is heard only in frames of what plays, so it stops too.
                    self.listen = None;
                    self.captures.clear();
                }
                Event::MicrophoneStopped(why) if self.hears(Source::Microphone) => {
                    log::info!("recording on without the microphone: {why}");
                    self.microphone_stopped.get_or_insert(why);
                }
                Event::MicrophoneStopped(_) => {}
            }
        }
    }

    /// Open the microphone's capture once the file is started, so it hears only what is recorded,
    /// and not once a stop is on its way.
    fn listen(&mut self) {
        if self.output.is_none() || self.stopping.load(Ordering::Relaxed) {
            return;
        }
        let Some(open) = self.listen.take() else {
            return;
        };
        match open() {
            Ok(capture) => self.captures.push((Source::Microphone, capture)),
            Err(e) => {
                log::warn!("recording the microphone: {e}");
                self.microphone_stopped = Some(tr!("microphone-stopped"));
            }
        }
    }

    fn hears(&self, source: Source) -> bool {
        self.captures.iter().any(|(s, _)| *s == source)
    }

    /// What the next slot is for: the held frame, or the last picture again until the fragment
    /// that has it is written, which a picture [`FRAGMENT`] later does. The muxer passes that one
    /// on after [`SOUND_WAITS`] more when no sound comes.
    fn want(&self) -> Want {
        let waits = self.sound.as_ref().map_or(Duration::ZERO, |_| SOUND_WAITS);
        let written = |m: &Movie| m.gave((FRAGMENT + waits).as_millis() as i64);
        match (&self.held, &self.movie) {
            (Some(_), _) => Want::Held,
            (None, Some(movie)) if !written(movie) => Want::Repeat,
            (None, _) => Want::Nothing,
        }
    }

    /// The instant the pacer next wants [`File::tick`] called.
    fn wake(&self) -> Option<Instant> {
        let ms = self.pacer.wake(self.want())?;
        Some(self.start? + Duration::from_millis(ms.max(0) as u64))
    }

    fn frame(&mut self, frame: Frame, at: Instant) -> Result<(), String> {
        let (size, _) = self.cut(frame.size)?;
        if self.movie.as_ref().is_some_and(|m| !m.takes(&frame, size)) {
            return Err(tr!("screen-changed"));
        }
        let start = *self.start.get_or_insert(at);
        if self.movie.is_none() && !self.reopen(&frame, at)? {
            return Ok(());
        }
        match self
            .pacer
            .frame(at.duration_since(start).as_millis() as i64)
        {
            Pace::Hold => self.held = Some(frame),
            Pace::Code(pts) => {
                self.held = None;
                self.code(&frame, pts, at)?;
            }
        }
        Ok(())
    }

    /// Code the held frame or repeat the last picture when the pacer's slot is due at `at`.
    fn tick(&mut self, at: Instant) -> Result<(), String> {
        let Some(start) = self.start else {
            return Ok(());
        };
        let now = at.saturating_duration_since(start).as_millis() as i64;
        let Some(pts) = self.pacer.tick(now, self.want()) else {
            return Ok(());
        };
        if let Some(frame) = self.held.take() {
            return self.code(&frame, pts, at);
        }
        let Some(movie) = self.movie.as_mut() else {
            return Ok(());
        };
        let mut packets = Vec::new();
        movie.repeat(pts, &mut packets).map_err(|e| e.to_string())?;
        self.write(packets, VIDEO)
    }

    /// Open the next backend that reads `frame`. False drops it, the movie starting over: nothing
    /// is written yet, so the first frame coded is the movie's time 0.
    fn reopen(&mut self, frame: &Frame, at: Instant) -> Result<bool, String> {
        let (size, origin) = self.cut(frame.size)?;
        match self.open_movie(frame, size, origin, at)? {
            Some(movie) => self.movie = Some(movie),
            None => {
                self.start = None;
                self.pacer.restart();
            }
        }
        Ok(self.movie.is_some())
    }

    fn code(&mut self, frame: &Frame, pts: i64, at: Instant) -> Result<(), String> {
        let mut packets = Vec::new();
        loop {
            if self.movie.is_none() && !self.reopen(frame, at)? {
                return Ok(());
            }
            let movie = self.movie.as_mut().expect("opened above");
            match movie.code(frame, pts, &mut packets) {
                Ok(()) => break,
                Err(e) if self.output.is_none() => {
                    log::warn!("{}: {e}", movie.backend().label(movie.codec()));
                    self.movie = None;
                }
                Err(CodeError::Unreadable(e)) => {
                    let since = *self.unreadable.get_or_insert(at);
                    if since == at {
                        log::warn!("dropping frames the encoder cannot read: {e}");
                    }
                    return match at.duration_since(since) < UNREADABLE_FOR {
                        true => Ok(()),
                        false => Err(e.to_string()),
                    };
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        self.unreadable = None;
        self.write_header()?;
        self.write(packets, VIDEO)
    }

    /// The next backend in turn that reads `frame` and opens for it. None drops `frame` while the
    /// stream is asked for buffers the next backend reads.
    fn open_movie(
        &mut self,
        frame: &Frame,
        size: (u32, u32),
        origin: (u32, u32),
        at: Instant,
    ) -> Result<Option<Movie>, String> {
        let fourcc = match &frame.buffer {
            FrameBuffer::Dmabuf { fourcc, .. } | FrameBuffer::Shm { fourcc, .. } => *fourcc,
        };
        loop {
            #[cfg(any(test, feature = "fallback-test"))]
            let forced = self.forced.as_ref();
            #[cfg(not(any(test, feature = "fallback-test")))]
            let forced = None;
            let reads = |b, m: &[u64]| readable(forced, b, m, frame, at);
            let backend = match self.backends.next(at, reads) {
                Step::Open(backend) => backend,
                Step::Wait(ask) => {
                    if let Some(ask) = ask {
                        if !ask.again {
                            log::warn!(
                                "{} cannot read the screen's buffers ({}); asking the stream \
                                 for buffers it maps",
                                ask.backend.label(self.coding.codec),
                                frame.buffer.describe()
                            );
                        }
                        #[cfg(any(test, feature = "fallback-test"))]
                        if let Some(f) = &mut self.forced {
                            f.asked.get_or_insert_with(Instant::now);
                        }
                        (self.ask)(&ask);
                    }
                    return Ok(None);
                }
                Step::Exhausted => {
                    let label = self.coding.codec.label();
                    return Err(tr!("encoder-exhausted", codec = label));
                }
            };
            match self.open(backend, fourcc, frame.size, size, origin) {
                Ok(m) => {
                    let cut = match (self.area, m.cut_on_gpu()) {
                        (None, _) => "",
                        (Some(_), true) => ", the area cut out on the GPU",
                        (Some(_), false) => ", the area cut out on the CPU",
                    };
                    log::info!(
                        "coding {size:?} from {origin:?} with {}{cut}",
                        backend.label(self.coding.codec)
                    );
                    return Ok(Some(m));
                }
                Err(e) => log::warn!("{}: {e}", backend.label(self.coding.codec)),
            }
        }
    }

    fn open(
        &self,
        backend: Backend,
        fourcc: u32,
        frame: (u32, u32),
        size: (u32, u32),
        origin: (u32, u32),
    ) -> Result<Movie, reprisevideo::encode::EncodeError> {
        #[cfg(any(test, feature = "fallback-test"))]
        if self.forced.is_some() && backend.gpu().is_some() {
            return Err(reprisevideo::encode::EncodeError(
                "failing to open on purpose".into(),
            ));
        }
        let coding = &self.coding;
        Movie::open(backend, coding, self.device, fourcc, frame, size, origin)
    }

    /// The part of a `frame_size` frame recorded: its size and top-left in frame pixels.
    fn cut(&self, frame_size: (u32, u32)) -> Result<Cut, String> {
        match self.area {
            None => Ok((frame_size, (0, 0))),
            Some(a) => area_pixels(a, self.logical, frame_size).ok_or_else(|| tr!("area-outside")),
        }
    }

    fn sound(&mut self, source: Source, pcm: &[u8], at: Instant) -> Result<(), String> {
        let (Some(start), true) = (self.start, self.output.is_some()) else {
            return Ok(());
        };
        let Some(sound) = self.sound.as_mut() else {
            return Ok(());
        };
        let played = (pcm.len() / 4) as u64 * 1000 / u64::from(sound::RATE);
        let at_ms = at.duration_since(start).as_millis() as i64 - played as i64;
        let mut packets = Vec::new();
        sound.code(source, pcm, at_ms, &mut packets)?;
        self.write(packets, AUDIO)
    }

    fn write_header(&mut self) -> Result<(), String> {
        if self.output.is_some() {
            return Ok(());
        }
        let movie = self.movie.as_ref().expect("opened before the header");
        let failed = |e: ffmpeg::Error| tr!("write-failed", error = e.to_string());
        let mut output = ffmpeg::format::output_as(self.path, "mp4").map_err(failed)?;
        let mut video = output.add_stream(movie.encoder().codec()).map_err(failed)?;
        let mut parameters = ffmpeg::codec::Parameters::from(movie.encoder());
        if movie.codec() == Codec::H265 {
            // SAFETY: a field of parameters this function owns. MP4's default `hev1` does not
            // play in QuickTime, Safari or iOS; the parameter sets are in the header either way.
            unsafe { (*parameters.as_mut_ptr()).codec_tag = HVC1 };
        }
        video.set_parameters(parameters);
        video.set_time_base(movie::TIME_BASE);
        if let Some(s) = &self.sound {
            let mut audio = output.add_stream(s.encoder().codec()).map_err(failed)?;
            audio.set_parameters(ffmpeg::codec::Parameters::from(s.encoder()));
            audio.set_time_base((1, sound::RATE as i32));
        }
        let mut options = ffmpeg::Dictionary::new();
        // The empty index goes in with the header: the muxer else holds every fragment back until
        // each stream has a packet, and the sound may never come.
        options.set("movflags", "+hybrid_fragmented+empty_moov");
        options.set("frag_duration", FRAGMENT.as_micros().to_string());
        // A whole fragment else waits in memory until 256 KiB are due.
        options.set("flush_packets", "1");
        // Fragments turn it off, and the sound encoder's delay is then not cut from the finished file.
        options.set("use_editlist", "1");
        // SAFETY: a field of an open muxer, in microseconds.
        unsafe { (*output.as_mut_ptr()).max_interleave_delta = SOUND_WAITS.as_micros() as i64 };
        output.write_header_with(options).map_err(failed)?;
        self.header = std::fs::read(self.path).map_err(|e| failed(errno(e)))?;
        self.output = Some(output);
        Ok(())
    }

    fn write(&mut self, packets: Vec<Packet>, stream: usize) -> Result<(), String> {
        let Some(output) = self.output.as_mut().filter(|_| !packets.is_empty()) else {
            return Ok(());
        };
        let from = match stream {
            VIDEO => movie::TIME_BASE.into(),
            _ => ffmpeg::Rational(1, sound::RATE as i32),
        };
        let to = output
            .stream(stream)
            .map(|s| s.time_base())
            .ok_or("no such stream")?;
        for mut p in packets {
            p.set_stream(stream);
            if stream == VIDEO {
                // The muxer else guesses how long a fragment's last picture lasts, and moves the
                // next one when it comes sooner. A picture lasts until the next either way.
                p.set_duration(1);
            }
            p.rescale_ts(from, to);
            // FLAC's last packet is empty and carries the final STREAMINFO for the header, which
            // `Packet::write_interleaved` refuses as invalid data.
            // SAFETY: an open muxer and a packet of one of its streams, whose data it takes.
            let written = unsafe {
                // Sound closes a fragment while the encoder holds a picture, which the muxer else
                // dates from the end of the last one. Not before the first sound is written: AAC's
                // starts under 0, which the flag makes wrap.
                if stream == VIDEO && self.begun == [true; 2] {
                    ffmpeg::ffi::av_opt_set(
                        (*output.as_mut_ptr()).priv_data,
                        c"movflags".as_ptr(),
                        c"+frag_discont".as_ptr(),
                        0,
                    );
                }
                ffmpeg::ffi::av_interleaved_write_frame(
                    output.as_mut_ptr(),
                    ffmpeg::packet::Mut::as_mut_ptr(&mut p),
                )
            };
            if written < 0 {
                let e = ffmpeg::Error::from(written);
                return Err(tr!("write-failed", error = e.to_string()));
            }
            self.begun[stream] = true;
        }
        Ok(())
    }

    /// Stop the captures, code what is due and a frame still held at its slot, hold the last
    /// picture to the pacer's end, drain the encoders and close the file. The file is closed even
    /// when draining fails; the error is closing's.
    fn finish(&mut self) -> Result<(), String> {
        self.listen = None;
        self.captures.clear();
        let Some(start) = self.start else {
            return Ok(());
        };
        let mut drained = self.tick(Instant::now());
        if let Some(frame) = self.held.take()
            && let Some(pts) = self.pacer.flush()
        {
            drained = drained.and(self.code(&frame, pts, Instant::now()));
        }
        let end = self.pacer.end(start.elapsed().as_millis() as i64);
        let mut video = Vec::new();
        drained = drained.and(match self.movie.as_mut() {
            Some(movie) => movie.finish(end, &mut video).map_err(|e| e.to_string()),
            None => Ok(()),
        });
        drained = drained.and(self.write(video, VIDEO));
        let mut audio = Vec::new();
        if let Some(sound) = self.sound.as_mut() {
            drained = drained.and(sound.finish(&mut audio));
        }
        drained = drained.and(self.write(audio, AUDIO));
        if let Some(output) = self.output.as_mut() {
            let _ = writeln!(std::io::stderr(), "{CLOSING}");
            close(output, self.path, &self.header)
                .map_err(|e| tr!("finish-failed", error = e.to_string()))?;
        }
        if let Err(e) = drained {
            log::warn!("finishing the recording: {e}");
        }
        Ok(())
    }
}

/// Write what the muxer still holds and then the index, each synced. A file whose index fails is
/// put back to its fragments.
fn close(
    output: &mut ffmpeg::format::context::Output,
    path: &Path,
    header: &[u8],
) -> Result<(), ffmpeg::Error> {
    // SAFETY: an open muxer; without a packet the first call writes its queue and the second its
    // fragment.
    let flushed = unsafe {
        let muxer = output.as_mut_ptr();
        match ffmpeg::ffi::av_interleaved_write_frame(muxer, std::ptr::null_mut()) {
            0.. => ffmpeg::ffi::av_write_frame(muxer, std::ptr::null_mut()),
            e => e,
        }
    };
    if flushed < 0 {
        return Err(ffmpeg::Error::from(flushed));
    }
    let file = (std::fs::File::options().write(true).open(path)).map_err(errno)?;
    file.sync_data().map_err(errno)?;
    let end = file.metadata().map_err(errno)?.len();
    let closed = (output.write_trailer()).and_then(|()| file.sync_data().map_err(errno));
    if closed.is_err()
        && let Err(e) = unclose(&file, header, end)
    {
        log::warn!("putting the recording back to its fragments: {e}");
    }
    closed
}

/// Put `file` back to its fragments, which run up to `end` after `header`: FFmpeg before 8.1 hides
/// them in the header before it writes the index, so a file whose index failed does not play.
fn unclose(file: &std::fs::File, header: &[u8], end: u64) -> std::io::Result<()> {
    file.set_len(end)?;
    file.write_all_at(header, 0)?;
    file.sync_data()
}

fn errno(e: std::io::Error) -> ffmpeg::Error {
    ffmpeg::Error::Other {
        errno: e.raw_os_error().unwrap_or(libc::EIO),
    }
}

/// `area` of a screen `logical` in size as the pixels of its `frame` size: its size made even
/// and top-left, inside the frame. None when nothing of it is on the screen.
fn area_pixels(area: Area, logical: (i32, i32), frame: (u32, u32)) -> Option<Cut> {
    let scale = match logical.0 {
        w if w > 0 => f64::from(frame.0) / f64::from(w),
        _ => 1.0,
    };
    let px = |v: i32| (f64::from(v) * scale).round() as i64;
    let x0 = px(area.x).clamp(0, i64::from(frame.0));
    let y0 = px(area.y).clamp(0, i64::from(frame.1));
    let x1 = px(area.x + area.width).clamp(0, i64::from(frame.0));
    let y1 = px(area.y + area.height).clamp(0, i64::from(frame.1));
    let (w, h) = ((x1 - x0) as u32 & !1, (y1 - y0) as u32 & !1);
    (w > 0 && h > 0).then_some(((w, h), (x0 as u32, y0 as u32)))
}

/// Whether `backend`, mapping `modifiers`, reads `frame`, which came at `at`.
fn readable(
    forced: Option<&Forced>,
    backend: Backend,
    modifiers: &[u64],
    frame: &Frame,
    at: Instant,
) -> bool {
    #[cfg(any(test, feature = "fallback-test"))]
    if let Some(f) = forced
        && f.buffers
        && f.asked.is_none_or(|asked| at <= asked)
    {
        return backend.gpu().is_some();
    }
    #[cfg(not(any(test, feature = "fallback-test")))]
    let _ = (forced, at);
    reprisevideo::encode::reads_offered(Some(backend), modifiers, frame)
}

/// A hardware encoder failing, for a check where none works: each fails to open, and with
/// `buffers` the frames that came before the stream was asked for others count as buffers only
/// a GPU reads.
#[cfg(any(test, feature = "fallback-test"))]
#[derive(Default)]
struct Forced {
    buffers: bool,
    asked: Option<Instant>,
}

#[cfg(not(any(test, feature = "fallback-test")))]
enum Forced {}

/// `REPRISE_RECORD_FAIL_HARDWARE=1` in a build with the `fallback-test` feature: every hardware
/// encoder fails to open, a Vulkan stand-in first when the probe found none.
#[cfg(feature = "fallback-test")]
mod forced {
    use super::{Backend, Forced};
    use reprisevideo::stream::DRM_FORMAT_MOD_LINEAR;

    /// A tiled modifier the stand-in offers besides LINEAR.
    const Y_TILED: u64 = 0x0100_0000_0000_0002;

    pub fn order(
        mut order: Vec<(Backend, Vec<u64>)>,
    ) -> (Vec<(Backend, Vec<u64>)>, Option<Forced>) {
        if std::env::var_os("REPRISE_RECORD_FAIL_HARDWARE").is_none_or(|v| v != "1") {
            return (order, None);
        }
        log::warn!("every hardware encoder fails to open (REPRISE_RECORD_FAIL_HARDWARE)");
        if order.iter().all(|(b, _)| b.gpu().is_none()) {
            order.insert(0, (Backend::Vulkan, vec![DRM_FORMAT_MOD_LINEAR, Y_TILED]));
        }
        let forced = Forced {
            buffers: true,
            asked: None,
        };
        (order, Some(forced))
    }
}

/// Block SIGINT and SIGTERM in this thread and every thread it starts from now on.
fn block_stop_signals() -> libc::sigset_t {
    // SAFETY: a set built and installed on this thread; the out-params are valid.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
        set
    }
}

/// Waits for the first of `set` on a thread of its own, sets `stopping` and sends a stop.
fn signals(set: libc::sigset_t, tx: mpsc::Sender<Event>, stopping: Arc<AtomicBool>) {
    let spawned = std::thread::Builder::new()
        .name("reprise-record-signals".into())
        .spawn(move || {
            let mut signal = 0;
            // SAFETY: `set` is blocked in every thread; `signal` is a valid out-param.
            if unsafe { libc::sigwait(&set, &mut signal) } == 0 {
                log::info!("stopping on signal {signal}");
            }
            stopping.store(true, Ordering::Relaxed);
            let _ = tx.send(Event::Stop);
        });
    if let Err(e) = spawned {
        log::warn!("no signal thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisevideo::stream::DRM_FORMAT_MOD_LINEAR;

    /// H.264 at the default quality, unpaced, without sound.
    fn h264() -> Making {
        making(&Recording::default(), Some(60), None)
    }

    fn software() -> Vec<(Backend, Vec<u64>)> {
        vec![(Backend::Software, vec![DRM_FORMAT_MOD_LINEAR])]
    }

    fn grey(v: u8) -> Frame {
        Frame::detached(vec![v; 64 * 64 * 4], (64, 64), Vec::new())
    }

    /// Each video packet's pts in ms.
    fn video_ms(path: &Path) -> Vec<i64> {
        let mut input = ffmpeg::format::input(path).unwrap();
        let tb = input.stream(VIDEO).unwrap().time_base();
        (input.packets())
            .map(|p| p.unwrap())
            .filter(|(s, _)| s.index() == VIDEO)
            .map(|(_, p)| p.pts().unwrap() * 1000 * i64::from(tb.0) / i64::from(tb.1))
            .collect()
    }

    /// The types of the file's top-level MP4 boxes in order.
    fn boxes(path: &Path) -> Vec<String> {
        let bytes = std::fs::read(path).unwrap();
        let mut at = 0;
        let mut found = Vec::new();
        while at + 8 <= bytes.len() {
            let size = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            let size = match size {
                0 => bytes.len() - at,
                1 => u64::from_be_bytes(bytes[at + 8..at + 16].try_into().unwrap()) as usize,
                n => n,
            };
            found.push(String::from_utf8_lossy(&bytes[at + 4..at + 8]).into_owned());
            at += size.max(8);
        }
        found
    }

    fn before(boxes: &[String], a: &str, b: &str) -> bool {
        let at = |t: &str| boxes.iter().position(|x| x == t).unwrap();
        at(a) < at(b)
    }

    #[test]
    fn no_encoder_for_the_codec_fails_naming_it() {
        ffmpeg::init().unwrap();
        assert_eq!(
            first_encoder(&[], Codec::H265).unwrap_err(),
            "No H.265 encoder works here."
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let av1 = Recording {
            codec: Codec::Av1,
            ..Recording::default()
        };
        let mut file = File::new(
            &path,
            &node,
            Vec::new(),
            None,
            (64, 64),
            making(&av1, None, None),
        );
        assert_eq!(
            file.frame(grey(0x80), Instant::now()).unwrap_err(),
            "No AV1 encoder could code the screen."
        );
        assert!(!file.started_writing());
    }

    #[test]
    fn the_settings_pick_the_rate_hint_the_cap_and_the_fixed_rate() {
        let at = |rate, frame_rate| Recording {
            rate,
            frame_rate,
            ..Recording::default()
        };
        let aac = Sound::open(AudioCodec::Aac, 160, true, 5).unwrap();
        let m = making(&at(RateMode::Quality, 0), Some(144), Some(aac));
        assert_eq!(m.coding.rate_hint, 144);
        assert_eq!(m.stream_rate, 360, "every frame the screen makes");
        assert_eq!(
            m.pacer,
            Pacer::new(144, false),
            "the refresh paces the screen rate"
        );
        assert_eq!(m.coding.rate, RateControl::Quality(55));
        assert!(m.sound.is_some());
        let m = making(&at(RateMode::Average, 30), None, None);
        assert_eq!(
            (m.coding.rate, m.coding.rate_hint),
            (RateControl::Average(8000), 30)
        );
        assert_eq!(m.pacer, Pacer::new(30, false));
        assert_eq!(m.stream_rate, 33);
        assert!(m.sound.is_none());
        let m = making(&at(RateMode::Average, 0), None, None);
        assert_eq!(m.stream_rate, 360, "an unknown refresh caps nothing");
        let m = making(&at(RateMode::Constant, 0), None, None);
        assert_eq!(
            (m.coding.rate, m.coding.rate_hint),
            (RateControl::Constant(8000), 60)
        );
        assert_eq!(
            m.pacer,
            Pacer::new(60, true),
            "at the screen's rate when none is set"
        );
        assert_eq!(m.stream_rate, 66);
        let m = making(&at(RateMode::Constant, 0), Some(144), None);
        assert_eq!(m.coding.rate_hint, 60, "a 144 Hz screen");
        assert_eq!(m.pacer, Pacer::new(60, true));
        assert_eq!(m.stream_rate, 66);
        let m = making(&at(RateMode::Constant, 0), Some(50), None);
        assert_eq!(m.coding.rate_hint, 50);
        assert_eq!(m.stream_rate, 55);
        let m = making(&at(RateMode::Constant, 144), Some(144), None);
        assert_eq!(m.pacer, Pacer::new(144, true), "a cap set");
        assert_eq!(m.stream_rate, 159);
    }

    /// Slots of a fixed 30 Hz grid that repeat a picture over a minute of a moving screen at 60 Hz,
    /// with the portal asking `rate` frames a second, each ask 0.1 ms late.
    fn repeated_slots(rate: u32) -> usize {
        let vblank = 1000.0 / 60.0;
        let mut arrivals = Vec::new();
        let mut ask = 0.0f64;
        while ask < 60_000.0 {
            arrivals.push(((ask / vblank).ceil() * vblank).round() as i64);
            ask += 1000.0 / f64::from(rate) + 0.1;
        }
        let mut pacer = Pacer::new(30, true);
        let (mut want, mut repeats) = (Want::Nothing, 0);
        for at in arrivals {
            while let Some(wake) = pacer.wake(want).filter(|w| *w < at) {
                if pacer.tick(wake, want).is_some() {
                    repeats += usize::from(want == Want::Nothing);
                    want = Want::Nothing;
                }
            }
            want = match pacer.frame(at) {
                Pace::Hold => Want::Held,
                Pace::Code(_) => Want::Nothing,
            };
        }
        repeats
    }

    #[test]
    fn a_stream_asked_above_the_grid_fills_every_slot() {
        assert!(
            repeated_slots(30) > 0,
            "frames asked at the grid's rate fall behind it"
        );
        assert_eq!(repeated_slots(30 + stream_margin(30)), 0);
    }

    #[test]
    fn no_encoder_for_the_audio_codec_fails_naming_it() {
        let opus = Recording {
            audio_codec: AudioCodec::Opus,
            audio_bitrate: 96,
            ..Recording::default()
        };
        let mut asked = None;
        let failed = open_sound(&opus, |codec, kbit, _, _| {
            asked = Some((codec, kbit));
            Err("Opus: FFmpeg has no libopus".into())
        });
        assert_eq!(failed.err().unwrap(), "No Opus encoder works here.");
        assert_eq!(asked, Some((AudioCodec::Opus, 96)));
        assert!(open_sound(&Recording::default(), Sound::open).is_ok());
    }

    #[test]
    fn a_still_screen_in_constant_mode_runs_at_the_fixed_rate() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let constant = Recording {
            rate: RateMode::Constant,
            bitrate: 2000,
            frame_rate: 10,
            ..Recording::default()
        };
        let making = making(&constant, None, None);
        assert_eq!(making.coding.rate, RateControl::Constant(2000));
        let order = software();
        let mut file = File::new(&path, &node, order, None, (64, 64), making);
        let t0 = Instant::now();
        file.frame(grey(0x80), t0).unwrap();
        for i in 1..=10 {
            file.tick(t0 + Duration::from_millis(100 * i)).unwrap();
        }
        file.finish().unwrap();
        let ms = video_ms(&path);
        assert_eq!(ms, (0..=10).map(|i| i * 100).collect::<Vec<_>>());
    }

    #[test]
    fn a_frame_rate_cap_codes_the_last_change_of_a_burst_at_the_next_slot() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let capped = Recording {
            frame_rate: 10,
            ..Recording::default()
        };
        let mut file = File::new(
            &path,
            &node,
            software(),
            None,
            (64, 64),
            making(&capped, None, None),
        );
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        for (ms, v) in [(0, 0x20), (30, 0x40), (60, 0x60)] {
            file.frame(grey(v), at(ms)).unwrap();
        }
        assert_eq!(file.wake(), Some(at(100)));
        file.tick(at(100)).unwrap();
        file.frame(grey(0x80), at(400)).unwrap();
        file.frame(grey(0xa0), at(430)).unwrap();
        file.finish().unwrap();
        assert_eq!(
            video_ms(&path),
            [0, 100, 400, 500, 600],
            "the change held at the stop takes the next slot, and the end is a step later"
        );
        let input = ffmpeg::format::input(&path).unwrap();
        let video = input.stream(VIDEO).unwrap();
        let tb = video.time_base();
        let lasts = video.duration() * 1000 * i64::from(tb.0) / i64::from(tb.1);
        assert!(
            (600..=700).contains(&lasts),
            "the last picture is shown to the end: {lasts} ms"
        );
    }

    #[test]
    fn an_h265_recording_is_tagged_hvc1() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let h265 = Recording {
            codec: Codec::H265,
            ..Recording::default()
        };
        let mut file = File::new(
            &path,
            &node,
            software(),
            None,
            (64, 64),
            making(&h265, None, None),
        );
        let t0 = Instant::now();
        file.frame(grey(0x20), t0).unwrap();
        file.frame(grey(0xe0), t0 + Duration::from_millis(40))
            .unwrap();
        file.finish().unwrap();
        let input = ffmpeg::format::input(&path).unwrap();
        let video = input.streams().best(ffmpeg::media::Type::Video).unwrap();
        // SAFETY: plain fields of the stream's parameters.
        let (id, tag) = unsafe {
            let p = video.parameters().as_ptr();
            ((*p).codec_id, (*p).codec_tag)
        };
        assert_eq!(id, ffmpeg::ffi::AVCodecID::HEVC);
        assert_eq!(tag, u32::from_le_bytes(*b"hvc1"));
    }

    #[test]
    fn the_probe_lists_each_choice_once_a_codec_in_the_backends_order() {
        let working = [
            (Codec::H265, Backend::Software),
            (Codec::H264, Backend::Vaapi { low_power: false }),
            (Codec::H264, Backend::Vaapi { low_power: true }),
            (Codec::H264, Backend::Software),
        ];
        let p = probed(&working, |a| a != AudioCodec::Opus);
        assert_eq!(
            p.to_text(),
            "video h264 vaapi\nvideo h264 software\nvideo h265 software\naudio aac\naudio flac\n"
        );
    }

    #[test]
    fn the_handed_file_plays_for_as_long_as_it_recorded_and_a_name_swapped_in_is_not_followed() {
        use std::os::fd::AsRawFd;
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let (name, kept, victim) = (
            dir.path().join("a.mp4"),
            dir.path().join("b.mp4"),
            dir.path().join("victim"),
        );
        std::fs::write(&victim, "keep").unwrap();
        let handed = std::fs::File::create_new(&name).unwrap();
        std::fs::rename(&name, &kept).unwrap();
        std::os::unix::fs::symlink(&victim, &name).unwrap();
        let path = movie_url(handed.as_raw_fd()).unwrap();
        let node = PathBuf::from(probe::RENDER_NODE);
        let area = Some(Area {
            x: 8,
            y: 4,
            width: 32,
            height: 24,
        });
        let x264 = vec![(Backend::Software, vec![DRM_FORMAT_MOD_LINEAR])];
        let mut file = File::new(&path, &node, x264, area, (64, 48), h264());
        let t0 = Instant::now();
        for (i, grey) in [0x20u8, 0x80, 0xe0].into_iter().enumerate() {
            let frame = Frame::detached(vec![grey; 64 * 48 * 4], (64, 48), Vec::new());
            file.frame(frame, t0 + Duration::from_millis(400 * i as u64))
                .unwrap();
        }
        file.finish().unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep");
        let input = ffmpeg::format::input(&kept).unwrap();
        let video = input.streams().best(ffmpeg::media::Type::Video).unwrap();
        let params = video.parameters();
        // SAFETY: plain fields of the stream's parameters.
        let size = unsafe { ((*params.as_ptr()).width, (*params.as_ptr()).height) };
        assert_eq!(size, (32, 24), "the area");
        assert_eq!(input.streams().count(), 1, "no sound asked for");
        let seconds = input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE);
        assert!((0.8..1.5).contains(&seconds), "{seconds} s");
        let boxes = boxes(&kept);
        assert_eq!(boxes[0], "ftyp");
        assert!(
            before(&boxes, "mdat", "moov"),
            "a plain file, its index last: {boxes:?}"
        );
    }

    #[test]
    fn a_recording_is_saved_ends_early_stops_or_fails_by_what_was_written_and_closed() {
        fn e<T>(m: &str) -> Result<T, String> {
            Err(m.to_string())
        }
        let fails = |m: &str| Err::<Outcome, _>(m.to_string());
        let (stop, ended) = (|| Ok(End::Stopped), || Ok(End::StreamEnded));
        let changed = "The screen changed size or format.";
        let full = "Cannot finish the recording: No space left on device";
        let none = "No picture of the screen came.";
        assert_eq!(
            outcome(true, true, stop(), (None, None), Ok(())),
            Ok(Outcome::Saved)
        );
        let unplugged = "The screen was disconnected or its picture ended.";
        assert_eq!(
            outcome(true, true, ended(), (None, None), Ok(())),
            Ok(Outcome::EndedEarly(unplugged.into()))
        );
        let gone = "PipeWire ended the capture.";
        assert_eq!(
            outcome(true, true, stop(), (Some(gone.into()), None), Ok(())),
            Ok(Outcome::SoundStopped(gone.into()))
        );
        let mic = "No microphone was found.";
        assert_eq!(
            outcome(true, true, stop(), (None, Some(mic.into())), Ok(())),
            Ok(Outcome::MicrophoneStopped(mic.into()))
        );
        assert_eq!(
            outcome(
                true,
                true,
                stop(),
                (Some(gone.into()), Some(mic.into())),
                Ok(())
            ),
            Ok(Outcome::SoundStopped(gone.into())),
            "what plays outranks the microphone"
        );
        assert_eq!(
            outcome(true, true, e(changed), (None, Some(mic.into())), Ok(())),
            Ok(Outcome::EndedEarly(changed.into()))
        );
        assert_eq!(
            outcome(true, true, stop(), (Some(gone.into()), None), e(full)),
            Ok(Outcome::EndedEarly(full.into()))
        );
        assert_eq!(
            outcome(true, true, e(changed), (None, None), Ok(())),
            Ok(Outcome::EndedEarly(changed.into()))
        );
        assert_eq!(
            outcome(true, true, stop(), (None, None), e(full)),
            Ok(Outcome::EndedEarly(full.into())),
            "no index, but its fragments play"
        );
        assert_eq!(
            outcome(true, true, e(changed), (None, None), e(full)),
            Ok(Outcome::EndedEarly(full.into()))
        );
        let refused = "No AV1 encoder could code the screen.";
        assert_eq!(
            outcome(true, false, e(refused), (None, None), Ok(())),
            fails(refused)
        );
        assert_eq!(
            outcome(true, false, ended(), (None, None), Ok(())),
            fails(none)
        );
        assert_eq!(
            outcome(false, false, e("every source ended"), (None, None), Ok(())),
            fails(none)
        );
        assert_eq!(
            outcome(false, false, ended(), (None, None), Ok(())),
            fails(none)
        );
        assert_eq!(
            outcome(false, false, stop(), (None, None), Ok(())),
            Ok(Outcome::Stopped),
            "stopped before the first frame"
        );
        assert_eq!(
            outcome(true, false, stop(), (None, None), Ok(())),
            Ok(Outcome::Stopped)
        );
    }

    #[test]
    fn a_frame_the_encoder_cannot_read_is_dropped_until_they_last_two_seconds() {
        use reprisevideo::stream::{Plane, XRGB8888};
        const Y_TILED: u64 = 0x0100_0000_0000_0002;
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        let tiled = || {
            let fd = std::fs::File::open("/dev/null").unwrap();
            let buffer = FrameBuffer::Dmabuf {
                objects: vec![Arc::new(fd.into())],
                fourcc: XRGB8888,
                modifier: Y_TILED,
                planes: vec![Plane {
                    object: 0,
                    offset: 0,
                    stride: 256,
                }],
            };
            Frame::unleased(buffer, (64, 64))
        };
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        file.frame(grey(0x20), at(0)).unwrap();
        file.frame(tiled(), at(100)).unwrap();
        file.frame(grey(0x80), at(200)).unwrap();
        file.frame(tiled(), at(300)).unwrap();
        file.frame(tiled(), at(1300)).unwrap();
        let ended = file.frame(tiled(), at(2300)).unwrap_err();
        assert!(ended.contains("cannot be read by the CPU"), "{ended}");
        file.finish().unwrap();
        assert_eq!(video_ms(&path)[..2], [0, 200], "the readable frames go on");
    }

    #[test]
    fn the_screen_rate_codes_at_most_one_picture_a_refresh() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        for (v, ms) in [(0x10, 0), (0x20, 20), (0x30, 22)] {
            file.frame(grey(v), at(ms)).unwrap();
        }
        file.tick(at(33)).unwrap();
        file.frame(grey(0x40), at(40)).unwrap();
        file.finish().unwrap();
        assert_eq!(
            video_ms(&path),
            [0, 17, 33, 50, 67],
            "one picture in each 60 Hz slot, a change inside a coded slot at the next"
        );
    }

    #[test]
    fn a_flac_recording_ends_with_the_streaminfo_of_all_its_sound() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let flac = Recording {
            audio_codec: AudioCodec::Flac,
            ..Recording::default()
        };
        let sound = Sound::open(AudioCodec::Flac, 160, true, 5).unwrap();
        let making = making(&flac, Some(60), Some(sound));
        let mut file = File::new(&path, &node, software(), None, (64, 64), making);
        let t0 = Instant::now();
        file.frame(grey(0x10), t0).unwrap();
        for i in 1..=5 {
            let tone = (0..960)
                .flat_map(|n| [(n * i) as u8; 4])
                .collect::<Vec<_>>();
            file.sound(
                Source::Played,
                &tone,
                t0 + Duration::from_millis(20 * i as u64),
            )
            .unwrap();
        }
        file.finish().unwrap();
        let input = ffmpeg::format::input(&path).unwrap();
        let audio = input.stream(AUDIO).unwrap();
        // SAFETY: plain fields of the stream's parameters, the extradata `extradata_size` long.
        let info = unsafe {
            let p = audio.parameters().as_ptr();
            std::slice::from_raw_parts((*p).extradata, (*p).extradata_size as usize).to_vec()
        };
        assert_eq!(info.len(), 34, "a FLAC STREAMINFO");
        let total = u64::from_be_bytes(info[10..18].try_into().unwrap()) & ((1 << 36) - 1);
        assert_eq!(total, 5 * 960, "the header counts every sample");
        assert_ne!(info[18..], [0; 16], "the header carries the sound's MD5");
    }

    #[test]
    fn a_backlog_of_frames_codes_only_the_newest_and_all_the_sound_between() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let flac = Recording {
            audio_codec: AudioCodec::Flac,
            ..Recording::default()
        };
        let sound = Sound::open(AudioCodec::Flac, 160, true, 5).unwrap();
        let making = making(&flac, Some(60), Some(sound));
        let mut file = File::new(&path, &node, software(), None, (64, 64), making);
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        file.frame(grey(0x10), at(0)).unwrap();
        let chunk = || vec![0x11; 960 * 4];
        let (tx, events) = mpsc::channel();
        for event in [
            Event::Frame(grey(0x20), at(100)),
            Event::Sound(Source::Played, chunk(), at(120)),
            Event::Frame(grey(0x40), at(140)),
            Event::Sound(Source::Played, chunk(), at(140)),
            Event::Frame(grey(0x60), at(160)),
            Event::Stop,
        ] {
            assert!(tx.send(event).is_ok());
        }
        file.run(&events).unwrap();
        file.finish().unwrap();
        let ms = video_ms(&path);
        assert_eq!((ms.len(), &ms[..2]), (3, &[0, 150][..]), "{ms:?}");
        let mut input = ffmpeg::format::input(&path).unwrap();
        let sound: i64 = (input.packets())
            .map(|p| p.unwrap())
            .filter(|(s, _)| s.index() == AUDIO)
            .map(|(_, p)| p.duration())
            .sum();
        assert_eq!(sound, 4_800 + 2 * 960, "the silence before both chunks");
    }

    #[test]
    fn each_capture_end_is_worded_and_what_plays_keeps_pipewires_own_error() {
        use Source::{Microphone, Played};
        let raw = || {
            Err(Ended::Failed(
                "error alloc buffers: Invalid argument".into(),
            ))
        };
        let stopped =
            "The microphone stopped working; the rest of the recording has only what played.";
        for (source, end, line) in [
            (Played, Err(Ended::SinkLost), "The sound output went away."),
            (Played, Err(Ended::NoSink), "No sound output was found."),
            (Played, raw(), "error alloc buffers: Invalid argument"),
            (Played, Ok(()), "PipeWire ended the capture."),
            (
                Microphone,
                Err(Ended::NoMicrophone),
                "No microphone was found.",
            ),
            (
                Microphone,
                Err(Ended::MicrophoneLost),
                "The microphone was disconnected; the rest of the recording has only what played.",
            ),
            (Microphone, raw(), stopped),
            (Microphone, Ok(()), stopped),
        ] {
            assert_eq!(capture_why(source, end.clone()), line, "{source:?} {end:?}");
        }
    }

    #[test]
    fn the_first_reason_the_sound_stopped_is_kept_and_the_recording_runs_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        let (tx, events) = mpsc::channel();
        for event in [
            Event::SoundStopped("The sink went away.".into()),
            Event::SoundStopped("PipeWire ended the capture.".into()),
            Event::Stop,
        ] {
            assert!(tx.send(event).is_ok());
        }
        assert_eq!(file.run(&events), Ok(End::Stopped));
        assert_eq!(file.sound_stopped.as_deref(), Some("The sink went away."));
    }

    #[test]
    fn a_microphone_that_stops_leaves_the_recording_and_its_sound_running() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        let mic = capture_until_stopped(|| {});
        file.captures.push((Source::Microphone, mic));
        let (tx, events) = mpsc::channel();
        for event in [
            Event::MicrophoneStopped("The source went away.".into()),
            Event::Stop,
        ] {
            assert!(tx.send(event).is_ok());
        }
        assert_eq!(file.run(&events), Ok(End::Stopped));
        assert_eq!(
            file.microphone_stopped.as_deref(),
            Some("The source went away.")
        );
        assert_eq!(file.sound_stopped, None, "no sound stopped notice");
    }

    /// A capture whose thread runs a PipeWire loop until it is stopped, then calls `on_stop`.
    fn capture_until_stopped(on_stop: impl FnOnce() + Send + 'static) -> Capture {
        Capture::spawn("test-capture", move |stopped| {
            pipewire::init();
            let main_loop = pipewire::main_loop::MainLoopRc::new(None).unwrap();
            let weak = main_loop.downgrade();
            let _stop = stopped.attach(main_loop.loop_(), move |()| {
                if let Some(l) = weak.upgrade() {
                    l.quit();
                }
            });
            main_loop.run();
            on_stop();
        })
        .unwrap()
    }

    #[test]
    fn every_capture_stops_before_the_file_is_finished() {
        ffmpeg::init().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        file.frame(grey(0x10), Instant::now()).unwrap();
        let (tx, stopped) = mpsc::channel();
        for source in [Source::Played, Source::Microphone] {
            let (tx, path) = (tx.clone(), path.clone());
            let capture = capture_until_stopped(move || {
                let _ = tx.send((source, boxes(&path).iter().any(|b| b == "mdat")));
            });
            file.captures.push((source, capture));
        }
        file.finish().unwrap();
        let got: Vec<_> = stopped.try_iter().collect();
        assert_eq!(
            got,
            [(Source::Played, false), (Source::Microphone, false)],
            "both stopped before the picture was written"
        );
        assert!(boxes(&path).iter().any(|b| b == "mdat"));
    }

    #[test]
    fn what_plays_stopping_stops_the_microphone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        let (tx, stopped) = mpsc::channel();
        file.captures.push((
            Source::Microphone,
            capture_until_stopped(move || {
                let _ = tx.send(());
            }),
        ));
        let (tx, events) = mpsc::channel();
        for event in [
            Event::SoundStopped("The sink went away.".into()),
            Event::MicrophoneStopped("PipeWire ended the capture.".into()),
            Event::Stop,
        ] {
            assert!(tx.send(event).is_ok());
        }
        assert_eq!(file.run(&events), Ok(End::Stopped));
        assert_eq!(
            stopped.try_recv(),
            Ok(()),
            "stopped before the file finishes"
        );
        assert!(file.captures.is_empty());
        assert_eq!(file.microphone_stopped, None, "a stop the recorder made");
    }

    #[test]
    fn the_microphone_opens_on_the_first_coded_frame_unless_the_recording_is_ending() {
        ffmpeg::init().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let frame = || Event::Frame(grey(0x10), Instant::now());
        let gone = || Err("every source ended".to_string());
        for (events, stopping, ends, opens) in [
            (vec![Event::Stop], false, Ok(End::Stopped), false),
            (vec![frame(), Event::Stop], false, Ok(End::Stopped), false),
            (
                vec![frame(), Event::Ended],
                false,
                Ok(End::StreamEnded),
                false,
            ),
            (vec![frame()], true, gone(), false),
            (vec![frame()], false, gone(), true),
        ] {
            let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
            file.stopping.store(stopping, Ordering::Relaxed);
            let (opened, opens_seen) = mpsc::channel();
            file.listen = Some(Box::new(move || {
                let _ = opened.send(());
                Ok(capture_until_stopped(|| {}))
            }));
            let (tx, rx) = mpsc::channel();
            for event in events {
                assert!(tx.send(event).is_ok());
            }
            drop(tx);
            assert_eq!(file.run(&rx), ends);
            assert_eq!(opens_seen.try_iter().count(), usize::from(opens));
            assert_eq!(file.hears(Source::Microphone), opens);
        }
    }

    #[test]
    fn a_microphone_that_cannot_open_says_so_in_plain_words() {
        ffmpeg::init().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        file.listen = Some(Box::new(|| {
            Err("Resource temporarily unavailable (os error 11)".into())
        }));
        let (tx, rx) = mpsc::channel();
        assert!(tx.send(Event::Frame(grey(0x10), Instant::now())).is_ok());
        drop(tx);
        let _ = file.run(&rx);
        assert_eq!(file.microphone_stopped, Some(tr!("microphone-stopped")));
    }

    /// The times in ms of the pictures and of the sound besides silence that decode from the file,
    /// each list in order.
    fn played(path: &Path) -> (Vec<i64>, Vec<i64>) {
        let mut input = ffmpeg::format::input(path).unwrap();
        let mut decoders: Vec<_> = (input.streams())
            .map(|s| {
                let codec = ffmpeg::decoder::find(s.parameters().id()).unwrap();
                let mut ctx = ffmpeg::codec::Context::new_with_codec(codec);
                ctx.set_parameters(s.parameters()).unwrap();
                (ctx.decoder().open().unwrap(), s.time_base(), Vec::new())
            })
            .collect();
        // SAFETY: an empty frame that `receive_frame` fills.
        let mut frame = unsafe { ffmpeg::Frame::empty() };
        let mut take = |(decoder, tb, ms): &mut (ffmpeg::decoder::Opened, ffmpeg::Rational, _)| {
            let ms: &mut Vec<i64> = ms;
            while decoder.receive_frame(&mut frame).is_ok() {
                // SAFETY: a decoded frame's first plane is `linesize` bytes at least.
                let silent = unsafe {
                    let f = &*frame.as_ptr();
                    let line = std::slice::from_raw_parts(f.data[0], f.linesize[0] as usize);
                    f.nb_samples > 0 && line.iter().all(|&b| b == 0)
                };
                if silent {
                    continue;
                }
                ms.push(frame.pts().unwrap() * 1000 * i64::from(tb.0) / i64::from(tb.1));
            }
        };
        for (stream, packet) in input.packets().map_while(Result::ok) {
            let d = &mut decoders[stream.index()];
            // The last one is cut off where the file could not grow.
            if d.0.send_packet(&packet).is_err() {
                break;
            }
            take(d);
        }
        for d in &mut decoders {
            d.0.send_eof().unwrap();
            take(d);
        }
        let mut lists = decoders.into_iter().map(|d| d.2);
        (lists.next().unwrap(), lists.next().unwrap_or_default())
    }

    /// What [`step`] records, in ms.
    const STEP: usize = 50;

    /// Record the [`STEP`] from `ms` on: a picture, and with `heard` its sound.
    fn step(file: &mut File, t0: Instant, ms: u64, heard: bool) -> Result<(), String> {
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut seed = ms as u32 + 1;
        let noise = std::iter::repeat_with(|| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        });
        let picture = noise.take(64 * 64 * 4).collect();
        file.frame(Frame::detached(picture, (64, 64), Vec::new()), at(ms))?;
        match heard {
            true => hear(file, t0, ms),
            false => Ok(()),
        }
    }

    /// Record the sound of the [`STEP`] from `ms` on.
    fn hear(file: &mut File, t0: Instant, ms: u64) -> Result<(), String> {
        let pcm: Vec<u8> = (0..sound::RATE as usize * STEP / 1000)
            .flat_map(|n| [n as u8; 4])
            .collect();
        let end = t0 + Duration::from_millis(ms + STEP as u64);
        file.sound(Source::Played, &pcm, end)
    }

    /// Gives an encoder more than 3 s behind the picture of `ms` the time a real recording has
    /// until the next one: SVT-AV1 codes on threads of its own, which a busy machine holds up.
    fn keep_up(file: &File, ms: u64) {
        let behind = |m: &Movie| !m.gave(-3_000);
        if ms >= 3_000 && file.movie.as_ref().is_some_and(behind) {
            std::thread::sleep(Duration::from_millis(STEP as u64));
        }
    }

    fn with_sound(codec: Codec, audio_codec: AudioCodec) -> Making {
        let settings = Recording {
            codec,
            audio_codec,
            ..Recording::default()
        };
        let sound = Sound::open(audio_codec, 160, true, 5).unwrap();
        making(&settings, Some(60), Some(sound))
    }

    #[test]
    fn a_recorder_killed_while_it_records_leaves_a_file_that_plays_up_to_its_last_seconds() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let node = PathBuf::from(probe::RENDER_NODE);
        for (codec, audio) in [
            (Codec::H264, AudioCodec::Aac),
            (Codec::H265, AudioCodec::Opus),
            (Codec::Av1, AudioCodec::Flac),
        ] {
            let what = format!("{} with {}", codec.label(), audio.label());
            let path = dir.path().join("a.mp4");
            let making = with_sound(codec, audio);
            let mut file = File::new(&path, &node, software(), None, (64, 64), making);
            let t0 = Instant::now();
            for ms in (0..12_000).step_by(STEP) {
                step(&mut file, t0, ms, true).unwrap();
                keep_up(&file, ms);
            }
            let cut = dir.path().join("cut.mp4");
            std::fs::copy(&path, &cut).unwrap();
            let (pictures, sound) = played(&cut);
            let whole: Vec<i64> = (0..pictures.len() as i64)
                .map(|i| i * STEP as i64)
                .collect();
            assert_eq!(pictures, whole, "{what}: no picture is missing between");
            assert!(pictures.last() >= Some(&6_500), "{what}: {pictures:?}");
            assert!(sound.last() >= Some(&6_500), "{what}: {sound:?}");

            file.finish().unwrap();
            let boxes = boxes(&path);
            assert_eq!(boxes[0], "ftyp", "{what}");
            assert_eq!(boxes[boxes.len() - 2..], ["mdat", "moov"], "{what}");
            assert!(!boxes.iter().any(|b| b == "moof"), "{what}: {boxes:?}");
            let (pictures, sound) = played(&path);
            let whole: Vec<i64> = (0..240).map(|i| i * STEP as i64).collect();
            assert_eq!(pictures[..240], whole, "{what}");
            assert!(sound.last() >= Some(&11_900), "{what}: {sound:?}");
        }
    }

    #[test]
    fn pictures_reach_the_file_while_the_sound_asked_for_never_comes() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let making = with_sound(Codec::H264, AudioCodec::Aac);
        let mut file = File::new(&path, &node, software(), None, (64, 64), making);
        let t0 = Instant::now();
        for ms in (0..30_000).step_by(STEP) {
            step(&mut file, t0, ms, false).unwrap();
        }
        let cut = dir.path().join("cut.mp4");
        std::fs::copy(&path, &cut).unwrap();
        let (pictures, _) = played(&cut);
        assert!(pictures.last() >= Some(&17_000), "{pictures:?}");
    }

    /// Nothing changes on the screen from `from` to `to` ms: the pacer's slots come, and with
    /// `heard` the sound.
    fn still(file: &mut File, t0: Instant, (from, to): (u64, u64), heard: bool) {
        for ms in (from..to).step_by(STEP) {
            let end = t0 + Duration::from_millis(ms + STEP as u64);
            while let Some(due) = file.wake().filter(|due| *due < end) {
                file.tick(due).unwrap();
            }
            if heard {
                hear(file, t0, ms).unwrap();
            }
        }
    }

    #[test]
    fn a_screen_still_from_the_start_is_in_a_file_cut_off_with_its_sound() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let (path, cut) = (dir.path().join("a.mp4"), dir.path().join("cut.mp4"));
        let node = PathBuf::from(probe::RENDER_NODE);
        // From `soon` ms on the picture is in the file, 2.5 s later while the sound asked for never
        // comes. SVT-AV1 codes on threads of its own, which the test's clock outruns.
        for (codec, audio, soon) in [
            (Codec::H264, AudioCodec::Aac, 5_000),
            (Codec::H265, AudioCodec::Opus, 5_000),
            (Codec::Av1, AudioCodec::Flac, 20_000),
        ] {
            for (asked, heard) in [(true, true), (true, false), (false, false)] {
                let what = format!("{}, sound asked for {asked}, heard {heard}", codec.label());
                let soon = soon + 2_500 * u64::from(asked && !heard);
                let making = match asked {
                    true => with_sound(codec, audio),
                    false => Making {
                        sound: None,
                        ..with_sound(codec, audio)
                    },
                };
                let mut file = File::new(&path, &node, software(), None, (64, 64), making);
                let t0 = Instant::now();
                file.frame(grey(0x80), t0).unwrap();
                let mut from = 0;
                for to in [soon, 25_000] {
                    still(&mut file, t0, (from, to), heard);
                    from = to;
                    std::fs::copy(&path, &cut).unwrap();
                    let (pictures, sound) = played(&cut);
                    assert_eq!(pictures.first(), Some(&0), "{what} at {to} ms");
                    let kept = to as i64 - 5_000;
                    assert!(!heard || sound.last() >= Some(&kept), "{what}: {sound:?}");
                }
                assert_eq!(file.wake(), None, "{what}: the file has it, so repeats end");
                file.finish().unwrap();
                let (pictures, sound) = played(&path);
                assert_eq!(pictures.first(), Some(&0), "{what}");
                assert!(!heard || sound.last() >= Some(&24_900), "{what}: {sound:?}");
            }
        }
    }

    #[test]
    fn a_screen_that_goes_still_keeps_every_change_at_its_time_and_the_sound_goes_on() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let (path, cut) = (dir.path().join("a.mp4"), dir.path().join("cut.mp4"));
        let node = PathBuf::from(probe::RENDER_NODE);
        for heard in [true, false] {
            let making = match heard {
                true => with_sound(Codec::H264, AudioCodec::Aac),
                false => h264(),
            };
            let mut file = File::new(&path, &node, software(), None, (64, 64), making);
            let t0 = Instant::now();
            for ms in (0..6_000).step_by(STEP) {
                step(&mut file, t0, ms, heard).unwrap();
            }
            still(&mut file, t0, (6_000, 7_000), heard);
            let due = file.wake().expect("the last change is still repeated");
            file.tick(due).unwrap();
            let repeat = (due - t0).as_millis() as u64;
            step(&mut file, t0, repeat + 1, false).unwrap();
            still(&mut file, t0, (7_000, 20_000), heard);
            assert_eq!(file.wake(), None, "the repeats are over");
            step(&mut file, t0, 20_000, false).unwrap();
            still(&mut file, t0, (20_000, 30_000), heard);
            std::fs::copy(&path, &cut).unwrap();
            file.finish().unwrap();
            let moves: Vec<i64> = (0..120).map(|i| i * STEP as i64).collect();
            for (file, end) in [(&cut, 25_000), (&path, 29_900)] {
                let (pictures, sound) = played(file);
                assert_eq!(pictures[..120], moves, "sound {heard}");
                assert!(pictures.windows(2).all(|w| w[0] < w[1]), "{pictures:?}");
                for slot in [repeat as i64 + 16, 19_983] {
                    let mut slots = slot..=slot + 17;
                    assert!(slots.any(|ms| pictures.contains(&ms)), "{pictures:?}");
                }
                assert!(!heard || sound.last() >= Some(&end), "{sound:?}");
            }
        }
    }

    #[test]
    fn pictures_keep_their_times_while_the_screen_stalls_and_the_sound_pauses() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        for (end, stalls, pauses) in [
            (
                8_100,
                vec![4_700..5_700, 6_700..8_100],
                vec![2_050..5_900, 6_050..6_650],
            ),
            (
                12_900,
                vec![4_500..6_150, 7_050..8_800, 10_000..10_750, 11_750..12_900],
                std::iter::once(8_850..11_650).collect(),
            ),
        ] {
            let making = with_sound(Codec::H264, AudioCodec::Aac);
            let mut file = File::new(&path, &node, software(), None, (64, 64), making);
            let t0 = Instant::now();
            let mut given = Vec::new();
            for ms in (0..end).step_by(STEP) {
                if !stalls.iter().any(|s| s.contains(&ms)) {
                    step(&mut file, t0, ms, false).unwrap();
                    given.push(ms as i64);
                }
                if !pauses.iter().any(|p| p.contains(&ms)) {
                    hear(&mut file, t0, ms).unwrap();
                }
            }
            file.finish().unwrap();
            assert_eq!(video_ms(&path)[..given.len()], given);
        }
    }

    #[test]
    fn a_stop_that_waits_goes_before_a_slot_long_due() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let mut file = File::new(&path, &node, software(), None, (64, 64), h264());
        let t0 = Instant::now();
        file.frame(grey(0x80), t0).unwrap();
        let coded = file.pacer.clone();
        std::thread::sleep(Duration::from_millis(200));
        assert!(file.wake().is_some_and(|due| due < Instant::now()));
        let (tx, events) = mpsc::channel();
        tx.send(Event::Stop).unwrap();
        assert_eq!(file.run(&events), Ok(End::Stopped));
        assert_eq!(file.pacer, coded);
    }

    #[test]
    fn a_picture_the_encoder_held_past_a_fragment_of_sound_keeps_its_time() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let making = with_sound(Codec::H264, AudioCodec::Aac);
        let mut file = File::new(&path, &node, software(), None, (64, 64), making);
        let t0 = Instant::now();
        let given: Vec<i64> = (0..40).map(|i| i * 3_000).collect();
        for &ms in &given {
            step(&mut file, t0, ms as u64, false).unwrap();
            for at in (ms as u64..).step_by(STEP).take(3_000 / STEP) {
                hear(&mut file, t0, at).unwrap();
            }
        }
        let cut = dir.path().join("cut.mp4");
        std::fs::copy(&path, &cut).unwrap();
        let (pictures, _) = played(&cut);
        assert!(pictures.len() > 10, "{pictures:?}");
        assert_eq!(pictures, given[..pictures.len()], "cut off");
        file.finish().unwrap();
        assert_eq!(played(&path).0[..given.len()], given, "finished");
    }

    #[test]
    fn sound_that_starts_late_plays_late_in_a_file_cut_off_and_in_a_finished_one() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        for codec in AudioCodec::ALL {
            let making = with_sound(Codec::H264, codec);
            let mut file = File::new(&path, &node, software(), None, (64, 64), making);
            let t0 = Instant::now();
            for ms in (0..12_000).step_by(STEP) {
                step(&mut file, t0, ms, ms >= 4_000).unwrap();
            }
            let cut = dir.path().join("cut.mp4");
            std::fs::copy(&path, &cut).unwrap();
            file.finish().unwrap();
            for file in [&cut, &path] {
                let first = played(file).1[0];
                let what = codec.label();
                assert!((3_850..=4_050).contains(&first), "{what}: {first} ms");
            }
        }
    }

    #[test]
    fn a_file_that_cannot_grow_ends_the_recording_early_and_plays_what_fitted() {
        const CHILD: &str = "REPRISE_TEST_RECORD_FULL";
        let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) else {
            let dir = tempfile::tempdir().unwrap();
            // The size limit is the process's, so a child of its own runs the test under it.
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::a_file_that_cannot_grow_ends_the_recording_early_and_plays_what_fitted",
                ])
                .env(CHILD, dir.path())
                .output()
                .unwrap();
            let printed = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "the child failed:\n{printed}");
            assert!(printed.contains("1 passed"), "the child ran the test");
            return;
        };
        let full = libc::rlimit {
            rlim_cur: 200 << 10,
            rlim_max: 200 << 10,
        };
        // SAFETY: a valid limit, and SIGXFSZ ignored so a write past it fails instead.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &full), 0);
        }
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let node = PathBuf::from(probe::RENDER_NODE);
        let path = dir.join("a.mp4");
        let making = with_sound(Codec::H264, AudioCodec::Aac);
        let mut file = File::new(&path, &node, software(), None, (64, 64), making);
        let t0 = Instant::now();
        let (end, why) = (0..60_000)
            .step_by(STEP)
            .find_map(|ms| Some((ms, step(&mut file, t0, ms, true).err()?)))
            .expect("the file fills");
        let closed = file.finish();
        assert!(closed.is_err(), "no room for the index either");
        let ended = outcome(true, file.started_writing(), Err(why), (None, None), closed);
        assert!(matches!(ended, Ok(Outcome::EndedEarly(_))), "{ended:?}");
        let (pictures, sound) = played(&path);
        let from = end as i64 - 5_000;
        assert!(pictures.last() >= Some(&from), "{pictures:?} of {end} ms");
        assert!(sound.last() >= Some(&from), "{sound:?} of {end} ms");
    }

    #[test]
    fn a_file_whose_index_failed_goes_back_to_its_fragments_and_plays_whole() {
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let making = with_sound(Codec::H264, AudioCodec::Aac);
        let mut file = File::new(&path, &node, software(), None, (64, 64), making);
        let t0 = Instant::now();
        for ms in (0..5_000).step_by(STEP) {
            step(&mut file, t0, ms, true).unwrap();
        }
        file.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let index = bytes.windows(4).rposition(|w| w == b"moov").unwrap() - 4;
        // A piece of the index, as one that found no room leaves.
        let torn = std::fs::File::options().write(true).open(&path).unwrap();
        torn.set_len(index as u64 + 100).unwrap();
        unclose(&torn, &file.header, index as u64).unwrap();
        assert!(boxes(&path).iter().any(|b| b == "moof"));
        let (pictures, sound) = played(&path);
        let whole: Vec<i64> = (0..100).map(|i| i * STEP as i64).collect();
        assert_eq!(pictures[..100], whole);
        assert!(sound.last() >= Some(&4_900), "{sound:?}");
    }

    #[test]
    fn a_hardware_encoder_failing_to_open_drops_only_the_tiled_frames_in_flight() {
        use reprisevideo::stream::{Plane, XRGB8888};
        use std::cell::RefCell;
        use std::rc::Rc;
        const Y_TILED: u64 = 0x0100_0000_0000_0002;
        ffmpeg::init().unwrap();
        ffmpeg::util::log::set_level(ffmpeg::util::log::Level::Quiet);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let node = PathBuf::from(probe::RENDER_NODE);
        let order = vec![
            (
                Backend::Vaapi { low_power: false },
                vec![DRM_FORMAT_MOD_LINEAR, Y_TILED],
            ),
            (Backend::Software, vec![DRM_FORMAT_MOD_LINEAR]),
        ];
        let area = Some(Area {
            x: 8,
            y: 4,
            width: 32,
            height: 24,
        });
        let mut file = File::new(&path, &node, order, area, (64, 48), h264());
        let asks = Rc::new(RefCell::new(Vec::new()));
        file.ask = Box::new({
            let asks = asks.clone();
            move |a: &Ask| {
                asks.borrow_mut()
                    .push((a.backend, a.modifiers.clone(), a.again))
            }
        });
        file.forced = Some(Forced::default());
        let tiled = || {
            let fd = std::fs::File::open("/dev/null").unwrap();
            let buffer = FrameBuffer::Dmabuf {
                objects: vec![Arc::new(fd.into())],
                fourcc: XRGB8888,
                modifier: Y_TILED,
                planes: vec![Plane {
                    object: 0,
                    offset: 0,
                    stride: 256,
                }],
            };
            Frame::unleased(buffer, (64, 48))
        };
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        file.frame(tiled(), at(0)).unwrap();
        file.frame(tiled(), at(16)).unwrap();
        assert!(!file.started(), "both tiled frames dropped");
        for (i, grey) in [0x20u8, 0x80, 0xe0].into_iter().enumerate() {
            let frame = Frame::detached(vec![grey; 64 * 48 * 4], (64, 48), Vec::new());
            file.frame(frame, at(100 + 400 * i as u64)).unwrap();
        }
        file.finish().unwrap();
        assert_eq!(
            *asks.borrow(),
            [(Backend::Software, vec![DRM_FORMAT_MOD_LINEAR], false)],
            "the stream is asked once for x264's LINEAR buffers"
        );
        let mut input = ffmpeg::format::input(&path).unwrap();
        assert_eq!(input.streams().count(), 1);
        let tb = input.stream(VIDEO).unwrap().time_base();
        let packets: Vec<_> = (input.packets()).map(|p| p.unwrap().1).collect();
        let ms: Vec<_> = (packets.iter())
            .map(|p| p.pts().unwrap() * 1000 * i64::from(tb.0) / i64::from(tb.1))
            .collect();
        assert_eq!(
            ms,
            [0, 400, 800, 817],
            "one stream from the first readable frame at time 0, held to the end"
        );
        assert!(packets[0].is_key());
    }

    #[test]
    fn an_area_goes_to_the_hardware_encoders_from_the_probes_test_side_up() {
        let area = |width, height| {
            Some(Area {
                x: 3,
                y: 5,
                width,
                height,
            })
        };
        assert!(hardware_takes(None), "the whole screen");
        assert!(hardware_takes(area(256, 256)));
        assert!(hardware_takes(area(1001, 701)), "odd sides");
        assert!(!hardware_takes(area(255, 900)), "too narrow: x264");
        assert!(!hardware_takes(area(900, 255)), "too short: x264");
    }

    #[test]
    fn a_descriptor_that_is_not_a_regular_file_is_refused() {
        let (r, _w) = std::io::pipe().unwrap();
        use std::os::fd::AsRawFd;
        assert!(movie_url(r.as_raw_fd()).is_err());
        assert!(movie_url(9999).is_err());
    }

    #[test]
    fn an_area_is_scaled_to_the_frame_and_kept_inside_it() {
        let area = |x, y, width, height| Area {
            x,
            y,
            width,
            height,
        };
        assert_eq!(
            area_pixels(area(100, 50, 301, 200), (1920, 1080), (1920, 1080)),
            Some(((300, 200), (100, 50))),
            "odd sides lose a pixel"
        );
        assert_eq!(
            area_pixels(area(100, 50, 300, 200), (1280, 720), (2560, 1440)),
            Some(((600, 400), (200, 100))),
            "at scale 2"
        );
        assert_eq!(
            area_pixels(area(-20, 1000, 100, 200), (1920, 1080), (1920, 1080)),
            Some(((80, 80), (0, 1000))),
            "cut at the screen's edges"
        );
        assert_eq!(
            area_pixels(area(101, 51, 301, 201), (1920, 1080), (1920, 1080)),
            Some(((300, 200), (101, 51))),
            "an odd origin is kept, so the picture does not move"
        );
        assert_eq!(
            area_pixels(area(2000, 0, 100, 100), (1920, 1080), (1920, 1080)),
            None
        );
    }
}
