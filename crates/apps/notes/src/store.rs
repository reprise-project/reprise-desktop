//! Each note as two files in the notes folder: `<id>.txt`, its text, and `<id>.note`, its colour
//! and size as `key = value` lines. Ids are the creation time in milliseconds, so they sort by age.

use reprisefs::notes::is_text;
use reprisekit::controls::stickynote::Colour;
use reprisekit::theme::TextUnits;
use std::fs::{DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

/// A note's client area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    /// Logical px.
    pub client: (i32, i32),
    /// Percent: the text size `client` was given at; 0 where a note does not say.
    pub text_size: u32,
}

impl Size {
    /// The client grown to the text size `percent`, as the note's text is.
    pub fn at(self, percent: u32) -> (i32, i32) {
        TextUnits::new(percent, self.text_size).size(self.client)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub id: String,
    pub text: String,
    /// None, and no `size`, when its `.note` was not read: a write leaves there what is None here.
    pub colour: Option<Colour>,
    pub size: Option<Size>,
}

/// Oldest first. A `.note` without its text is left out; a text without its `.note` is a yellow
/// note at the default size. Shuts `dir` to other accounts, as notes hold passwords.
pub fn load(dir: &Path) -> Vec<Saved> {
    if let Err(e) = std::fs::set_permissions(dir, Permissions::from_mode(0o700))
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("{} stays open to other accounts: {e}", dir.display());
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Saved> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let id = path.file_stem()?.to_str()?.to_string();
            if !is_text(&path) {
                return None;
            }
            let text = (std::fs::read(&path))
                .inspect_err(|e| log::warn!("note {id} is not shown: {e}"))
                .ok()?;
            let text = String::from_utf8_lossy(&text).into_owned();
            let (colour, size) = match read_meta(&path.with_extension("note")) {
                Ok((colour, size)) => (Some(colour), size),
                Err(e) => {
                    log::warn!("note {id} shows without its colour and size: {e}");
                    (None, None)
                }
            };
            Some(Saved { id, text, colour, size })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// Writes `note`'s two files, each replaced whole.
pub fn write(dir: &Path, note: &Saved) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let path = dir.join(format!("{}.txt", note.id));
    reprisefs::ops::write_private(&path, note.text.as_bytes())?;
    let Some(colour) = note.colour else {
        return Ok(());
    };
    let path = path.with_extension("note");
    let size = match note.size {
        None => read_meta(&path)?.1,
        size => size,
    };
    reprisefs::ops::write_private(&path, meta_text(colour, size).as_bytes())
}

pub fn remove(dir: &Path, id: &str) {
    for ext in ["txt", "note"] {
        let path = dir.join(format!("{id}.{ext}"));
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != io::ErrorKind::NotFound
        {
            log::warn!("could not delete {}: {e}", path.display());
        }
    }
}

/// Milliseconds since the epoch, one later for each `taken` one.
pub fn new_id(now_ms: u128, taken: impl Fn(&str) -> bool) -> String {
    (now_ms..).map(|n| format!("{n:016}")).find(|id| !taken(id)).unwrap_or_default()
}

fn meta_text(colour: Colour, size: Option<Size>) -> String {
    let mut out = format!("colour = {}\n", colour.name());
    if let Some(Size { client: (w, h), text_size }) = size {
        out.push_str(&format!("width = {w}\nheight = {h}\ntext_size = {text_size}\n"));
    }
    out
}

/// The defaults for a file that is missing or not UTF-8.
fn read_meta(path: &Path) -> io::Result<(Colour, Option<Size>)> {
    match std::fs::read_to_string(path) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::InvalidData) => {
            Ok(parse_meta(""))
        }
        read => read.map(|text| parse_meta(&text)),
    }
}

fn parse_meta(text: &str) -> (Colour, Option<Size>) {
    let mut colour = Colour::default();
    let (mut w, mut h, mut text_size) = (None, None, 0);
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "colour" => colour = Colour::named(value).unwrap_or_default(),
            "width" => w = value.parse::<i32>().ok().filter(|v| *v > 0),
            "height" => h = value.parse::<i32>().ok().filter(|v| *v > 0),
            "text_size" => text_size = value.parse().unwrap_or_default(),
            _ => {}
        }
    }
    (colour, w.zip(h).map(|client| Size { client, text_size }))
}

/// Writes [`Autosave::DELAY`] after the last of a run of changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Autosave {
    since: Option<Instant>,
}

impl Autosave {
    pub const DELAY: Duration = Duration::from_millis(600);

    pub fn changed(&mut self, now: Instant) {
        self.since = Some(now);
    }

    pub fn pending(&self) -> bool {
        self.since.is_some()
    }

    /// True once per run of changes.
    pub fn due(&mut self, now: Instant) -> bool {
        match self.since {
            Some(t) if now.duration_since(t) >= Autosave::DELAY => {
                self.since = None;
                true
            }
            _ => false,
        }
    }

    /// Whether a write was waiting; it is due now.
    pub fn flush(&mut self) -> bool {
        self.since.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_reads_back_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let notes = [
            Saved {
                id: new_id(1_700_000_000_000, |_| false),
                text: "Milk\n\tEggs\nüber".into(),
                colour: Some(Colour::Pink),
                size: Some(Size { client: (240, 180), text_size: 150 }),
            },
            Saved {
                id: new_id(1_700_000_000_001, |_| false),
                text: String::new(),
                colour: Some(Colour::Yellow),
                size: None,
            },
        ];
        for n in notes.iter().rev() {
            write(dir.path(), n).unwrap();
        }
        assert_eq!(load(dir.path()), notes, "oldest first");
        let meta = std::fs::read_to_string(dir.path().join("0001700000000000.note")).unwrap();
        assert_eq!(meta, "colour = pink\nwidth = 240\nheight = 180\ntext_size = 150\n");
        remove(dir.path(), &notes[0].id);
        assert_eq!(load(dir.path()), notes[1..]);
    }

    #[test]
    fn a_note_and_its_folder_are_their_owners_alone_also_when_they_were_open_before() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("notes");
        let colour = Some(Colour::default());
        let note = Saved { id: "1".into(), text: "PIN".into(), colour, size: None };
        let paths = [dir.clone(), dir.join("1.txt"), dir.join("1.note")];
        let modes = || {
            let mode = |p: &std::path::PathBuf| p.metadata().unwrap().permissions().mode() & 0o777;
            paths.each_ref().map(mode)
        };
        write(&dir, &note).unwrap();
        assert_eq!(modes(), [0o700, 0o600, 0o600]);
        for (p, wide) in paths.iter().zip([0o755, 0o644, 0o644]) {
            std::fs::set_permissions(p, Permissions::from_mode(wide)).unwrap();
        }
        assert_eq!(load(&dir), std::slice::from_ref(&note));
        assert_eq!(modes(), [0o700, 0o644, 0o644], "at the start");
        write(&dir, &note).unwrap();
        assert_eq!(modes(), [0o700, 0o600, 0o600], "at the next save");
    }

    #[test]
    fn a_text_without_its_note_file_is_a_yellow_note_and_a_stray_note_file_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("1.txt"), "hello").unwrap();
        std::fs::write(dir.path().join("2.note"), "colour = blue\n").unwrap();
        std::fs::write(dir.path().join("3.txt"), b"x\xffy").unwrap();
        std::fs::write(dir.path().join("3.note"), "colour = teal\nwidth = -4\n").unwrap();
        let got = load(dir.path());
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].colour, got[0].size), (Some(Colour::Yellow), None));
        assert_eq!(got[1].text, "x\u{fffd}y", "a damaged byte costs only itself");
        assert_eq!(
            (got[1].colour, got[1].size),
            (Some(Colour::Yellow), None),
            "an unknown colour and a bad size fall back"
        );
    }

    #[test]
    fn a_new_id_steps_past_the_taken_ones() {
        let taken = ["0000000000000005", "0000000000000006"];
        assert_eq!(new_id(5, |id| taken.contains(&id)), "0000000000000007");
    }

    #[test]
    fn the_write_waits_for_a_pause_in_the_changes() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let mut a = Autosave::default();
        assert!(!a.due(ms(10_000)), "nothing changed");
        a.changed(t0);
        assert!(!a.due(ms(500)));
        a.changed(ms(500));
        assert!(!a.due(ms(1000)), "the second change restarted the wait");
        assert!(a.due(ms(1100)));
        assert!(!a.due(ms(5000)), "written once");
        a.changed(ms(6000));
        assert!(a.flush(), "a quit writes it at once");
        assert!(!a.pending());
    }
}
