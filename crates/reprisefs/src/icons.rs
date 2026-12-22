use crate::listing::Item;
use crate::mimetree::MimeTree;
use std::path::{Path, PathBuf};

pub fn icon_for_file(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "svg" | "webp" | "tif" | "tiff" | "jxl"
        | "avif" => "image-x-generic",
        "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus" => "audio-x-generic",
        "mp4" | "mkv" | "avi" | "webm" | "mov" => "video-x-generic",
        "pdf" => "application-pdf",
        "zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "rar" => "package-x-generic",
        "html" | "htm" => "text-html",
        _ => "text-x-generic",
    }
}

/// [`icon_for_file`] for an icon Reprise draws itself: a text file wears `text-plain`, which
/// Reprise's icon cache always draws. A file other programs read (`Icon=`) keeps
/// [`icon_for_file`]'s names, which every theme carries.
pub fn drawn_icon_for_file(path: &Path) -> &'static str {
    match icon_for_file(path) {
        "text-x-generic"
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("txt")) =>
        {
            "text-plain"
        }
        name => name,
    }
}

/// Theme icon names for a MIME type, best first: the type, a text type's text parents
/// (shared-mime-info's subclasses, see [`icons_for_mime_in`]), then the media type's generic
/// icon. `None` gives the generic document.
pub fn icons_for_mime(mime: Option<&str>) -> Vec<String> {
    icons_for_mime_in(&MimeTree::shared(), mime)
}

/// [`icons_for_mime`] with `tree`: each type by its freedesktop name, then the legacy
/// `gnome-mime-` spelling older themes carry. The type comes as given first (some themes keep a
/// glob's mixed case, `…macroEnabled.12`), then lower-cased. Only `text/*` walks [`MimeTree::lineage`], and only
/// its text parents: elsewhere a parent names a container or a program (`.docx` is a zip, a Perl
/// script an executable), so a type the theme lacks falls to its media's generic icon.
pub fn icons_for_mime_in(tree: &MimeTree, mime: Option<&str>) -> Vec<String> {
    let Some(mime) = mime else {
        return vec!["text-x-generic".into()];
    };
    let given = mime;
    let mime = mime.to_ascii_lowercase();
    let media = mime.split('/').next().unwrap_or("text");
    let generic = media_of(&mime).icon().to_string();
    let mut chain = vec![given.to_string()];
    if media == "text" {
        chain.extend(
            tree.lineage(&mime)
                .into_iter()
                .filter(|m| m.starts_with("text/")),
        );
    } else if given != mime {
        chain.push(mime.clone());
    }
    chain.dedup();
    let mut out = Vec::new();
    for m in chain {
        let flat = m.replace('/', "-");
        let legacy = format!("gnome-mime-{flat}");
        out.extend([flat, legacy]);
    }
    out.push(generic);
    out
}

/// The broad sort of a type: its generic icon, and the kind a search narrows to
/// ([`crate::search::Kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Image,
    Audio,
    Video,
    Font,
    /// An archive or a compressed file.
    Package,
    /// Everything else, drawn as a document.
    Text,
}

impl Media {
    pub fn icon(self) -> &'static str {
        match self {
            Media::Image => "image-x-generic",
            Media::Audio => "audio-x-generic",
            Media::Video => "video-x-generic",
            Media::Font => "font-x-generic",
            Media::Package => "package-x-generic",
            Media::Text => "text-x-generic",
        }
    }
}

/// The [`Media`] of a MIME type, in any case.
pub fn media_of(mime: &str) -> Media {
    let mime = mime.to_ascii_lowercase();
    match mime.split('/').next().unwrap_or("text") {
        "image" => Media::Image,
        "audio" => Media::Audio,
        "video" => Media::Video,
        "font" => Media::Font,
        "application"
            if mime.contains("zip") || mime.contains("tar") || mime.contains("compress") =>
        {
            Media::Package
        }
        _ => Media::Text,
    }
}

/// The name to draw a file with given a theme that answers `has`: the first of [`icons_for_mime`]'s
/// chain the theme carries, else the extension's name from [`icon_for_file`], else the chain's
/// last.
pub fn pick_icon(mime: Option<&str>, path: &Path, has: &dyn Fn(&str) -> bool) -> String {
    let chain = icons_for_mime(mime);
    if let Some(name) = chain.iter().find(|n| has(n)) {
        return name.clone();
    }
    let by_ext = drawn_icon_for_file(path);
    if has(by_ext) {
        return by_ext.to_string();
    }
    chain
        .last()
        .cloned()
        .unwrap_or_else(|| "text-x-generic".to_string())
}

/// The names a program file ([`crate::program::is_program`]) wears, best first: it runs when opened.
const PROGRAM_ICONS: [&str; 2] = [
    "application-x-executable",
    "gnome-mime-application-x-executable",
];

/// [`pick_icon`] for a program file: the first of [`PROGRAM_ICONS`] the theme carries, else its type's icon.
pub fn pick_program_icon(mime: Option<&str>, path: &Path, has: &dyn Fn(&str) -> bool) -> String {
    match PROGRAM_ICONS.iter().find(|n| has(n)) {
        Some(n) => n.to_string(),
        None => pick_icon(mime, path, has),
    }
}

/// The theme icon name a listing gives `it`: a shortcut's own icon, a folder's `.directory` icon (a
/// theme name `has` answers for, or an image path; [`own_icon`]), the folder `specials`
/// ([`crate::places::special_folders`]) and drive rows, a program's icon ([`pick_program_icon`]) for
/// a program or a launcher not allowed to launch yet, else [`pick_icon`] down the MIME chain.
pub fn item_icon(
    it: &Item,
    specials: &[(PathBuf, &'static str)],
    has: &dyn Fn(&str) -> bool,
) -> String {
    item_icon_with(it, own_icon(it).as_deref(), specials, has)
}

/// A folder row's own icon from its `.directory`. A drive row's or mount point's top is not read:
/// the mount may never answer, and a drive wears its drive icon.
pub fn own_icon(it: &Item) -> Option<String> {
    if crate::appimage::is(it) {
        return appimage_icon(it);
    }
    reads_own_look(it)
        .then(|| crate::meta::folder_icon(&it.path))
        .flatten()
}

fn appimage_icon(it: &Item) -> Option<String> {
    let file = crate::appimage::icon_file(&it.path)?;
    file.into_os_string().into_string().ok()
}

/// A folder row's own icon and picture ([`crate::meta::folder_look`]) or an AppImage's icon, read
/// as [`own_icon`] is.
pub fn own_look(it: &Item) -> (Option<String>, Option<PathBuf>) {
    if crate::appimage::is(it) {
        return (appimage_icon(it), None);
    }
    match reads_own_look(it) {
        true => crate::meta::folder_look(&it.path),
        false => (None, None),
    }
}

fn reads_own_look(it: &Item) -> bool {
    it.is_dir && it.shortcut.is_none() && it.drive.is_none() && !it.mount_root
}

/// [`item_icon`] with the item's own icon ([`own_look`]) read beforehand, so a host that
/// must not touch the file system can read it with the listing.
pub fn item_icon_with(
    it: &Item,
    own: Option<&str>,
    specials: &[(PathBuf, &'static str)],
    has: &dyn Fn(&str) -> bool,
) -> String {
    if let Some(sc) = &it.shortcut {
        return sc.icon().to_string();
    }
    if it.is_dir {
        if let Some(own) = own
            && can_wear(own, has)
        {
            return own.to_string();
        }
        for (dir, icon) in specials {
            if *dir == it.path {
                return icon.to_string();
            }
        }
        return it.drive.map_or("folder", |k| k.icon()).to_string();
    }
    if let Some(own) = own.filter(|_| crate::appimage::is(it)) {
        return own.to_string();
    }
    if it.program.is_some() || it.allow_launching {
        return pick_program_icon(it.mime.as_deref(), &it.path, has);
    }
    pick_icon(it.mime.as_deref(), &it.path, has)
}

/// Whether a folder's own icon `name` can be drawn: an image's path, or a name the theme carries
/// (`has`). Another file manager may have written one the current theme lacks.
pub fn can_wear(name: &str, has: &dyn Fn(&str) -> bool) -> bool {
    name.starts_with('/') || has(name)
}

/// The name an icon theme's `index.theme` text gives it in `locales` (`Name[xx]`, else `Name`,
/// else `id`), for a theme that holds icons: its `[Icon Theme]` lists `Directories` or
/// `ScaledDirectories`, as the icon loader reads them. None for one listing neither, such as a
/// cursor theme's.
pub fn icon_theme_name(index: &str, id: &str, locales: &[String]) -> Option<String> {
    let kv = reprisexdg::keyfile::group(index, "[Icon Theme]");
    let lists = |k: &str| {
        kv.get(k)
            .is_some_and(|v| v.split(',').any(|d| !d.trim().is_empty()))
    };
    if !lists("Directories") && !lists("ScaledDirectories") {
        return None;
    }
    let name = crate::apps::localized(&kv, "Name", locales).filter(|n| !n.is_empty());
    Some(name.unwrap_or(id).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::DriveKind;

    #[test]
    fn an_icon_theme_is_named_in_the_language_and_only_when_it_holds_icons() {
        let de = ["de_DE.UTF-8".to_string()];
        let index =
            "[Icon Theme]\nName=First\nName[de]=Gletscher\nName=Glacier\nDirectories=16x16/apps\n";
        let name = |text: &str, locales: &[String]| icon_theme_name(text, "glacier", locales);
        assert_eq!(
            name(index, &[]).as_deref(),
            Some("Glacier"),
            "the last Name wins"
        );
        assert_eq!(name(index, &de).as_deref(), Some("Gletscher"));
        assert_eq!(
            name("[Icon Theme]\nScaledDirectories=16x16@2/apps\n", &[]).as_deref(),
            Some("glacier"),
            "scaled folders alone hold icons; no Name shows the folder"
        );
        assert_eq!(
            name("[Icon Theme]\nInherits=Adwaita\n", &[]),
            None,
            "a cursor theme"
        );
        assert_eq!(name("[Icon Theme]\nDirectories=\n", &[]), None);
    }

    #[test]
    fn mime_icons_run_from_exact_to_generic() {
        let tree = MimeTree::default();
        let icons = |m| icons_for_mime_in(&tree, m);
        assert_eq!(
            icons(Some("text/plain")),
            ["text-plain", "gnome-mime-text-plain", "text-x-generic"]
        );
        let last = |m| icons(Some(m)).last().cloned();
        assert_eq!(
            last("application/zip").as_deref(),
            Some("package-x-generic")
        );
        assert_eq!(last("image/png").as_deref(), Some("image-x-generic"));
        assert_eq!(last("application/pdf").as_deref(), Some("text-x-generic"));
        assert_eq!(icons(None), ["text-x-generic"]);
    }

    #[test]
    fn only_a_text_subtype_falls_back_to_its_text_parents_before_the_generic() {
        let tree = MimeTree::parse(
            [""],
            [
                "text/x-todo-txt text/plain\nimage/svg+xml application/xml\n\
              application/x-perl application/x-executable\napplication/x-perl text/plain\n\
              application/vnd.oasis.opendocument.text application/zip\n",
            ],
        );
        assert_eq!(
            icons_for_mime_in(&tree, Some("application/x-perl")),
            [
                "application-x-perl",
                "gnome-mime-application-x-perl",
                "text-x-generic"
            ]
        );
        assert_eq!(
            icons_for_mime_in(&tree, Some("application/vnd.oasis.opendocument.text")),
            [
                "application-vnd.oasis.opendocument.text",
                "gnome-mime-application-vnd.oasis.opendocument.text",
                "text-x-generic"
            ]
        );
        assert_eq!(
            icons_for_mime_in(&tree, Some("text/x-todo-txt")),
            [
                "text-x-todo-txt",
                "gnome-mime-text-x-todo-txt",
                "text-plain",
                "gnome-mime-text-plain",
                "text-x-generic"
            ]
        );
        assert_eq!(
            icons_for_mime_in(&tree, Some("image/svg+xml")),
            [
                "image-svg+xml",
                "gnome-mime-image-svg+xml",
                "image-x-generic"
            ]
        );
    }

    #[test]
    fn a_text_subtype_the_theme_lacks_wears_the_text_icon() {
        let has = |n: &str| ["text-plain", "text-x-generic"].contains(&n);
        let todo = Path::new("/a/todo.txt");
        assert_eq!(pick_icon(Some("text/x-todo-txt"), todo, &has), "text-plain");
    }

    #[test]
    fn a_mixed_case_type_tries_its_own_spelling_before_the_lower_case_one() {
        let icons = icons_for_mime_in(
            &MimeTree::default(),
            Some("application/vnd.ms-word.document.macroEnabled.12"),
        );
        assert_eq!(
            icons[..3],
            [
                "application-vnd.ms-word.document.macroEnabled.12",
                "gnome-mime-application-vnd.ms-word.document.macroEnabled.12",
                "application-vnd.ms-word.document.macroenabled.12",
            ]
        );
        assert_eq!(icons.last().map(String::as_str), Some("text-x-generic"));
    }

    #[test]
    fn icon_for_file_goes_by_extension() {
        assert_eq!(icon_for_file(Path::new("/a/b.PNG")), "image-x-generic");
        assert_eq!(icon_for_file(Path::new("/a/b.jxl")), "image-x-generic");
        assert_eq!(icon_for_file(Path::new("/a/b.avif")), "image-x-generic");
        assert_eq!(icon_for_file(Path::new("/a/b")), "text-x-generic");
        assert_eq!(icon_for_file(Path::new("/a/b.TXT")), "text-x-generic");
        assert_eq!(drawn_icon_for_file(Path::new("/a/b.TXT")), "text-plain");
        assert_eq!(
            drawn_icon_for_file(Path::new("/a/b.pdf")),
            "application-pdf"
        );
    }

    #[test]
    fn pick_icon_walks_the_chain_past_what_the_theme_lacks() {
        let txt = Path::new("/a/notes.txt");
        let has = |n: &str| n == "gnome-mime-text-plain";
        assert_eq!(
            pick_icon(Some("text/plain"), txt, &has),
            "gnome-mime-text-plain"
        );
        let has = |n: &str| n == "text-x-generic";
        assert_eq!(pick_icon(Some("text/plain"), txt, &has), "text-x-generic");
        let has = |_: &str| true;
        assert_eq!(pick_icon(Some("text/plain"), txt, &has), "text-plain");
    }

    #[test]
    fn pick_icon_falls_back_to_the_generic_when_the_theme_has_nothing() {
        let none = |_: &str| false;
        assert_eq!(
            pick_icon(Some("image/png"), Path::new("/a/b.png"), &none),
            "image-x-generic"
        );
        assert_eq!(
            pick_icon(None, Path::new("/a/odd.zzzq"), &none),
            "text-x-generic"
        );
        assert_eq!(
            pick_icon(None, Path::new("/a/run.sh"), &|n: &str| n
                == "text-x-generic"),
            "text-x-generic"
        );
    }

    fn item(is_dir: bool, drive: Option<DriveKind>, mime: Option<&str>) -> Item {
        Item {
            name: "a".into(),
            path: PathBuf::from("/tmp/a"),
            is_dir,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 0,
            modified: None,
            mime: mime.map(str::to_string),
            kind: String::new(),
            describing: None,
            drive,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        }
    }

    #[test]
    fn a_listing_entry_picks_its_theme_icon_by_drive_then_mime() {
        let all = |_: &str| true;
        let icon = |it: &Item| item_icon(it, &[], &all);
        assert_eq!(icon(&item(true, None, None)), "folder");
        assert_eq!(
            icon(&item(true, Some(DriveKind::Local), None)),
            "drive-harddisk"
        );
        assert_eq!(
            icon(&item(true, Some(DriveKind::Optical), None)),
            "media-optical"
        );
        assert_eq!(icon(&item(false, None, Some("text/plain"))), "text-plain");
        assert_eq!(icon(&item(false, None, None)), "text-x-generic");
        let program = Item {
            program: Some(crate::program::Program::Script),
            ..item(false, None, Some("application/x-shellscript"))
        };
        assert_eq!(icon(&program), "application-x-executable");
        let unlaunched = Item {
            allow_launching: true,
            ..item(false, None, Some("application/x-desktop"))
        };
        assert_eq!(icon(&unlaunched), "application-x-executable");
        let lacks = |n: &str| n != "application-x-executable";
        assert_eq!(
            item_icon(&program, &[], &lacks),
            "gnome-mime-application-x-executable"
        );
    }

    #[test]
    fn an_appimage_wears_the_icon_read_from_it_and_a_generic_one_until_then() {
        let tool = Item {
            program: Some(crate::program::Program::Binary),
            ..item(false, None, Some(crate::appimage::MIME))
        };
        let icon = |it: &Item, own| item_icon_with(it, own, &[], &|_| true);
        assert_eq!(icon(&tool, Some("/cache/tool.png")), "/cache/tool.png");
        assert_eq!(icon(&tool, None), "application-x-executable");
        let text = item(false, None, Some("text/plain"));
        assert_eq!(icon(&text, Some("/cache/tool.png")), "text-plain");
    }

    #[test]
    fn a_folder_wears_its_own_icon() {
        let dir = tempfile::tempdir().unwrap();
        let it = Item {
            name: "Tunes".into(),
            path: dir.path().to_path_buf(),
            is_dir: true,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 0,
            modified: None,
            mime: None,
            kind: String::new(),
            describing: None,
            drive: None,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        let has = |n: &str| n == "folder-music";
        crate::meta::set_folder_icon(dir.path(), Some("folder-music")).unwrap();
        assert_eq!(item_icon(&it, &[], &has), "folder-music");
        crate::meta::set_folder_icon(dir.path(), Some("/art/cover.png")).unwrap();
        assert_eq!(item_icon(&it, &[], &has), "/art/cover.png");
        crate::meta::set_folder_icon(dir.path(), Some("no-such-icon")).unwrap();
        assert_eq!(item_icon(&it, &[], &has), "folder");
    }

    #[test]
    fn a_drive_wears_its_drive_icon_whatever_its_top_holds() {
        let dir = tempfile::tempdir().unwrap();
        crate::meta::set_folder_icon(dir.path(), Some("folder-music")).unwrap();
        let it = Item {
            name: "STICK".into(),
            path: dir.path().to_path_buf(),
            is_dir: true,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 0,
            modified: None,
            mime: None,
            kind: String::new(),
            describing: None,
            drive: Some(DriveKind::Removable),
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        let has = |n: &str| n == "folder-music";
        assert_eq!(item_icon(&it, &[], &has), DriveKind::Removable.icon());
    }

    #[test]
    fn a_mount_point_wears_the_folder_icon_whatever_its_top_holds() {
        let dir = tempfile::tempdir().unwrap();
        crate::meta::set_folder_icon(dir.path(), Some("folder-music")).unwrap();
        let it = Item {
            name: "remote".into(),
            path: dir.path().to_path_buf(),
            is_dir: true,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 0,
            modified: None,
            mime: None,
            kind: String::new(),
            describing: None,
            drive: None,
            mount_root: true,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        assert_eq!(
            own_icon(&it),
            None,
            "a mount point's .directory is not read"
        );
        let has = |n: &str| n == "folder-music";
        assert_eq!(item_icon(&it, &[], &has), "folder");
    }

    #[test]
    fn a_file_falls_past_the_names_the_theme_lacks() {
        let it = Item {
            name: "notes.txt".into(),
            path: PathBuf::from("/tmp/notes.txt"),
            is_dir: false,
            is_link: false,
            broken_link: false,
            exec: false,
            program: None,
            hidden: false,
            size: 0,
            modified: None,
            mime: Some("text/plain".into()),
            kind: "TXT File".into(),
            describing: None,
            drive: None,
            mount_root: false,
            takes_writes: false,
            has_password: false,
            allow_launching: false,
            changed: None,
            folder_sized: false,
            trashed: None,
            shortcut: None,
        };
        let themed = |n: &str| n != "text-plain";
        assert_eq!(item_icon(&it, &[], &themed), "gnome-mime-text-plain");
    }
}
