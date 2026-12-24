//! What `ffprobe` read of sound and video files, kept in `$XDG_CACHE_HOME/reprise/media` so a
//! folder opened again starts no `ffprobe` for them. A folder's answers are one file, named by the
//! MD5 of its `file://` URI, with a JSON line per file; a later line for a name replaces an earlier
//! one. Any window appends: a line torn by a crash or another program is skipped when it is read,
//! and its song read anew.

use crate::media::Media;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

/// The most bytes of a folder's file, some 20,000 songs; one that would pass it is written anew
/// with its latest answers, up to half of it.
const FILE_MAX: u64 = 4 << 20;

/// The most bytes of all files together; past it the ones longest not added to go.
const TOTAL_MAX: u64 = 32 << 20;

/// How often the files are measured against [`TOTAL_MAX`], at an answer kept.
const MEASURE_EVERY: Duration = Duration::from_secs(30);

/// The least a file counts for: the block it takes on most file systems.
const BLOCK: u64 = 4 << 10;

/// A file's size, modification time and change time
/// ([`Item::changed`](crate::listing::Item::changed)): an answer holds while all stay.
pub type Stamp = (u64, Option<i64>, Option<(i64, i64)>);

/// The answers kept for a folder's files, by name.
pub type Kept = HashMap<OsString, (Stamp, Media)>;

#[derive(Serialize, Deserialize)]
struct Line {
    /// As bytes when it is not UTF-8.
    name: Name,
    stamp: Stamp,
    /// In nanoseconds.
    length: Option<u64>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    track: Option<u32>,
}

#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
enum Name {
    Text(String),
    Bytes(Vec<u8>),
}

impl Line {
    fn new(name: &std::ffi::OsStr, stamp: Stamp, media: &Media) -> Line {
        Line {
            name: match name.to_str() {
                Some(text) => Name::Text(text.into()),
                None => Name::Bytes(name.as_bytes().into()),
            },
            stamp,
            length: (media.length).and_then(|l| u64::try_from(l.as_nanos()).ok()),
            title: media.title.clone(),
            artist: media.artist.clone(),
            album: media.album.clone(),
            track: media.track,
        }
    }

    fn name(&self) -> OsString {
        match &self.name {
            Name::Text(text) => text.into(),
            Name::Bytes(bytes) => OsString::from_vec(bytes.clone()),
        }
    }

    fn media(&self) -> Media {
        let tag = |t: &Option<String>| t.as_deref().and_then(crate::media::shown_tag);
        Media {
            length: self.length.map(Duration::from_nanos),
            title: tag(&self.title),
            artist: tag(&self.artist),
            album: tag(&self.album),
            track: self.track.filter(|&n| n > 0),
            ..Media::default()
        }
    }
}

/// `bytes`' lines in order, those that are no [`Line`] left out.
fn lines(bytes: &[u8]) -> impl DoubleEndedIterator<Item = Line> {
    (bytes.split(|&b| b == b'\n')).filter_map(|l| serde_json::from_slice(l).ok())
}

/// `lines` as a file holds them. The line break leads, so a torn line before them stays alone.
fn text<'a>(lines: impl IntoIterator<Item = &'a Line>) -> Vec<u8> {
    let mut out = Vec::new();
    for line in lines {
        if let Ok(json) = serde_json::to_vec(line) {
            out.push(b'\n');
            out.extend(json);
        }
    }
    out
}

pub struct MediaCache {
    root: PathBuf,
    file_max: u64,
    total_max: u64,
    measured: Mutex<Option<Instant>>,
}

impl MediaCache {
    /// The user's own; None without a home folder.
    pub fn system() -> Option<MediaCache> {
        Some(MediaCache::at(
            reprisexdg::cache_home()?.join("reprise/media"),
        ))
    }

    pub fn at(root: PathBuf) -> MediaCache {
        MediaCache {
            root,
            file_max: FILE_MAX,
            total_max: TOTAL_MAX,
            measured: Mutex::new(None),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn file(&self, folder: &Path) -> PathBuf {
        let uri = crate::thumbnails::file_uri(folder);
        (self.root).join(format!("{:x}.jsonl", md5::compute(uri)))
    }

    /// What is kept for the files of `folder`; nothing when its file is damaged past reading.
    pub fn load(&self, folder: &Path) -> Kept {
        let bytes = crate::ops::read_regular_nofollow(&self.file(folder), self.file_max);
        (lines(&bytes.unwrap_or_default()))
            .map(|l| (l.name(), (l.stamp, l.media())))
            .filter(|(name, _)| !name.as_bytes().contains(&b'/'))
            .collect()
    }

    /// Whether an answer for the file at `path` may be kept: not one of an encrypted drive
    /// ([`may_keep`](crate::thumbnails::may_keep)). Asks the file's own mount, which may not answer.
    pub fn may_keep(&self, path: &Path) -> bool {
        let meta = std::fs::metadata(path);
        meta.is_ok_and(|meta| crate::thumbnails::may_keep(path, &meta, &self.root))
    }

    /// Keeps `answers`, each for the file at its path as it stood at its stamp, for which
    /// [`MediaCache::may_keep`] said yes. One without a date is left out: its size alone tells no
    /// change.
    pub fn keep(&self, answers: &[(&Path, Stamp, &Media)]) -> io::Result<()> {
        let mut folders: HashMap<&Path, Vec<Line>> = HashMap::new();
        for (path, stamp, media) in answers.iter().filter(|(_, stamp, _)| stamp.1.is_some()) {
            if let (Some(folder), Some(name)) = (path.parent(), path.file_name()) {
                let line = Line::new(name, *stamp, media);
                folders.entry(folder).or_default().push(line);
            }
        }
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.root)?;
        for (folder, new) in folders {
            self.add(&self.file(folder), new)?;
        }
        let mut measured = reprisebus::mutex::lock(&self.measured);
        if measured.is_none_or(|at| at.elapsed() >= MEASURE_EVERY) {
            *measured = Some(Instant::now());
            self.trim();
        }
        Ok(())
    }

    fn add(&self, file: &Path, new: Vec<Line>) -> io::Result<()> {
        let added = text(&new);
        let mut open = std::fs::File::options()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(file)?;
        let meta = open.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
        }
        if meta.len() + added.len() as u64 <= self.file_max {
            return open.write_all(&added);
        }
        let old = crate::ops::read_regular_nofollow(file, self.file_max).unwrap_or_default();
        let (mut seen, mut left) = (HashSet::new(), self.file_max / 2);
        let mut latest: Vec<Line> = (lines(&old).chain(new).rev())
            .filter(|l| seen.insert(l.name.clone()))
            .take_while(|l| {
                let len = text([l]).len() as u64;
                let fits = len <= left;
                left = left.saturating_sub(len);
                fits
            })
            .collect();
        latest.reverse();
        crate::ops::write_private(file, &text(&latest))
    }

    /// Removes the files longest not added to until the rest hold at most nine tenths of the cap,
    /// once they pass it.
    fn trim(&self) {
        let mut files: Vec<(SystemTime, u64, PathBuf)> = (std::fs::read_dir(&self.root)
            .into_iter())
        .flatten()
        .filter_map(|e| {
            let e = e.ok()?;
            let m = e.metadata().ok()?;
            let at = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            (m.is_file()).then(|| (at, m.len().max(BLOCK), e.path()))
        })
        .collect();
        let mut used: u64 = files.iter().map(|f| f.1).sum();
        if used <= self.total_max {
            return;
        }
        files.sort();
        for (_, len, path) in files {
            if used <= self.total_max / 10 * 9 {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                used -= len;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn song(title: &str) -> Media {
        Media {
            length: Some(Duration::from_millis(205_480)),
            title: Some(title.into()),
            artist: Some("The Band".into()),
            album: Some("First Light".into()),
            track: Some(3),
            ..Media::default()
        }
    }

    const AT: Stamp = (7, Some(1_790_000_000), Some((1_790_000_000, 5)));

    fn cache() -> (tempfile::TempDir, MediaCache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = MediaCache::at(dir.path().join("reprise/media"));
        (dir, cache)
    }

    #[test]
    fn answers_come_back_by_folder_and_name_the_latest_for_each() {
        let (_dir, cache) = cache();
        let odd = PathBuf::from(OsString::from_vec(b"/m/a/\xffb\n.mp3".to_vec()));
        let answers = [
            (Path::new("/m/a/1.mp3"), AT, &song("Old")),
            (&*odd, AT, &song("Odd")),
            (Path::new("/m/b/1.mp3"), AT, &song("Other")),
        ];
        cache.keep(&answers).unwrap();
        let newer = (8, AT.1, AT.2);
        cache
            .keep(&[(Path::new("/m/a/1.mp3"), newer, &song("New"))])
            .unwrap();
        let kept = cache.load(Path::new("/m/a"));
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[&OsString::from("1.mp3")], (newer, song("New")));
        assert_eq!(kept[odd.file_name().unwrap()], (AT, song("Odd")));
        assert_eq!(cache.load(Path::new("/m/b")).len(), 1);
        assert!(cache.load(Path::new("/m")).is_empty());
    }

    #[test]
    fn an_answer_for_a_file_without_a_date_is_not_kept() {
        let (_dir, cache) = cache();
        let path = Path::new("/m/a.mp3");
        cache.keep(&[(path, (7, None, None), &song("A"))]).unwrap();
        assert!(cache.load(Path::new("/m")).is_empty());
    }

    #[test]
    fn only_the_user_can_read_the_answers() {
        let (dir, cache) = cache();
        cache
            .keep(&[(Path::new("/m/a.mp3"), AT, &song("A"))])
            .unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("reprise/media")), 0o700);
        assert_eq!(mode(&cache.file(Path::new("/m"))), 0o600);
    }

    #[test]
    fn a_damaged_file_loses_only_its_damaged_lines() {
        let (_dir, cache) = cache();
        let (folder, name) = (Path::new("/m"), |n: &str| OsString::from(n));
        cache
            .keep(&[(Path::new("/m/a.mp3"), AT, &song("A"))])
            .unwrap();
        let file = cache.file(folder);
        let mut bytes = std::fs::read(&file).unwrap();
        // A name that would leave the folder.
        let line = String::from_utf8(bytes.clone()).unwrap();
        bytes.extend(line.replace("a.mp3", "/etc/a.mp3").bytes());
        bytes.extend(b"\n{\"name\":\"x\"}\n[1]\n\xff\xfe\0\n");
        bytes.extend("[".repeat(100_000).bytes());
        bytes.extend(b"\n{\"name\":\"torn.mp3\",\"stamp\":[7,1");
        std::fs::write(&file, bytes).unwrap();
        cache
            .keep(&[(Path::new("/m/b.mp3"), AT, &song("B"))])
            .unwrap();
        let kept = cache.load(folder);
        assert_eq!(kept.len(), 2);
        assert!(kept.contains_key(&name("a.mp3")) && kept.contains_key(&name("b.mp3")));
    }

    #[test]
    fn a_kept_tag_is_shown_no_longer_or_odder_than_one_read_from_a_song() {
        let (_dir, cache) = cache();
        let odd = Media {
            title: Some(format!("a\u{202e}\n{}", "x".repeat(5000))),
            artist: Some("  ".into()),
            track: Some(0),
            ..Media::default()
        };
        cache.keep(&[(Path::new("/m/a.mp3"), AT, &odd)]).unwrap();
        let kept = &cache.load(Path::new("/m"))[&OsString::from("a.mp3")].1;
        let title = kept.title.as_deref().unwrap();
        assert!(title.starts_with('a') && title.chars().count() <= 201);
        assert!(!title.contains(['\n', '\u{202e}']));
        assert_eq!((&kept.artist, kept.track), (&None, None));
    }

    #[test]
    fn a_link_or_a_pipe_in_a_folders_place_is_neither_read_nor_written() {
        let (dir, cache) = cache();
        let answer = [(Path::new("/m/a.mp3"), AT, &song("A"))];
        cache.keep(&answer).unwrap();
        let file = cache.file(Path::new("/m"));
        let victim = dir.path().join("victim");
        std::fs::rename(&file, &victim).unwrap();
        let before = std::fs::read(&victim).unwrap();
        std::os::unix::fs::symlink(&victim, &file).unwrap();
        assert!(cache.keep(&answer).is_err());
        assert!(cache.load(Path::new("/m")).is_empty());
        assert_eq!(std::fs::read(&victim).unwrap(), before);
        std::fs::remove_file(&file).unwrap();
        let c = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
        // SAFETY: a plain system call on a NUL-ended path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert!(cache.keep(&answer).is_err());
        assert!(cache.load(Path::new("/m")).is_empty());
    }

    #[test]
    fn a_full_file_keeps_its_latest_answers_and_a_file_past_the_cap_starts_anew() {
        let (_dir, mut cache) = cache();
        cache.file_max = 4096;
        for i in 0..100 {
            let path = PathBuf::from(format!("/m/{i}.mp3"));
            cache.keep(&[(&path, AT, &song("A"))]).unwrap();
            let len = std::fs::metadata(cache.file(Path::new("/m")))
                .unwrap()
                .len();
            assert!(len <= 4096, "{len} bytes after {i}");
        }
        let kept = cache.load(Path::new("/m"));
        assert!(kept.contains_key(&OsString::from("99.mp3")));
        assert!(!kept.contains_key(&OsString::from("0.mp3")));
        std::fs::write(cache.file(Path::new("/m")), vec![b'x'; 10_000]).unwrap();
        assert!(cache.load(Path::new("/m")).is_empty());
        let path = Path::new("/m/a.mp3");
        cache.keep(&[(path, AT, &song("A"))]).unwrap();
        assert_eq!(cache.load(Path::new("/m")).len(), 1);
    }

    #[test]
    fn past_the_cap_of_all_files_the_ones_longest_not_added_to_go() {
        let (_dir, mut cache) = cache();
        cache.total_max = 10 * BLOCK;
        for i in 0..12u64 {
            let path = PathBuf::from(format!("/m/{i}/a.mp3"));
            cache.keep(&[(&path, AT, &song("A"))]).unwrap();
            let file = std::fs::File::open(cache.file(path.parent().unwrap())).unwrap();
            let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i);
            file.set_modified(at).unwrap();
        }
        cache.trim();
        let kept = |i: u64| !cache.load(Path::new(&format!("/m/{i}"))).is_empty();
        let left: Vec<u64> = (0..12).filter(|&i| kept(i)).collect();
        assert_eq!(left, [3, 4, 5, 6, 7, 8, 9, 10, 11]);
    }
}
