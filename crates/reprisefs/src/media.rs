//! Sound and video files: which types count as each, and their length and a song's tags as
//! `ffprobe` reads them inside the thumbnailers' [`Jail`](crate::thumbnailers::Jail).

use crate::thumbnailers::{RunError, Runner};
use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How long `ffprobe` may read one file before it is killed.
const PROBE_DEADLINE: Duration = Duration::from_secs(5);

/// The most of a title, artist or album kept, in characters.
const TAG_MAX: usize = 200;

/// Playlist types filed under `audio/`: lists of files, not sound.
const PLAYLISTS: &[&str] = &[
    "audio/x-mpegurl",
    "audio/mpegurl",
    "audio/x-scpls",
    "audio/x-ms-asx",
    "audio/x-ms-wax",
];

/// Whether files of `mime` hold sound, playlists left out.
pub fn is_audio(mime: &str) -> bool {
    mime.starts_with("audio/") && !PLAYLISTS.contains(&mime)
}

pub fn is_video(mime: &str) -> bool {
    mime.starts_with("video/")
}

/// The default program for `mime` as the entry that adds `files` files to its playlist
/// ([`enqueues`]). None for several when its command takes one a start, as the starts would race
/// for the playlist's order.
pub fn enqueuer(
    defaults: &crate::props::Defaults,
    apps: &[crate::apps::AppEntry],
    mime: &str,
    files: usize,
) -> Option<crate::apps::AppEntry> {
    let at = defaults.default_app(mime, apps)?;
    enqueues(&apps[at]).filter(|e| files == 1 || e.takes_file_list())
}

/// `app` with the command that adds files to its playlist, starting it when it is not running: its
/// `enqueue` desktop action, else the switch its player documents. A Snap or Flatpak has only
/// the action, as its command line may not pass a switch on. None when neither takes files.
pub fn enqueues(app: &crate::apps::AppEntry) -> Option<crate::apps::AppEntry> {
    let with = |exec_line: String| {
        let entry = crate::apps::AppEntry {
            exec_line,
            ..app.clone()
        };
        entry.takes_files().then_some(entry)
    };
    let action = (app.actions.iter()).find(|a| a.id.eq_ignore_ascii_case("enqueue"));
    if let Some(entry) = action.and_then(|a| with(a.exec_line.clone())) {
        return Some(entry);
    }
    if app.origin.is_some() {
        return None;
    }
    let switch = match app.id.stem() {
        "audacious" => "--enqueue",
        "org.strawberrymusicplayer.strawberry" => "--append",
        "vlc" => "--one-instance --playlist-enqueue",
        "org.gnome.Rhythmbox3" => return with("rhythmbox-client --enqueue %U".into()),
        _ => return None,
    };
    let code = ["%U", "%F", "%u", "%f"]
        .into_iter()
        .find(|c| app.exec_line.contains(c))?;
    with((app.exec_line).replacen(code, &format!("{switch} {code}"), 1))
}

/// What `ffprobe` tells of a sound or video file, its tags for sound only, or [`picture`] of a
/// picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Media {
    pub length: Option<Duration>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The track's number on its album, from 1.
    pub track: Option<u32>,
    /// When a picture was taken, in seconds since the epoch.
    pub taken: Option<i64>,
    /// The camera that took a picture ([`crate::orient::exif_camera`]).
    pub camera: Option<String>,
    /// A picture's width and height as it is shown.
    pub dimensions: Option<(u32, u32)>,
}

impl Media {
    /// What a sort by dimensions goes by: a picture's pixel count, then its width.
    pub fn pixels(&self) -> Option<(u64, u32)> {
        (self.dimensions).map(|(w, h)| (u64::from(w) * u64::from(h), w))
    }
}

/// The [`Media`] of the picture file `path`, without decoding it; None when it states no size, date
/// taken or camera.
pub fn picture(path: &Path) -> Option<Media> {
    let (head, exif) = crate::exif::opening(path)?;
    let exif = exif.as_deref();
    let taken = exif.and_then(crate::orient::exif_taken);
    let camera = exif.and_then(crate::orient::exif_camera);
    let dimensions = crate::imagesize::dimensions(&head);
    (taken.is_some() || camera.is_some() || dimensions.is_some()).then(|| Media {
        taken,
        camera,
        dimensions,
        ..Media::default()
    })
}

/// What [`probe`] made of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Probe {
    Read(Media),
    /// Bubblewrap or `ffprobe` is missing, or `ffprobe` cannot read the file.
    Nothing,
    /// Every thumbnailer slot stayed taken: ask again later.
    Later,
    /// `ffprobe` ran out of time, or its batch ended while it ran: ask again later, in a batch of
    /// this file alone, as it may be the one that spoils a batch.
    Alone,
    /// The batch ended before this file's turn, or was stopped.
    Skipped,
}

/// The most files one [`probe`] reads.
pub const BATCH: usize = 16;

/// Each of `files`' [`Media`] (with whether it is sound), up to [`BATCH`] of them, read in one
/// thumbnailer slot, each file by an `ffprobe` jailed alone, [`side_by_side`] of them at a time.
/// Blocks for up to [`PROBE_DEADLINE`] waiting for the slot, then about as long for each file.
/// The answers follow `files`; the rest are [`Probe::Skipped`] when `stop` is set, and after a
/// file that ran out of time.
pub fn probe(files: &[(&Path, bool)], stop: &AtomicBool) -> Vec<Probe> {
    static RUNNER: LazyLock<Option<Runner>> = LazyLock::new(|| {
        let mut runner = Runner::jailed()?;
        runner.deadline = PROBE_DEADLINE;
        runner.lanes = side_by_side(std::thread::available_parallelism().map_or(1, |n| n.get()));
        Some(runner)
    });
    match RUNNER.as_ref() {
        Some(runner) => probe_in(runner, files, stop),
        None => vec![Probe::Nothing; files.len().min(BATCH)],
    }
}

/// How many files of a batch are read at a time on `processors`: half of them at most, as two
/// windows can each run a batch, and no more than share [`thumbnailers::MEMORY_MAX`] well.
///
/// [`thumbnailers::MEMORY_MAX`]: crate::thumbnailers::MEMORY_MAX
fn side_by_side(processors: usize) -> usize {
    (processors / 2).clamp(1, 4)
}

fn probe_in(runner: &Runner, files: &[(&Path, bool)], stop: &AtomicBool) -> Vec<Probe> {
    let files = &files[..files.len().min(BATCH)];
    let argv = [
        "ffprobe",
        "-v",
        "quiet",
        "-of",
        "json",
        "-show_entries",
        "format=duration:format_tags=title,artist,album,track:stream_tags=title,artist,album,track",
    ]
    .map(Into::into)
    .into();
    let paths: Vec<&Path> = files.iter().map(|(p, _)| *p).collect();
    let answers = match runner.stdout_each(argv, &paths, stop) {
        Ok(answers) => answers,
        Err(e) => vec![Some(Err(e)); files.len()],
    };
    (answers.into_iter().zip(files))
        .map(|(answer, (path, audio))| match answer {
            None => Probe::Skipped,
            Some(Ok(json)) => parse(&json, *audio).map_or(Probe::Nothing, Probe::Read),
            Some(Err(e @ (RunError::Busy | RunError::TimedOut))) => {
                log::debug!("media: {} not read yet: {e:?}", path.display());
                match e {
                    RunError::Busy => Probe::Later,
                    _ => Probe::Alone,
                }
            }
            Some(Err(e)) => {
                log::debug!("media: no details for {}: {e:?}", path.display());
                Probe::Nothing
            }
        })
        .collect()
}

/// `text` as a title, artist or album is kept; None when nothing of it shows.
pub(crate) fn shown_tag(text: &str) -> Option<String> {
    let line = crate::names::shown_line(text, TAG_MAX);
    Some(line.trim().to_string()).filter(|t| !t.is_empty())
}

/// [`Media`] from `ffprobe -of json` output: the container's duration, and each tag from its
/// tags, else the first stream's that has it (Ogg keeps them on the stream). Tag names match
/// in any case, as Vorbis comments keep theirs as written; a track reads as the number before
/// any `/12`.
fn parse(json: &str, audio: bool) -> Option<Media> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let format = &v["format"];
    let length = (format["duration"].as_str())
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s > 0.0)
        .and_then(|s| Duration::try_from_secs_f64(s).ok());
    let streams = v["streams"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let tag = |key: &str| {
        std::iter::once(&format["tags"])
            .chain(streams.iter().map(|s| &s["tags"]))
            .filter_map(|tags| tags.as_object())
            .flat_map(|tags| tags.iter())
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .filter_map(|(_, t)| t.as_str())
            .find_map(shown_tag)
    };
    if !audio {
        return Some(Media {
            length,
            ..Media::default()
        });
    }
    let track = tag("track").and_then(|t| {
        let digits = t.split('/').next().unwrap_or_default().trim();
        digits.parse::<u32>().ok().filter(|&n| n > 0)
    });
    Some(Media {
        length,
        title: tag("title"),
        artist: tag("artist"),
        album: tag("album"),
        track,
        ..Media::default()
    })
}

/// `length` as the details pane shows it: `m:ss`, or `h:mm:ss` from an hour.
pub fn clock(length: Duration) -> String {
    let secs = length.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    match h {
        0 => format!("{m}:{s:02}"),
        h => format!("{h}:{m:02}:{s:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mono 16-bit WAV of `secs` seconds of silence at 8 kHz.
    fn wav(path: &Path, secs: u32) {
        let data = secs * 8000 * 2;
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend((36 + data).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(8000u32.to_le_bytes());
        out.extend(16000u32.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn a_file_that_hangs_ffprobe_ends_the_batch_and_costs_the_others_nothing_but_their_turn() {
        use crate::thumbnailers::tests::{PLENTY, bwrap_jail};
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let Some(jail) = bwrap_jail(dir.path()) else {
            eprintln!("SKIPPED: bubblewrap does not run here");
            return;
        };
        let mut runner = Runner::new(dir.path(), PLENTY, jail);
        runner.short = Some(("hang.mp3", Duration::from_millis(500)));
        runner.lanes = 2;
        let [a, text, b, hang, c, d] =
            ["a.wav", "notes.mp3", "b.wav", "hang.mp3", "c.wav", "d.wav"]
                .map(|n| dir.path().join(n));
        for (path, secs) in [(&a, 1), (&b, 2), (&c, 3), (&d, 4)] {
            wav(path, secs);
        }
        std::fs::write(&text, "not a song").unwrap();
        let fifo = std::ffi::CString::new(hang.as_os_str().as_bytes()).unwrap();
        // SAFETY: a plain system call on a NUL-ended path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let files = [&a, &text, &b, &hang, &c, &d].map(|p| (p.as_path(), true));
        let got = probe_in(&runner, &files, &AtomicBool::new(false));
        if got[0] == Probe::Nothing {
            eprintln!("SKIPPED: ffprobe does not run here");
            return;
        }
        let secs = |s| {
            Probe::Read(Media {
                length: Some(Duration::from_secs(s)),
                ..Media::default()
            })
        };
        assert_eq!((&got[1], &got[3]), (&Probe::Nothing, &Probe::Alone));
        assert_eq!(got[5], Probe::Skipped);
        // How far the other lane came before the hang ran out depends on the machine.
        for (i, s) in [(0, 1), (2, 2), (4, 3)] {
            assert!([secs(s), Probe::Skipped].contains(&got[i]), "{got:?}");
        }
        let rest = [&a, &b, &c, &d].map(|p| (p.as_path(), true));
        let got = probe_in(&runner, &rest, &AtomicBool::new(false));
        assert_eq!(got, [1, 2, 3, 4].map(secs));
    }

    #[test]
    fn half_the_processors_at_most_read_side_by_side() {
        assert_eq!([1, 2, 4, 6, 8, 32].map(side_by_side), [1, 1, 2, 3, 4, 4]);
    }

    #[test]
    fn sound_takes_its_tags_from_the_container_or_the_first_stream_that_has_them() {
        let mp3 = r#"{"streams":[{}],"format":{"duration":"205.48","tags":{"title":"Song B","artist":"Other"}}}"#;
        assert_eq!(
            parse(mp3, true),
            Some(Media {
                length: Some(Duration::from_secs_f64(205.48)),
                title: Some("Song B".into()),
                artist: Some("Other".into()),
                ..Media::default()
            })
        );
        let ogg = r#"{"streams":[{"tags":{}},{"tags":{"title":"Song A","artist":"The Band"}}],"format":{"duration":"3.000000"}}"#;
        let ogg = parse(ogg, true).expect("parsed");
        assert_eq!(ogg.title.as_deref(), Some("Song A"));
        assert_eq!(ogg.artist.as_deref(), Some("The Band"));
    }

    #[test]
    fn album_and_track_read_in_any_case_and_a_track_of_a_count_keeps_its_number() {
        let flac = r#"{"streams":[{"tags":{"ALBUM":"First Light","TRACK":"03/12"}}],"format":{}}"#;
        let flac = parse(flac, true).expect("parsed");
        assert_eq!(flac.album.as_deref(), Some("First Light"));
        assert_eq!(flac.track, Some(3));
        for odd in ["0", "x", "/4", ""] {
            let json = format!(r#"{{"format":{{"tags":{{"track":"{odd}"}}}}}}"#);
            assert_eq!(parse(&json, true).expect("parsed").track, None, "{odd:?}");
        }
    }

    #[test]
    fn video_keeps_only_its_length() {
        let mp4 = r#"{"streams":[{"tags":{"title":"x"}}],"format":{"duration":"2.0","tags":{"title":"Clip"}}}"#;
        assert_eq!(
            parse(mp4, false),
            Some(Media {
                length: Some(Duration::from_secs(2)),
                ..Media::default()
            })
        );
    }

    #[test]
    fn a_missing_or_unusable_duration_and_blank_tags_read_as_none() {
        let odd = r#"{"format":{"duration":"N/A","tags":{"title":"  ","artist":"a\nb"}}}"#;
        assert_eq!(
            parse(odd, true),
            Some(Media {
                artist: Some("ab".into()),
                ..Media::default()
            })
        );
        assert_eq!(parse("not json", true), None);
    }

    #[test]
    fn clock_shows_hours_only_from_an_hour() {
        assert_eq!(clock(Duration::from_secs_f64(65.9)), "1:05");
        assert_eq!(clock(Duration::from_secs(3)), "0:03");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }

    #[test]
    fn playlists_are_not_sound() {
        assert!(is_audio("audio/ogg"));
        assert!(!is_audio("audio/x-mpegurl"));
        assert!(!is_audio("video/mp4"));
        assert!(is_video("video/mp4"));
    }
}
