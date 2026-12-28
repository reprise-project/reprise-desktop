//! Naming rules for files: numbered duplicates ("Copy of x", "New Folder (2)"), labels that hide a
//! known extension, and which typed names a rename takes.

use crate::apps::{self, MimeDb};
use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The longest file name, in bytes, that Linux file systems take.
pub(crate) const NAME_MAX: usize = 255;

/// Lossy for a name that is not UTF-8, empty for a path without one.
pub fn of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Where `p` is after `from` was renamed or moved to `to`; None when it is not `from` nor under it.
pub fn renamed_path(p: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = p.strip_prefix(from).ok()?;
    Some(match rest.as_os_str().is_empty() {
        true => to.to_path_buf(),
        false => to.join(rest),
    })
}

/// The longest start of `bytes` of at most `max` bytes that splits no UTF-8 character.
/// Steps back at most 3 bytes, so a non-UTF-8 name loses no more than that.
pub(crate) fn cut(bytes: &[u8], max: usize) -> &[u8] {
    if bytes.len() <= max {
        return bytes;
    }
    let mut at = max;
    while at > 0 && max - at < 3 && bytes[at] & 0xC0 == 0x80 {
        at -= 1;
    }
    &bytes[..at]
}

pub(crate) fn cut_str(s: &str, max: usize) -> &str {
    &s[..cut(s.as_bytes(), max).len()]
}

/// `name`, then `name` with `mark(n)` before its extension ([`ext_at`]) for n = 2, 3...: `a.txt` ->
/// `a (2).txt`, `Mr. Smith` -> `Mr. Smith (2)`. A non-UTF-8 name keeps its bytes, and a stem is cut
/// where the whole would pass 255.
pub fn numbered(name: &OsStr, mark: impl Fn(u64) -> String) -> impl Iterator<Item = OsString> {
    numbered_within(name, mark, NAME_MAX)
}

pub(crate) fn numbered_within(
    name: &OsStr,
    mark: impl Fn(u64) -> String,
    max: usize,
) -> impl Iterator<Item = OsString> {
    use std::os::unix::ffi::OsStrExt;
    numbered_at(name, ext_at(name.as_bytes()), mark, max)
}

/// Where the extension starts, or the length without one: the last dot, unless that starts the name
/// or a space follows it, or the `.tar` before a compressed tar's (`a.tar.gz`).
pub(crate) fn ext_at(name: &[u8]) -> usize {
    const TAR: &[u8] = b".tar";
    const PACKED: [&str; 10] =
        [".gz", ".bz2", ".xz", ".zst", ".lz", ".lz4", ".lzma", ".lzo", ".br", ".Z"];
    let dot = match name.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 && !name[dot..].contains(&b' ') => dot,
        _ => return name.len(),
    };
    let (stem, ext) = name.split_at(dot);
    let packed = PACKED.iter().any(|p| ext.eq_ignore_ascii_case(p.as_bytes()));
    match stem.len().checked_sub(TAR.len()) {
        Some(tar) if packed && tar > 0 && stem[tar..].eq_ignore_ascii_case(TAR) => tar,
        _ => dot,
    }
}

/// File name `name` without its extension, split as [`numbered`] splits it.
pub fn stem(name: &str) -> &str {
    &name[..ext_at(name.as_bytes())]
}

/// [`numbered`] by [`paren`], or for a `folder`, whose name has no extension, at its end:
/// `photos.2024` -> `photos.2024 (2)`.
pub fn numbered_as(name: &OsStr, folder: bool) -> impl Iterator<Item = OsString> {
    let at = match folder {
        true => name.len(),
        false => ext_at(name.as_encoded_bytes()),
    };
    numbered_at(name, at, paren, NAME_MAX)
}

/// `mark(n)` goes in at byte `at`, and the stem before it is cut so the whole fits `max` bytes.
fn numbered_at(
    name: &OsStr,
    at: usize,
    mark: impl Fn(u64) -> String,
    max: usize,
) -> impl Iterator<Item = OsString> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let (stem, ext) = name.as_bytes().split_at(at);
    let (stem, ext) = (stem.to_vec(), ext.to_vec());
    let marked = move |mark: &str| {
        let room = max.saturating_sub(mark.len() + ext.len());
        let mut out = cut(&stem, room).to_vec();
        out.extend_from_slice(mark.as_bytes());
        out.extend_from_slice(&ext);
        OsString::from_vec(out)
    };
    (1..).map(move |n| match n {
        1 => marked(""),
        n => marked(&mark(n)),
    })
}

pub fn paren(n: u64) -> String {
    format!(" ({n})")
}

/// Whether `mark` is a [`paren`] of 2 or more.
pub(crate) fn is_paren(mark: &str) -> bool {
    let n = (mark.strip_prefix(" (")).and_then(|m| m.strip_suffix(')'));
    n.and_then(|n| n.parse().ok()).is_some_and(|n| n >= 2 && paren(n) == mark)
}

/// The first of `name`, `name (2)`... that is not `taken`.
pub fn first_free(name: &OsStr, taken: impl Fn(&OsStr) -> bool) -> OsString {
    numbered(name, paren).find(|c| !taken(c)).unwrap_or_else(|| name.to_owned())
}

/// [`first_free`] past `existing`: `Copy of a.txt` -> `Copy of a (2).txt`.
pub fn unique_name(base: &str, existing: &[String]) -> String {
    first_free(OsStr::new(base), |c| existing.iter().any(|e| OsStr::new(e) == c))
        .to_string_lossy()
        .into_owned()
}

/// Without a number: [`numbered_as`] gives it one where it is taken.
pub fn copy_name(name: &OsStr) -> OsString {
    let mut copy = OsString::from("Copy of ");
    copy.push(name);
    copy
}

/// `existing` holds file names, so a label whose `<label>.desktop` is taken counts as taken.
pub fn shortcut_name(name: &str, existing: &[String]) -> String {
    let label = |n: &str| {
        crate::apps::DesktopId::from_file_name(n).map_or_else(|| n.to_string(), |d| d.stem().into())
    };
    let taken: Vec<String> = existing.iter().map(|e| label(e)).collect();
    unique_name(&format!("Shortcut to {}", label(name)), &taken)
}

/// `[folders] hide_extensions` in config.toml, for Explorer, the desktop and the file dialogs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Extensions {
    Hide,
    #[default]
    Show,
}

impl Extensions {
    pub fn hidden(hide: bool) -> Extensions {
        if hide { Extensions::Hide } else { Extensions::Show }
    }
}

/// A file's label under `shown`. [`Extensions::Hide`] hides the last extension of a registered
/// type, but not one that is the whole name (`.txt`), or whose rest ends in a known extension too,
/// so `report.pdf.sh` never reads as `report.pdf`. `.desktop` always shows: a trusted launcher is
/// labelled by its `Name=`, and an untrusted one must not pass for another type. So does
/// `.AppImage`, a program that wears the icon it brings.
pub fn label_for(file_name: &str, globs: &MimeDb, shown: Extensions) -> String {
    let hidden = hidden_ext(file_name, globs, shown).len();
    file_name[..file_name.len() - hidden].to_string()
}

/// What [`label_for`] leaves off `file_name`: `.pdf`, or nothing.
pub fn hidden_ext<'a>(file_name: &'a str, globs: &MimeDb, shown: Extensions) -> &'a str {
    let path = Path::new(file_name);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let always = ext == "desktop" || ext.eq_ignore_ascii_case("appimage");
    let hides = shown == Extensions::Hide && !always && apps::mime_of_in(globs, path).is_some();
    let rest = Path::new(stem);
    let poses = rest.extension().is_some() && apps::mime_of_in(globs, rest).is_some();
    if ext.is_empty() || stem.is_empty() || !hides || poses {
        return "";
    }
    &file_name[stem.len()..]
}

/// Outside `text` (a drive's label) as one UI line of at most `max` characters, only what is
/// [`Visible`](reprisekit::text::Visible) in it: no bidi marks, zero widths, tags or line breaks.
pub fn shown_line(text: &str, max: usize) -> String {
    let mut visible = reprisekit::text::Visible::default();
    text.chars().flat_map(|c| visible.take(c)).take(max).collect()
}

/// Outside `text` as a name in a sentence or row of ours: at most 60 characters.
pub fn said_name(text: &str) -> String {
    reprisekit::elide::shorten(shown_line(text, usize::MAX), 60)
}

/// The ends of a list of app names for a message that picks its wording by `count`: `one` is
/// the only name, `rest` the names before `last`, comma separated.
pub struct Who {
    pub count: usize,
    pub one: String,
    pub rest: String,
    pub last: String,
}

impl Who {
    pub fn of(apps: &[String]) -> Who {
        let (rest, last) = match apps {
            [rest @ .., last] => (rest.join(", "), last.clone()),
            [] => Default::default(),
        };
        Who { count: apps.len(), one: apps.first().cloned().unwrap_or_default(), rest, last }
    }
}

pub use reprisekit::text::invisible;

/// The vendor and name that `d` gives itself, else "Thunderbolt device".
pub fn thunderbolt_label(d: &reprisebus::bolt::Device) -> String {
    let own = crate::udisks::own_name;
    let shown =
        reprisebus::bolt::Device { name: own(&d.name), vendor: own(&d.vendor), ..d.clone() };
    shown.label_or(&reprisekit::kit_tr!("thunderbolt-device"))
}

pub fn new_folder_name(existing: &[String]) -> String {
    unique_name("New Folder", existing)
}

pub fn new_text_document_name(existing: &[String]) -> String {
    unique_name("New Text Document.txt", existing)
}

pub fn new_compressed_folder_name(existing: &[String]) -> String {
    unique_name("New Compressed (zipped) Folder.zip", existing)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Cancel,
    Rename(String),
    Refuse(String),
}

/// A name already in the folder is refused rather than overwritten.
pub fn verdict(old: &str, typed: &str, existing: &[String]) -> Verdict {
    let whole = typed;
    let typed = typed.trim();
    if typed.is_empty() || typed == old || whole == old {
        return Verdict::Cancel;
    }
    if typed.contains('/') {
        return Verdict::Refuse(tr!("rename-slash"));
    }
    // `rename` would refuse `.` and `..` with a bare errno, so they get the box's wording.
    if typed == "." || typed == ".." {
        return Verdict::Refuse(tr!("rename-invalid", old = old));
    }
    if existing.iter().any(|e| e == typed) {
        return Verdict::Refuse(taken_text(old));
    }
    Verdict::Rename(typed.to_string())
}

/// What a file's new name does to the ending that says its type ([`ending`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ending {
    /// The type stays, or the old name had none.
    Stays,
    /// The new name has no ending ("Beach", "Letter v1.2"): it with the old one put on.
    PutOn(String),
    /// The old ending, which the new name drops or swaps for another type's or an unknown one.
    Changes(String),
}

/// What renaming `old` to `typed` does to its type. An ending holds a letter and no space. A known
/// one goes only by an answer ([`Ending::Changes`]) or by more typed behind the whole old name
/// ("log.txt.1"); a name without one gets the old, except the old name's bare stem, which asks to
/// take it off. A text file also takes a name that is a text type as a whole ("Makefile"), and
/// plain text one that starts with a dot (".gitignore").
pub fn ending(old: &str, typed: &str, globs: &MimeDb) -> Ending {
    let typed = typed.trim();
    // Not names at all: [`verdict`] says so.
    if matches!(typed, "" | "." | "..") {
        return Ending::Stays;
    }
    let ext = |name: &str| {
        let ext = &name[ext_at(name.as_bytes())..];
        let says_a_type = ext.chars().any(char::is_alphabetic);
        says_a_type.then(|| ext.to_string())
    };
    let kind = |ext: &str| globs.mime_of_name(&format!("x{ext}"));
    let Some(was) = ext(old) else {
        return Ending::Stays;
    };
    let was_kind = kind(&was);
    let behind_all = typed.strip_prefix(old).is_some_and(|rest| rest.starts_with('.'));
    if was_kind.is_none() || behind_all {
        return Ending::Stays;
    }
    let now = ext(typed);
    let whole = globs.mime_of_name(typed);
    let text = |kind: &Option<String>| kind.as_ref().is_some_and(|k| k.starts_with("text/"));
    let says_itself = whole != now.as_deref().and_then(kind) && text(&whole) && text(&was_kind);
    if says_itself || typed.starts_with('.') && was_kind.as_deref() == Some("text/plain") {
        return Ending::Stays;
    }
    match now {
        None if old.strip_suffix(was.as_str()) == Some(typed) => Ending::Changes(was),
        None => Ending::PutOn(format!("{typed}{was}")),
        Some(now) if kind(&now) == was_kind => Ending::Stays,
        Some(_) => Ending::Changes(was),
    }
}

/// The question before a file whose name ended in `ending` takes `name` ([`Ending::Changes`]).
pub fn new_ending_text(name: &str, ending: &str) -> String {
    tr!("rename-new-ending", name = name, ending = ending)
}

/// The refusal of [`Ending::Changes`] where nothing can ask.
pub fn other_type_text(old: &str, name: &str, ending: &str) -> String {
    tr!("rename-other-type", old = old, name = name, ending = ending)
}

pub fn taken_text(old: &str) -> String {
    tr!("rename-taken", old = old)
}

/// Whether a rename failed over the new name, so that another may do.
pub fn name_refused(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::InvalidFilename)
}

/// A name taken since [`verdict`] looked, which `move_to_free` refuses, reads as a listed one.
pub fn failed_text(old: &str, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::AlreadyExists {
        taken_text(old)
    } else {
        tr!("rename-failed", old = old, why = reprisekit::ioerr::why(e).as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shown_line_drops_zero_widths_tags_soft_hyphens_and_line_separators() {
        let label = "\u{feff}Ho\u{200b}me\u{2028}Di\u{00ad}sk\u{2060}\u{e0041}\u{2029}";
        assert_eq!(shown_line(label, 32), "HomeDisk");
        assert_eq!(shown_line("Caf\u{e9} \u{1f4be}", 32), "Caf\u{e9} \u{1f4be}");
    }

    #[test]
    fn a_joiner_stays_only_between_two_emoji() {
        for (text, shown) in [
            ("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}", None),
            ("\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}", None),
            ("\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}", None),
            ("Bob\u{200d}\u{1f468}", Some("Bob\u{1f468}")),
            ("\u{1f468}\u{200d}Bob", Some("\u{1f468}Bob")),
            ("\u{1f468}\u{200d}\u{200b}\u{1f469}\u{200d}", Some("\u{1f468}\u{1f469}")),
            ("pay\u{200d}pal\u{fe0f}\u{200d}1\u{200d}2", Some("paypal\u{fe0f}12")),
        ] {
            assert_eq!(shown_line(text, 32), shown.unwrap_or(text), "{text:?}");
        }
    }

    #[test]
    fn a_thunderbolt_device_is_labelled_by_the_text_that_shows() {
        let label = |vendor: &str, name: &str| {
            thunderbolt_label(&reprisebus::bolt::Device {
                path: String::new(),
                uid: String::new(),
                name: name.into(),
                vendor: vendor.into(),
                status: reprisebus::bolt::Status::Connected,
                stored: false,
                auto: false,
            })
        };
        assert_eq!(label("Ac\u{202e}me\n", "Do\u{200b}ck"), "Acme Dock");
        assert_eq!(label("", "\u{200b}"), "Thunderbolt device");
        assert_eq!(label("", &"x".repeat(200)), "x".repeat(40));
    }

    #[test]
    fn a_dot_in_the_text_of_a_new_name_leaves_the_file_its_ending() {
        let globs =
            MimeDb::parse(["50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n50:image/png:*.png\n\
             50:application/x-compressed-tar:*.tar.gz\n50:text/plain:*.txt\n50:text/troff:*.1\n\
             50:text/x-makefile:makefile\n50:text/x-dockerfile:dockerfile\n\
             50:text/x-python:*.py\n50:application/x-trash:*%\n"]);
        let ends = |old: &str, typed: &str| ending(old, typed, &globs);
        let put_on = |name: &str| Ending::PutOn(name.to_string());
        let changes = |old: &str| Ending::Changes(old.to_string());
        let beach = put_on("Beach at St. Ives.jpg");
        assert_eq!(ends("Beach 1.jpg", " Beach at St. Ives "), beach);
        assert_eq!(ends("a.JPG", "Trip v1.2"), put_on("Trip v1.2.JPG"));
        assert_eq!(ends("a.jpg", "Dr."), put_on("Dr..jpg"));
        assert_eq!(ends("s.tar.gz", "s no. 2"), put_on("s no. 2.tar.gz"));
        assert_eq!(ends("Beach 1.jpg", "Beach"), put_on("Beach.jpg"));
        assert_eq!(ends("a.jpg", ".hidden"), put_on(".hidden.jpg"));
        for (old, typed) in [
            ("a.jpg", "b.JPEG"),
            ("a.jpg", ""),
            ("a.jpg", ".."),
            ("log.txt", "log.txt.1"),
            ("log.txt", "log.txt.bak"),
            ("a.v2", "a.v3"),
            ("Beach", "St. Ives"),
            ("Tale 1.1", "Tale 1.22"),
            ("New Text Document.txt", ".gitignore"),
            ("New Text Document.txt", ".env.local"),
            ("New Text Document.txt", "Makefile"),
            ("Makefile.txt", "Makefile"),
            ("a.py", "Dockerfile"),
        ] {
            assert_eq!(ends(old, typed), Ending::Stays, "{old} to {typed}");
        }
        assert_eq!(ends("Sun.png", "Sun.txt"), changes(".png"));
        assert_eq!(ends("Beach.jpg", "St.Ives"), changes(".jpg"));
        assert_eq!(ends("Sun.png", "Sun"), changes(".png"), "asked, not lost");
        assert_eq!(ends("s.tar.gz", "s"), changes(".tar.gz"));
        assert_eq!(ends("a.txt", "a.py"), changes(".txt"));
        assert_eq!(ends("a.txt", "100%"), put_on("100%.txt"));
        assert_eq!(ends("a.jpg", "Makefile"), put_on("Makefile.jpg"));
    }

    #[test]
    fn a_compressed_tar_keeps_both_parts_of_its_extension() {
        let second = |name: &str| {
            let name = numbered(OsStr::new(name), paren).nth(1).expect("a second name");
            name.into_string().expect("UTF-8")
        };
        assert_eq!(second("s1.tar.gz"), "s1 (2).tar.gz");
        assert_eq!(second("s1.TAR.Zst"), "s1 (2).TAR.Zst");
        assert_eq!(second("s1.v2.tar.xz"), "s1.v2 (2).tar.xz");
        assert_eq!(second("s1.tar"), "s1 (2).tar");
        assert_eq!(second("notes.tar.txt"), "notes.tar (2).txt");
        assert_eq!(second("star.gz"), "star (2).gz");
        assert_eq!(second(".tar.gz"), ".tar (2).gz", "a dot file has no stem to number");
    }

    #[test]
    fn copy_and_numbered_names_of_a_long_name_fit_255_bytes_on_a_character_boundary() {
        for (name, ext) in [
            ("a".repeat(251) + ".txt", ".txt"),
            ("日".repeat(83) + ".txt", ".txt"),
            ("é".repeat(127), ""),
        ] {
            let copies: Vec<_> = numbered_as(&copy_name(name.as_ref()), false)
                .take(2)
                .map(|n| n.into_string().expect("cut on a character boundary"))
                .collect();
            for (copy, end) in copies.iter().zip([ext.into(), format!(" (2){ext}")]) {
                assert!(copy.len() <= 255, "{} bytes", copy.len());
                assert!(copy.starts_with("Copy of ") && copy.ends_with(&end), "{copy}");
            }
            let numbered: Vec<_> = numbered(OsStr::new(&name), paren).take(2).collect();
            assert_eq!(numbered[0], OsStr::new(&name));
            let marked = numbered[1].to_str().expect("UTF-8");
            assert!(marked.len() <= 255, "{} bytes", marked.len());
            assert!(marked.ends_with(&format!(" (2){ext}")), "{marked}");
        }
    }

    #[test]
    fn a_long_latin1_name_loses_at_most_3_bytes_past_the_cut() {
        use std::os::unix::ffi::OsStrExt;
        let name = OsStr::from_bytes(&[0xB0; 300]);
        let marked = numbered(name, paren).nth(1).expect("a second name");
        assert_eq!(marked.len(), 255 - 3, "{} bytes", marked.len());
        assert!(marked.as_bytes().ends_with(b" (2)"));
    }

    #[test]
    fn shortcut_names_number_past_existing_ones() {
        let none: Vec<String> = vec![];
        assert_eq!(shortcut_name("Firefox", &none), "Shortcut to Firefox");
        assert_eq!(shortcut_name("firefox.desktop", &none), "Shortcut to firefox");
        assert_eq!(
            shortcut_name("a.txt", &["Shortcut to a.txt.desktop".into()]),
            "Shortcut to a (2).txt"
        );
    }

    #[test]
    fn a_label_hides_a_known_extension_unless_what_is_left_ends_in_another() {
        let globs =
            MimeDb::parse(["50:application/pdf:*.pdf\n50:application/x-shellscript:*.sh\n\
             50:application/x-desktop:*.desktop\n50:text/x-readme:README*\n50:text/plain:*.txt\n\
             50:application/gzip:*.gz\n"]);
        for (name, label, what) in [
            ("New Text Document.txt", "New Text Document", "a known extension"),
            ("a.tar.gz", "a.tar", "the last one alone"),
            ("notes.foo", "notes.foo", "an unknown extension"),
            ("README", "README", "no extension"),
            ("foo.", "foo.", "a dot at the end"),
            (".txt", ".txt", "nothing before the dot"),
            ("report.pdf.sh", "report.pdf.sh", "another known extension is left"),
            ("report.pdf.desktop", "report.pdf.desktop", "another known extension is left"),
            ("report.pdf", "report", "a known extension"),
            ("v1.2 notes.txt", "v1.2 notes", "a dot that starts no extension"),
            ("README.txt", "README", "a glob that is no extension"),
            ("app.desktop", "app.desktop", "a launcher always shows its own"),
            (".desktop", ".desktop", "nothing before the dot"),
        ] {
            assert_eq!(label_for(name, &globs, Extensions::Hide), label, "{name}: {what}");
            assert_eq!(label_for(name, &globs, Extensions::Show), name);
        }
    }

    #[test]
    fn hide_never_hides_desktop_or_appimage() {
        let globs = MimeDb::parse([
            "50:application/x-desktop:*.desktop\n50:application/vnd.appimage:*.appimage\n",
        ]);
        for name in [
            "Invoice.AppImage",
            "invoice.appimage",
            "app.desktop",
            "invoice.pdf .desktop",
            "invoice.pdf\u{a0}.desktop",
        ] {
            assert_eq!(label_for(name, &globs, Extensions::Hide), name);
        }
    }

    #[test]
    fn a_new_name_numbers_duplicates() {
        let taken = ["New Folder", "New Folder (2)", "New Text Document.txt", "Other"];
        let taken = taken.map(str::to_string);
        for (taken, folder, text) in [
            (&taken[..0], "New Folder", "New Text Document.txt"),
            (&taken[..1], "New Folder (2)", "New Text Document.txt"),
            (&taken[..], "New Folder (3)", "New Text Document (2).txt"),
        ] {
            assert_eq!(new_folder_name(taken), folder);
            assert_eq!(new_text_document_name(taken), text);
        }
    }

    #[test]
    fn empty_and_unchanged_names_just_close_the_box() {
        let none: Vec<String> = vec![];
        assert_eq!(verdict("a.txt", "", &none), Verdict::Cancel);
        assert_eq!(verdict("a.txt", "   ", &none), Verdict::Cancel);
        assert_eq!(verdict("a.txt", "a.txt", &none), Verdict::Cancel);
        // The trim runs before the comparison, so trailing space is not a change.
        assert_eq!(verdict("a.txt", "a.txt  ", &none), Verdict::Cancel);
        assert_eq!(verdict(" a.txt", " a.txt", &none), Verdict::Cancel);
    }

    #[test]
    fn a_separator_is_refused_by_name() {
        assert_eq!(
            verdict("a.txt", "a/b.txt", &[]),
            Verdict::Refuse("A file name cannot contain the character '/'.".into())
        );
    }

    #[test]
    fn the_dot_entries_are_refused_rather_than_handed_to_rename() {
        let existing = vec!["a.txt".to_string()];
        for bad in [".", "..", "  ..  "] {
            assert_eq!(
                verdict("a.txt", bad, &existing),
                Verdict::Refuse(
                    "Cannot rename a.txt: The file name you specified is not valid \
                     or too long."
                        .to_string()
                ),
                "{bad}"
            );
        }
        assert_eq!(verdict("a.txt", ".hidden", &existing), Verdict::Rename(".hidden".to_string()));
        assert_eq!(verdict("a.txt", "...", &existing), Verdict::Rename("...".to_string()));
    }

    #[test]
    fn a_name_the_folder_already_holds_is_refused() {
        let existing = vec!["a.txt".to_string(), "b.txt".to_string()];
        assert_eq!(
            verdict("a.txt", "b.txt", &existing),
            Verdict::Refuse(
                "Cannot rename a.txt: A file with the name you specified already \
                 exists. Specify a different file name."
                    .to_string()
            )
        );
        assert_eq!(verdict("a.txt", "c.txt", &existing), Verdict::Rename("c.txt".to_string()));
    }
}
