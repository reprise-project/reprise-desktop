//! Naming rules for files the shell creates, copies, shortcuts or renames:
//! numbered duplicates ("Copy of x", "New Folder (2)"), the label that hides a
//! known extension, and which typed names a rename takes.

use crate::apps::{self, MimeDb};
use reprisekit::tr;
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// The longest file name, in bytes, that Linux file systems take.
pub(crate) const NAME_MAX: usize = 255;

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

/// [`cut`] for a `str`.
pub(crate) fn cut_str(s: &str, max: usize) -> &str {
    &s[..cut(s.as_bytes(), max).len()]
}

/// `name`, then `name` with `mark(n)` before its extension for n = 2, 3...
/// The extension is [`ext_at`]'s: `a.txt` -> `a (2).txt`, `Mr. Smith` -> `Mr. Smith (2)`.
/// Works on bytes, so a non-UTF-8 name keeps them. Each name fits 255 bytes
/// when its extension and mark leave room, its stem cut short on a character
/// boundary if need be.
pub fn numbered(name: &OsStr, mark: impl Fn(u64) -> String) -> impl Iterator<Item = OsString> {
    numbered_within(name, mark, NAME_MAX)
}

/// [`numbered`] with each name cut to `max` bytes.
pub(crate) fn numbered_within(
    name: &OsStr,
    mark: impl Fn(u64) -> String,
    max: usize,
) -> impl Iterator<Item = OsString> {
    use std::os::unix::ffi::OsStrExt;
    numbered_at(name, ext_at(name.as_bytes()), mark, max)
}

/// Where the extension of file name `name` starts, its length without one: at the last dot, unless
/// that dot starts the name or a space follows it, or at the `.tar` before a compressed tar's
/// (`a.tar.gz`), whose two parts say its type together.
pub(crate) fn ext_at(name: &[u8]) -> usize {
    const TAR: &[u8] = b".tar";
    const PACKED: [&str; 10] = [
        ".gz", ".bz2", ".xz", ".zst", ".lz", ".lz4", ".lzma", ".lzo", ".br", ".Z",
    ];
    let dot = match name.iter().rposition(|&b| b == b'.') {
        Some(dot) if dot > 0 && !name[dot..].contains(&b' ') => dot,
        _ => return name.len(),
    };
    let (stem, ext) = name.split_at(dot);
    let packed = PACKED
        .iter()
        .any(|p| ext.eq_ignore_ascii_case(p.as_bytes()));
    match stem.len().checked_sub(TAR.len()) {
        Some(tar) if packed && tar > 0 && stem[tar..].eq_ignore_ascii_case(TAR) => tar,
        _ => dot,
    }
}

/// File name `name` without its extension, split as [`numbered`] splits it.
pub fn stem(name: &str) -> &str {
    &name[..ext_at(name.as_bytes())]
}

/// [`numbered`] for a folder, whose name has no extension: `photos.2024` -> `photos.2024 (2)`.
pub fn numbered_folder(
    name: &OsStr,
    mark: impl Fn(u64) -> String,
) -> impl Iterator<Item = OsString> {
    numbered_at(name, name.len(), mark, NAME_MAX)
}

/// `stem`, then `stem (2)` and on, for names that share it: each is cut so that it fits with the
/// `longest` bytes one of them has behind it.
pub(crate) fn numbered_stem(stem: &[u8], longest: usize) -> impl Iterator<Item = OsString> {
    use std::os::unix::ffi::OsStrExt;
    let room = NAME_MAX.saturating_sub(longest);
    numbered_at(OsStr::from_bytes(stem), stem.len(), paren, room)
}

/// `name`, then `name` with `mark(n)` inserted at byte `at` for n = 2, 3..., each with the stem
/// before `at` cut so the whole fits `max` bytes.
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
    n.and_then(|n| n.parse().ok())
        .is_some_and(|n| n >= 2 && paren(n) == mark)
}

/// The first of `name`, `name (2)`... that `taken` refuses.
pub fn first_free(name: &OsStr, taken: impl Fn(&OsStr) -> bool) -> OsString {
    numbered(name, paren)
        .find(|c| !taken(c))
        .unwrap_or_else(|| name.to_owned())
}

/// [`first_free`] past `existing`: `Copy of a.txt` -> `Copy of a (2).txt`.
pub fn unique_name(base: &str, existing: &[String]) -> String {
    first_free(OsStr::new(base), |c| {
        existing.iter().any(|e| OsStr::new(e) == c)
    })
    .to_string_lossy()
    .into_owned()
}

pub fn copy_name(name: &str, existing: &[String]) -> String {
    unique_name(&format!("Copy of {name}"), existing)
}

/// `existing` holds file names, so a label whose `<label>.desktop` is taken counts as taken.
pub fn shortcut_name(name: &str, existing: &[String]) -> String {
    let label = |n: &str| {
        crate::apps::DesktopId::from_file_name(n).map_or_else(|| n.to_string(), |d| d.stem().into())
    };
    let taken: Vec<String> = existing.iter().map(|e| label(e)).collect();
    unique_name(&format!("Shortcut to {}", label(name)), &taken)
}

/// Whether labels hide a known file type's extension: `[folders] hide_extensions` in config.toml,
/// read by Explorer and the desktop alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Extensions {
    /// Every registered file type's ([`label_for`]).
    Hide,
    #[default]
    Show,
}

impl Extensions {
    pub fn hidden(hide: bool) -> Extensions {
        if hide {
            Extensions::Hide
        } else {
            Extensions::Show
        }
    }
}

/// A file's label under `shown`. [`Extensions::Hide`] hides the extension of a registered
/// file type ("New Text Document" for `New Text Document.txt`) and keeps an unknown one
/// (`notes.foo`); a type is known when the shared-mime-info `globs` (`apps::mime_globs`) match.
/// Only the last extension goes (`a.tar.gz` -> `a.tar`), and a name that is all extension
/// (`.txt`) keeps it. A name whose rest itself ends in a known extension keeps the last one too,
/// so `report.pdf.sh` never reads as `report.pdf`. `.desktop` always shows: a launcher trusted to
/// run is labelled by its `Name=` instead, and an untrusted one must not pass for another type.
/// So does `.AppImage`, a program that wears the icon it brings.
pub fn label_for(file_name: &str, globs: &MimeDb, shown: Extensions) -> String {
    let path = Path::new(file_name);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let always = ext == "desktop" || ext.eq_ignore_ascii_case("appimage");
    let hides = shown == Extensions::Hide && !always && apps::mime_of_in(globs, path).is_some();
    let rest = Path::new(stem);
    let poses = rest.extension().is_some() && apps::mime_of_in(globs, rest).is_some();
    if ext.is_empty() || stem.is_empty() || !hides || poses {
        return file_name.to_string();
    }
    stem.to_string()
}

/// Outside `text` (a drive's label) as one UI line of at most `max` characters, without control
/// or format characters (bidi marks, zero widths, tags) or line breaks.
pub fn shown_line(text: &str, max: usize) -> String {
    text.chars()
        .filter(|&c| !c.is_control() && !invisible(c))
        .take(max)
        .collect()
}

pub use reprisekit::text::invisible;

/// `path` with `home` written `~`.
pub fn tilde(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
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

/// `/` and NUL are the only characters a name cannot hold; `.` and `..` are
/// refused; a name already in the folder is refused rather than overwritten.
pub fn verdict(old: &str, typed: &str, existing: &[String]) -> Verdict {
    let typed = typed.trim();
    if typed.is_empty() || typed == old {
        return Verdict::Cancel;
    }
    if let Some(bad) = typed.chars().find(|&c| c == '/' || c == '\0') {
        let char = if bad == '/' { "/" } else { "nul" };
        return Verdict::Refuse(tr!("rename-bad-character", char = char));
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
    /// The new name has no ending ("Beach", "Beach at St. Ives", "Letter v1.2"): it with the old
    /// one put on.
    PutOn(String),
    /// The new name ends as another type, or as none that is known, or is the old one without its
    /// ending; the old ending.
    Changes(String),
}

/// What renaming file `old` to `typed` does to its type, by the shared-mime-info `globs`. An
/// ending holds a letter and no space. A known ending goes only by an answer ([`Ending::Changes`])
/// or by more typed behind the whole old name ("log.txt.1"): any other name without one gets the
/// old one, and typing just the old name's stem is how a person asks to take it off. A text file
/// also takes a name that is a text type as a whole ("Makefile"), and plain text one that starts
/// with a dot (".gitignore").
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
    let behind_all = typed
        .strip_prefix(old)
        .is_some_and(|rest| rest.starts_with('.'));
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

pub fn taken_text(old: &str) -> String {
    tr!("rename-taken", old = old)
}

/// A name free when [`verdict`] looked can be taken by the time the write
/// lands; `move_to_free` refuses it there, with the same wording as a listed name.
pub fn failed_text(old: &str, e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::AlreadyExists {
        taken_text(old)
    } else {
        tr!(
            "rename-failed",
            old = old,
            why = reprisekit::ioerr::why(e).as_str()
        )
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
    fn a_dot_in_the_text_of_a_new_name_leaves_the_file_its_ending() {
        let globs = MimeDb::parse([
            "50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n50:image/png:*.png\n\
             50:application/x-compressed-tar:*.tar.gz\n50:text/plain:*.txt\n50:text/troff:*.1\n\
             50:text/x-makefile:makefile\n50:text/x-dockerfile:dockerfile\n\
             50:text/x-python:*.py\n50:application/x-trash:*%\n",
        ]);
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
            let name = numbered(OsStr::new(name), paren)
                .nth(1)
                .expect("a second name");
            name.into_string().expect("UTF-8")
        };
        assert_eq!(second("s1.tar.gz"), "s1 (2).tar.gz");
        assert_eq!(second("s1.TAR.Zst"), "s1 (2).TAR.Zst");
        assert_eq!(second("s1.v2.tar.xz"), "s1.v2 (2).tar.xz");
        assert_eq!(second("s1.tar"), "s1 (2).tar");
        assert_eq!(second("notes.tar.txt"), "notes.tar (2).txt");
        assert_eq!(second("star.gz"), "star (2).gz");
        assert_eq!(
            second(".tar.gz"),
            ".tar (2).gz",
            "a dot file has no stem to number"
        );
        assert_eq!(
            copy_name("s1.tar.gz", &["Copy of s1.tar.gz".into()]),
            "Copy of s1 (2).tar.gz"
        );
    }

    #[test]
    fn copy_and_numbered_names_of_a_long_name_fit_255_bytes_on_a_character_boundary() {
        for (name, ext) in [
            ("a".repeat(251) + ".txt", ".txt"),
            ("日".repeat(83) + ".txt", ".txt"),
            ("é".repeat(127), ""),
        ] {
            let copy = copy_name(&name, &[]);
            assert!(copy.len() <= 255, "{} bytes", copy.len());
            assert!(
                copy.starts_with("Copy of ") && copy.ends_with(ext),
                "{copy}"
            );
            assert!(!copy.contains('\u{fffd}'), "{copy}");
            let second = copy_name(&name, std::slice::from_ref(&copy));
            assert!(second.len() <= 255, "{} bytes", second.len());
            assert!(second.ends_with(&format!(" (2){ext}")), "{second}");
            assert!(!second.contains('\u{fffd}'), "{second}");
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
    fn copy_and_shortcut_names_number_past_existing_ones() {
        let none: Vec<String> = vec![];
        assert_eq!(copy_name("a.txt", &none), "Copy of a.txt");
        assert_eq!(
            copy_name("a.txt", &["Copy of a.txt".into()]),
            "Copy of a (2).txt"
        );
        assert_eq!(
            copy_name("Reports", &["Copy of Reports".into()]),
            "Copy of Reports (2)"
        );
        assert_eq!(shortcut_name("Firefox", &none), "Shortcut to Firefox");
        assert_eq!(
            shortcut_name("firefox.desktop", &none),
            "Shortcut to firefox"
        );
        assert_eq!(
            shortcut_name("a.txt", &["Shortcut to a.txt.desktop".into()]),
            "Shortcut to a (2).txt"
        );
    }

    #[test]
    fn label_hides_a_known_extension() {
        let globs = MimeDb::parse(["50:text/plain:*.txt\n50:application/gzip:*.gz\n"]);
        let label = |name| label_for(name, &globs, Extensions::Hide);
        assert_eq!(label("New Text Document.txt"), "New Text Document");
        assert_eq!(label("a.tar.gz"), "a.tar");
        assert_eq!(label("notes.foo"), "notes.foo");
        assert_eq!(label("README"), "README");
        assert_eq!(label("foo."), "foo.");
        assert_eq!(label(".txt"), ".txt");
    }

    #[test]
    fn a_label_keeps_the_extension_when_what_is_left_ends_in_a_known_one() {
        let globs = MimeDb::parse([
            "50:application/pdf:*.pdf\n50:application/x-shellscript:*.sh\n\
             50:application/x-desktop:*.desktop\n50:text/x-readme:README*\n50:text/plain:*.txt\n",
        ]);
        for (name, shown, want) in [
            ("report.pdf.sh", Extensions::Hide, "report.pdf.sh"),
            ("report.pdf.desktop", Extensions::Hide, "report.pdf.desktop"),
            ("report.pdf", Extensions::Hide, "report"),
            ("v1.2 notes.txt", Extensions::Hide, "v1.2 notes"),
            ("README.txt", Extensions::Hide, "README"),
        ] {
            assert_eq!(
                label_for(name, &globs, shown),
                want,
                "{name} under {shown:?}"
            );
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
    fn show_hides_nothing() {
        let globs = MimeDb::parse(["50:text/plain:*.txt\n50:application/x-desktop:*.desktop\n"]);
        for name in ["report.txt", "app.desktop", ".desktop", "README"] {
            assert_eq!(label_for(name, &globs, Extensions::Show), name);
        }
    }

    #[test]
    fn extensions_show_by_default_and_follow_the_folders_flag() {
        assert_eq!(Extensions::default(), Extensions::Show);
        assert_eq!(Extensions::hidden(false), Extensions::Show);
        assert_eq!(Extensions::hidden(true), Extensions::Hide);
    }

    #[test]
    fn new_folder_name_numbers_duplicates() {
        assert_eq!(new_folder_name(&[]), "New Folder");
        assert_eq!(
            new_folder_name(&["New Folder".to_string()]),
            "New Folder (2)"
        );
        let taken = vec![
            "New Folder".to_string(),
            "New Folder (2)".to_string(),
            "Other".to_string(),
        ];
        assert_eq!(new_folder_name(&taken), "New Folder (3)");
    }

    #[test]
    fn new_text_document_name_numbers_duplicates() {
        assert_eq!(new_text_document_name(&[]), "New Text Document.txt");
        assert_eq!(
            new_text_document_name(&["New Text Document.txt".to_string()]),
            "New Text Document (2).txt"
        );
    }

    #[test]
    fn empty_and_unchanged_names_just_close_the_box() {
        let none: Vec<String> = vec![];
        assert_eq!(verdict("a.txt", "", &none), Verdict::Cancel);
        assert_eq!(verdict("a.txt", "   ", &none), Verdict::Cancel);
        assert_eq!(verdict("a.txt", "a.txt", &none), Verdict::Cancel);
        // The trim runs before the comparison, so trailing space is not a change.
        assert_eq!(verdict("a.txt", "a.txt  ", &none), Verdict::Cancel);
    }

    #[test]
    fn a_separator_or_a_null_is_refused_naming_the_character_typed() {
        let none: Vec<String> = vec![];
        let refused = |typed| verdict("a.txt", typed, &none);
        assert_eq!(
            refused("a/b.txt"),
            Verdict::Refuse("A file name cannot contain the character '/'.".into())
        );
        assert_eq!(
            refused("a\0b.txt"),
            Verdict::Refuse("A file name cannot contain the null character.".into())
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
        assert_eq!(
            verdict("a.txt", ".hidden", &existing),
            Verdict::Rename(".hidden".to_string())
        );
        assert_eq!(
            verdict("a.txt", "...", &existing),
            Verdict::Rename("...".to_string())
        );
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
        assert_eq!(
            verdict("a.txt", "c.txt", &existing),
            Verdict::Rename("c.txt".to_string())
        );
    }
}
