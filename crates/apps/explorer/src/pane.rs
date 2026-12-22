use crate::Explorer;
use crate::commands::Command;
use crate::place::Place;
use repriseapp::Ctx;
use reprisefs::netshare::Share;
use reprisefs::pins::{Pin, Target};
use reprisefs::props::Editor;
use reprisekit::controls::shellview::Mode;
use reprisekit::controls::taskpane::{Row, Section};
use reprisekit::tr;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct PaneRow {
    pub text: String,
    /// Theme names to try, best first; `chrome_icon_unread` falls back to
    /// Reprise's own picture when the theme has none.
    pub icons: Vec<&'static str>,
    /// [`Command::Nothing`] on a greyed row: `taskpane::click` refuses it.
    pub cmd: Command,
    pub enabled: bool,
    pub tip: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaneSection {
    pub title: String,
    pub rows: Vec<PaneRow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sel {
    None,
    File,
    Folder,
    /// Two or more, `folder` when one of them is a folder, which mail cannot attach.
    Many {
        folder: bool,
    },
}

const NEW_FOLDER: &[&str] = &["folder-new"];
const PUBLISH: &[&str] = &["web-browser"];
const SHARE: &[&str] = &["folder-remote"];
const RENAME: &[&str] = &["edit-rename", "document-properties"];
const MOVE: &[&str] = &["edit-cut", "go-jump"];
const COPY: &[&str] = &["edit-copy", "folder-copy"];
const MAIL: &[&str] = reprisefs::sendto::MAIL_ICONS;
const DELETE: &[&str] = &["edit-delete", "user-trash"];
const SYSINFO: &[&str] = &["computer"];
const PROGRAMS: &[&str] = &["system-software-install", "applications-other"];
const SETTINGS: &[&str] = &["preferences-system"];
const EMPTY_BIN: &[&str] = &["user-trash-full", "user-trash"];
const RESTORE: &[&str] = &["edit-undo"];
const FOLDER: &[&str] = &["folder"];
const SERVER: &[&str] = &["network-server", "folder-remote"];
const EXTRACT: &[&str] = &["archive-extract", "package-x-generic"];
const SLIDE_SHOW: &[&str] = &["view-presentation", "media-playback-start"];
const BACKGROUND: &[&str] = &["preferences-desktop-wallpaper", "user-desktop"];
const EDIT_PICTURE: &[&str] = &["image-x-generic"];
const PLAY_ALL: &[&str] = &["media-playback-start", "audio-x-generic"];

/// What Play all and Play selection play in a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plays {
    Songs,
    Videos,
}

impl Plays {
    /// The kind a folder [`in_roots`] of Music or Videos plays: with one of those inside the
    /// other the inner one's, Music's when they are one folder. None for any other place.
    pub fn of(roots: &Roots, place: &Place) -> Option<Plays> {
        let Place::Folder(dir) = place else {
            return None;
        };
        let (music, videos) = (
            root_depth(&roots.music, dir),
            root_depth(&roots.videos, dir),
        );
        match music.max(videos)? {
            deepest if music == Some(deepest) => Some(Plays::Songs),
            _ => Some(Plays::Videos),
        }
    }

    pub fn takes(self, mime: &str) -> bool {
        match self {
            Plays::Songs => reprisefs::media::is_audio(mime),
            Plays::Videos => reprisefs::media::is_video(mime),
        }
    }
}

/// What a music or videos folder's Music Tasks or Video Tasks offer ([`play_tasks`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayTasks {
    pub plays: Plays,
    /// The folder, or one below it, holds a file to play: Play all is live.
    pub any: bool,
    /// Two or more of them are picked: Play selection shows.
    pub picked: bool,
}

/// What a pictures folder's Picture Tasks offer ([`picture_tasks`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pictures {
    /// The folder holds a picture the Image Viewer opens: View as a slide show is live.
    pub any: bool,
    /// The one picked item gets Set as Desktop Background in its menu.
    pub background: bool,
    /// The one picked item is a picture Edit opens in Paint.
    pub edit: bool,
}

fn row(text: &str, icons: &[&'static str], cmd: Command, enabled: bool) -> PaneRow {
    PaneRow {
        text: text.to_string(),
        icons: icons.to_vec(),
        cmd,
        enabled,
        tip: None,
    }
}

fn dead(text: &str, icons: &[&'static str]) -> PaneRow {
    row(text, icons, Command::Nothing, false)
}

pub fn tasks(place: &Place, sel: Sel, count: usize) -> PaneSection {
    let (title, rows) = match place {
        Place::Computer => (
            tr!("pane-tasks-system-tasks"),
            vec![
                row(
                    &tr!("pane-tasks-view-system-information"),
                    SYSINFO,
                    Command::SystemInformation,
                    true,
                ),
                dead(&tr!("pane-tasks-add-or-remove-programs"), PROGRAMS),
                row(
                    &tr!("pane-tasks-change-a-setting"),
                    SETTINGS,
                    Command::Settings,
                    true,
                ),
            ],
        ),
        Place::Network(_) => (
            tr!("pane-tasks-network-tasks"),
            vec![row(
                &tr!("pane-tasks-connect-to-a-server"),
                SERVER,
                Command::ConnectToServer,
                true,
            )],
        ),
        Place::Archive(..) => (
            tr!("pane-tasks-folder-tasks"),
            vec![row(
                &tr!("pane-tasks-extract-all-files"),
                EXTRACT,
                Command::ExtractAll,
                true,
            )],
        ),
        Place::RecycleBin if count == 0 => (tr!("pane-tasks-recycle-bin-tasks"), Vec::new()),
        Place::RecycleBin => (
            tr!("pane-tasks-recycle-bin-tasks"),
            vec![
                row(
                    &tr!("pane-tasks-empty-the-recycle-bin"),
                    EMPTY_BIN,
                    Command::EmptyRecycleBin,
                    true,
                ),
                match sel {
                    Sel::None => row(
                        &tr!("pane-tasks-restore-all-items"),
                        RESTORE,
                        Command::Restore,
                        true,
                    ),
                    Sel::Many { .. } => row(
                        &tr!("pane-tasks-restore-the-selected-items"),
                        RESTORE,
                        Command::Restore,
                        true,
                    ),
                    _ => row(
                        &tr!("pane-tasks-restore-this-item"),
                        RESTORE,
                        Command::Restore,
                        true,
                    ),
                },
            ],
        ),
        _ => (tr!("pane-tasks-file-and-folder-tasks"), folder_tasks(sel)),
    };
    PaneSection {
        title: title.to_string(),
        rows,
    }
}

/// A pictures folder's group: View as a slide show, greyed without a picture, and for one picked
/// picture the item menu's Set as Desktop Background and Edit.
pub fn picture_tasks(p: Pictures) -> PaneSection {
    let mut rows = vec![row(
        &tr!("pane-picture-tasks-view-as-a-slide-show"),
        SLIDE_SHOW,
        Command::SlideShow,
        p.any,
    )];
    if p.background {
        rows.push(row(
            &tr!("pane-picture-tasks-set-as-desktop-background"),
            BACKGROUND,
            Command::SetBackground,
            true,
        ));
    }
    if p.edit {
        rows.push(row(
            &tr!("pane-picture-tasks-edit-this-picture"),
            EDIT_PICTURE,
            Command::Edit,
            true,
        ));
    }
    PaneSection {
        title: tr!("pane-picture-tasks"),
        rows,
    }
}

/// A music or videos folder's group: Play all, greyed without a file to play, and Play selection
/// while two or more are picked.
pub fn play_tasks(m: PlayTasks) -> PaneSection {
    let mut rows = vec![row(
        &tr!("pane-music-tasks-play-all"),
        PLAY_ALL,
        Command::PlayAll,
        m.any,
    )];
    if m.picked {
        rows.push(row(
            &tr!("pane-music-tasks-play-selection"),
            PLAY_ALL,
            Command::PlaySelection,
            true,
        ));
    }
    PaneSection {
        title: match m.plays {
            Plays::Songs => tr!("pane-music-tasks"),
            Plays::Videos => tr!("pane-video-tasks"),
        },
        rows,
    }
}

/// The user's Pictures, Music and Videos folders ([`special_roots`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roots {
    pub pictures: Vec<PathBuf>,
    pub music: Vec<PathBuf>,
    pub videos: Vec<PathBuf>,
}

impl Roots {
    pub fn of(specials: &[(PathBuf, &str)], canon: impl Fn(&Path) -> Option<PathBuf>) -> Roots {
        Roots {
            pictures: special_roots(specials, "folder-pictures", &canon),
            music: special_roots(specials, "folder-music", &canon),
            videos: special_roots(specials, "folder-videos", &canon),
        }
    }
}

/// The special folder among `specials` that wears `icon` (`folder-pictures`), as listed and as
/// `canon` resolves it, since a symlinked folder opens at its target. None when it is home
/// itself, as when the folder is turned off.
pub fn special_roots(
    specials: &[(PathBuf, &str)],
    icon: &str,
    canon: impl Fn(&Path) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    let find = |icon: &str| (specials.iter()).find(|(_, i)| *i == icon).map(|(p, _)| p);
    let Some(folder) = find(icon) else {
        return Vec::new();
    };
    let resolved = |p: &PathBuf| canon(p).unwrap_or_else(|| p.clone());
    let real = resolved(folder);
    if find("user-home").is_some_and(|h| h == folder || resolved(h) == real) {
        return Vec::new();
    }
    let mut roots = vec![folder.clone()];
    if real != *folder {
        roots.push(real);
    }
    roots
}

/// Whether `dir` is one of [`special_roots`] or below one.
pub fn in_roots(roots: &[PathBuf], dir: &Path) -> bool {
    root_depth(roots, dir).is_some()
}

/// How many path components deep the deepest of `roots` that holds `dir` is.
fn root_depth(roots: &[PathBuf], dir: &Path) -> Option<usize> {
    (roots.iter().filter(|r| dir.starts_with(r)))
        .map(|r| r.components().count())
        .max()
}

/// Whether `place` is a folder [`in_roots`] of Pictures.
pub fn is_pictures(roots: &Roots, place: &Place) -> bool {
    matches!(place, Place::Folder(dir) if in_roots(&roots.pictures, dir))
}

/// The view a folder of `place`'s kind opens in until one is picked in it: Details for music,
/// Thumbnails for pictures and videos, by the deepest of those folders that holds it; None for any
/// other place.
pub fn kind_view(roots: &Roots, place: &Place) -> Option<Mode> {
    let Place::Folder(dir) = place else {
        return None;
    };
    let music = root_depth(&roots.music, dir);
    let thumbs = root_depth(&roots.pictures, dir).max(root_depth(&roots.videos, dir));
    match music.max(thumbs)? {
        deepest if music == Some(deepest) => Some(Mode::Details),
        _ => Some(Mode::Thumbnails),
    }
}

fn folder_tasks(sel: Sel) -> Vec<PaneRow> {
    match sel {
        Sel::None => vec![
            row(
                &tr!("pane-folder-tasks-make-a-new-folder"),
                NEW_FOLDER,
                Command::NewFolder,
                true,
            ),
            dead(
                &tr!("pane-folder-tasks-publish-this-folder-to-the-web"),
                PUBLISH,
            ),
            dead(&tr!("pane-folder-tasks-share-this-folder"), SHARE),
        ],
        Sel::File => vec![
            row(
                &tr!("pane-folder-tasks-rename-this-file"),
                RENAME,
                Command::Rename,
                true,
            ),
            row(
                &tr!("pane-folder-tasks-move-this-file"),
                MOVE,
                Command::MoveTo,
                true,
            ),
            row(
                &tr!("pane-folder-tasks-copy-this-file"),
                COPY,
                Command::CopyTo,
                true,
            ),
            dead(
                &tr!("pane-folder-tasks-publish-this-file-to-the-web"),
                PUBLISH,
            ),
            row(
                &tr!("pane-folder-tasks-e-mail-this-file"),
                MAIL,
                Command::Mail,
                true,
            ),
            row(
                &tr!("pane-folder-tasks-delete-this-file"),
                DELETE,
                Command::Delete { erase: false },
                true,
            ),
        ],
        Sel::Folder => vec![
            row(
                &tr!("pane-folder-tasks-rename-this-folder"),
                RENAME,
                Command::Rename,
                true,
            ),
            row(
                &tr!("pane-folder-tasks-move-this-folder"),
                MOVE,
                Command::MoveTo,
                true,
            ),
            row(
                &tr!("pane-folder-tasks-copy-this-folder"),
                COPY,
                Command::CopyTo,
                true,
            ),
            dead(
                &tr!("pane-folder-tasks-publish-this-folder-to-the-web"),
                PUBLISH,
            ),
            dead(&tr!("pane-folder-tasks-share-this-folder"), SHARE),
            row(
                &tr!("pane-folder-tasks-delete-this-folder"),
                DELETE,
                Command::Delete { erase: false },
                true,
            ),
        ],
        Sel::Many { folder } => vec![
            row(
                &tr!("pane-folder-tasks-move-the-selected-items"),
                MOVE,
                Command::MoveTo,
                true,
            ),
            row(
                &tr!("pane-folder-tasks-copy-the-selected-items"),
                COPY,
                Command::CopyTo,
                true,
            ),
            dead(
                &tr!("pane-folder-tasks-publish-the-selected-items-to-the"),
                PUBLISH,
            ),
            row(
                &tr!("pane-folder-tasks-e-mail-the-selected-items"),
                MAIL,
                Command::Mail,
                !folder,
            ),
            row(
                &tr!("pane-folder-tasks-delete-the-selected-items"),
                DELETE,
                Command::Delete { erase: false },
                true,
            ),
        ],
    }
}

/// The names of the icons a place wears, best first.
pub type PlaceIcons<'a> = &'a dyn Fn(&Place) -> Vec<&'static str>;

pub fn other_places(
    place: &Place,
    parent: Option<Place>,
    shares: &[Share],
    icons: PlaceIcons,
) -> PaneSection {
    let link = |p: &Place| PaneRow {
        tip: p.shell().map(|s| s.tip()),
        ..row(
            &p.title_in(shares),
            &icons(p),
            Command::GoTo(p.clone()),
            true,
        )
    };
    let rows = match place {
        Place::Computer => vec![
            link(&Place::Documents),
            link(&Place::Home),
            link(&Place::network()),
        ],
        _ => {
            let mut rows = Vec::new();
            let parent = parent.filter(|p| p != place);
            if let Some(p) = &parent {
                rows.push(link(p));
            }
            let listed = |p: &Place| Some(p) == parent.as_ref() || p == place;
            for p in [
                Place::Desktop,
                Place::Documents,
                Place::Home,
                Place::Computer,
            ] {
                if !listed(&p) {
                    rows.push(link(&p));
                }
            }
            rows
        }
    };
    PaneSection {
        title: tr!("pane-other-places-other-places"),
        rows,
    }
}

/// The pinned folders, each going to its folder, or connecting to its server when it is on none of
/// the mounted `shares`; one that is not there is greyed.
pub fn pinned(pins: &[Pin], shares: &[Share]) -> PaneSection {
    let rows = pins
        .iter()
        .map(|p| {
            let go = Command::GoTo(Place::of_target(&p.target, shares));
            let icon = match p.target {
                Target::Folder(_) => FOLDER,
                Target::Uri(_) if p.target.is_server() => SERVER,
                Target::Uri(_) => SHARE,
            };
            match p.present {
                true => row(&p.label, icon, go, true),
                false => dead(&p.label, icon),
            }
        })
        .collect();
    PaneSection {
        title: tr!("pane-pinned-pinned"),
        rows,
    }
}

/// The pane's link groups: Pinned when anything is pinned, Picture Tasks in a pictures folder,
/// Music Tasks or Video Tasks in a music or videos folder, the place's tasks, Other Places.
#[allow(clippy::too_many_arguments)]
pub fn sections(
    place: &Place,
    parent: Option<Place>,
    sel: Sel,
    count: usize,
    pictures: Option<Pictures>,
    play: Option<PlayTasks>,
    pins: &[Pin],
    shares: &[Share],
    icons: PlaceIcons,
) -> Vec<PaneSection> {
    let mut out = Vec::new();
    if !pins.is_empty() {
        out.push(pinned(pins, shares));
    }
    out.extend(pictures.map(picture_tasks));
    out.extend(play.map(play_tasks));
    out.extend([
        tasks(place, sel, count),
        other_places(place, parent, shares, icons),
    ]);
    out
}

/// Everything `sections` reads, and the rows' icon size: while it holds, only Details can differ.
pub type PaneKey = (
    Place,
    Option<Place>,
    Sel,
    usize,
    Option<Pictures>,
    Option<PlayTasks>,
    i32,
);

impl Explorer {
    pub fn build_taskpane(&mut self, ctx: &mut Ctx) {
        if let Some(i) = self.sv.selection.single() {
            self.read_dims(i, ctx);
        }
        self.read_media(self.sv.selection.single(), ctx);
        let sel = self.pane_selection();
        let parent = self.place.up_in(&self.drive_mounts);
        let icon_px = reprisekit::controls::taskpane::icon_px(ctx.theme.text);
        let pictures = self.pane_pictures();
        let play = self.pane_play();
        let key = (
            self.place.clone(),
            parent.clone(),
            sel,
            self.items.len(),
            pictures,
            play,
            icon_px,
        );
        let mut details = Section::lines(tr!("pane-build-taskpane-details"), self.details_lines());
        details.open = self.pane_open(&details.title);
        if self.pane_key.as_ref() == Some(&key) {
            if let Some(last) = self.taskpane.sections.last_mut() {
                *last = details;
            }
            return;
        }
        let built = sections(
            &self.place,
            parent,
            sel,
            self.items.len(),
            pictures,
            play,
            &self.pinned(),
            &self.shares.shares,
            &|p| self.place_icon_names(p),
        );
        let mut out = Vec::new();
        let mut cmds = Vec::new();
        let mut tips = Vec::new();
        for s in built {
            let rows = s
                .rows
                .iter()
                .map(|r| Row {
                    icon: crate::icons::chrome_icon_unread(
                        &mut self.chrome_waits,
                        &mut ctx.icons,
                        &r.icons,
                        icon_px,
                    ),
                    text: r.text.clone(),
                    enabled: r.enabled,
                    shield: false,
                })
                .collect();
            tips.push(s.rows.iter().map(|r| r.tip.clone()).collect());
            cmds.push(s.rows.into_iter().map(|r| r.cmd).collect());
            let mut section = Section::links(s.title, rows);
            section.open = self.pane_open(&section.title);
            out.push(section);
        }
        cmds.push(Vec::new());
        tips.push(Vec::new());
        out.push(details);
        self.taskpane.sections = out;
        if (self.taskpane.focus).is_some_and(|f| !self.taskpane.stops().contains(&f)) {
            self.taskpane.focus = None;
        }
        self.pane_cmds = cmds;
        self.pane_tips = tips;
        self.pane_key = Some(key);
    }

    /// Picture Tasks' rows in a folder [`in_roots`]; None elsewhere.
    pub(crate) fn pane_pictures(&self) -> Option<Pictures> {
        let Place::Folder(dir) = &self.place else {
            return None;
        };
        if !in_roots(&self.roots.pictures, dir) {
            return None;
        }
        let one = self.sv.selection.single();
        let paints =
            |i| self.items.get(i).and_then(crate::fileops::editor_of) == Some(Editor::Paint);
        Some(Pictures {
            any: (self.items.iter()).any(|it| !it.is_dir && repriseapp::decode::is_image(&it.path)),
            background: one.is_some_and(|i| self.offers_background(i)),
            edit: one.is_some_and(|i| paints(i) && self.offers_edit(i)),
        })
    }

    /// Music Tasks' or Video Tasks' rows in a folder that plays files ([`Plays::of`]); None
    /// elsewhere.
    pub(crate) fn pane_play(&self) -> Option<PlayTasks> {
        let plays = Plays::of(&self.roots, &self.place)?;
        Some(PlayTasks {
            plays,
            any: self.playable(plays).next().is_some() || self.playable_below_here().is_some(),
            picked: self.picked_playable(plays).nth(1).is_some(),
        })
    }

    fn pane_open(&self, title: &str) -> bool {
        self.settings.pane_open.get(title).copied().unwrap_or(true)
    }

    /// What the file tasks act on: the selection without the Desktop's rows.
    fn pane_selection(&self) -> Sel {
        match self.picked().collect::<Vec<_>>()[..] {
            [] => Sel::None,
            [(_, it)] if it.is_folder() => Sel::Folder,
            [_] => Sel::File,
            ref many => Sel::Many {
                folder: many.iter().any(|(_, it)| it.is_folder()),
            },
        }
    }

    fn details_lines(&self) -> Vec<(String, bool)> {
        let chosen: Vec<&reprisefs::listing::Item> = self
            .sv
            .selection
            .set
            .iter()
            .filter_map(|&i| self.items.get(i))
            .collect();
        let (dims, media) = match chosen[..] {
            [it] => (self.image_dims.get(&it.path).copied(), self.shown_media(it)),
            _ => (None, None),
        };
        crate::window::details_text(
            &self.title_of(&self.place),
            self.place.folder_kind(),
            &chosen,
            dims,
            media.as_ref(),
            reprisefs::locale::is_12h(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: PlaceIcons = &|p| vec![p.icon_name()];

    fn table(s: &PaneSection) -> (String, Vec<(String, bool)>) {
        (
            s.title.clone(),
            s.rows.iter().map(|r| (r.text.clone(), r.enabled)).collect(),
        )
    }

    fn texts(s: &PaneSection) -> Vec<String> {
        s.rows.iter().map(|r| r.text.clone()).collect()
    }

    fn folder() -> Place {
        Place::Folder(PathBuf::from("/tmp/work/Reports"))
    }

    #[test]
    fn nothing_selected_offers_three_folder_tasks() {
        let s = tasks(&folder(), Sel::None, 0);
        assert_eq!(
            table(&s),
            (
                "File and Folder Tasks".to_string(),
                vec![
                    ("Make a new folder".to_string(), true),
                    ("Publish this folder to the Web".to_string(), false),
                    ("Share this folder".to_string(), false),
                ]
            )
        );
        assert_eq!(s.rows[0].cmd, Command::NewFolder);
    }

    #[test]
    fn one_file_offers_six_file_tasks() {
        let s = tasks(&folder(), Sel::File, 3);
        assert_eq!(
            table(&s).1,
            vec![
                ("Rename this file".to_string(), true),
                ("Move this file".to_string(), true),
                ("Copy this file".to_string(), true),
                ("Publish this file to the Web".to_string(), false),
                ("E-mail this file".to_string(), true),
                ("Delete this file".to_string(), true),
            ]
        );
        assert_eq!(s.rows[0].cmd, Command::Rename);
        assert_eq!(s.rows[1].cmd, Command::MoveTo);
        assert_eq!(s.rows[2].cmd, Command::CopyTo);
        assert_eq!(s.rows[3].cmd, Command::Nothing);
        assert_eq!(s.rows[4].cmd, Command::Mail);
        assert_eq!(s.rows[5].cmd, Command::Delete { erase: false });
    }

    #[test]
    fn one_folder_swaps_e_mail_for_share() {
        let s = tasks(&folder(), Sel::Folder, 3);
        assert_eq!(
            texts(&s),
            [
                "Rename this folder",
                "Move this folder",
                "Copy this folder",
                "Publish this folder to the Web",
                "Share this folder",
                "Delete this folder",
            ]
        );
    }

    #[test]
    fn several_selected_lose_rename_and_gain_the_plural() {
        let s = tasks(&folder(), Sel::Many { folder: false }, 3);
        assert_eq!(
            table(&s).1,
            vec![
                ("Move the selected items".to_string(), true),
                ("Copy the selected items".to_string(), true),
                ("Publish the selected items to the Web".to_string(), false),
                ("E-mail the selected items".to_string(), true),
                ("Delete the selected items".to_string(), true),
            ]
        );
        let mixed = tasks(&folder(), Sel::Many { folder: true }, 3);
        assert_eq!(
            table(&mixed).1[3],
            ("E-mail the selected items".to_string(), false),
            "a folder among them greys mail"
        );
    }

    #[test]
    fn computer_gets_system_tasks_and_three_other_places() {
        let s = sections(
            &Place::Computer,
            Some(Place::Desktop),
            Sel::None,
            4,
            None,
            None,
            &[],
            &[],
            PLAIN,
        );
        assert_eq!(s[0].rows[0].cmd, Command::SystemInformation);
        assert_eq!(s[0].rows[2].cmd, Command::Settings);
        assert_eq!(
            table(&s[0]),
            (
                "System Tasks".to_string(),
                vec![
                    ("View system information".to_string(), true),
                    ("Add or remove programs".to_string(), false),
                    ("Change a setting".to_string(), true),
                ]
            )
        );
        assert_eq!(
            table(&s[1]),
            (
                "Other Places".to_string(),
                vec![
                    ("Documents".to_string(), true),
                    (Place::Home.title(), true),
                    ("Network".to_string(), true),
                ]
            )
        );
        assert_eq!(s[1].rows[0].cmd, Command::GoTo(Place::Documents));
        assert_eq!(s[1].rows[1].cmd, Command::GoTo(Place::Home));
    }

    #[test]
    fn the_recycle_bin_gets_its_own_tasks() {
        let s = tasks(&Place::Archive("/d/a.zip".into(), "x".into()), Sel::File, 2);
        assert_eq!(texts(&s), ["Extract all files"]);
        assert_eq!(s.rows[0].cmd, Command::ExtractAll);
        let s = tasks(&Place::RecycleBin, Sel::None, 2);
        assert_eq!(
            table(&s),
            (
                "Recycle Bin Tasks".to_string(),
                vec![
                    ("Empty the Recycle Bin".to_string(), true),
                    ("Restore all items".to_string(), true),
                ]
            )
        );
        assert_eq!(s.rows[0].cmd, Command::EmptyRecycleBin);
        assert_eq!(s.rows[1].cmd, Command::Restore);
        assert!(tasks(&Place::RecycleBin, Sel::None, 0).rows.is_empty());
        let one = tasks(&Place::RecycleBin, Sel::File, 2);
        assert_eq!(texts(&one)[1], "Restore this item");
        assert!(one.rows[1].enabled);
        let many = tasks(&Place::RecycleBin, Sel::Many { folder: false }, 2);
        assert_eq!(texts(&many)[1], "Restore the selected items");
        assert_eq!(many.rows[1].cmd, Command::Restore);
        let home = Place::Home.title();
        assert_eq!(
            texts(&other_places(
                &Place::RecycleBin,
                Some(Place::Desktop),
                &[],
                PLAIN
            )),
            ["Desktop", "Documents", home.as_str(), "Computer"]
        );
    }

    /// A folder inside another lists its parent first, by the parent's
    /// own name, and never lists the folder it is already showing.
    #[test]
    fn other_places_leads_with_the_parent_and_drops_the_current_place() {
        let home = Place::Home.title();
        let parent = Place::Folder(PathBuf::from("/tmp/work"));
        let s = other_places(&folder(), Some(parent), &[], PLAIN);
        assert_eq!(
            texts(&s),
            ["work", "Desktop", "Documents", home.as_str(), "Computer"]
        );
        assert!(s.rows.iter().all(|r| r.enabled));

        let s = other_places(&Place::Documents, Some(Place::Home), &[], PLAIN);
        assert_eq!(texts(&s), [home.as_str(), "Desktop", "Computer"]);
        let s = other_places(
            &Place::Folder(PathBuf::from("/home/u/Reports")),
            Some(Place::Home),
            &[],
            PLAIN,
        );
        assert_eq!(
            texts(&s),
            [home.as_str(), "Desktop", "Documents", "Computer"]
        );
        assert_eq!(
            texts(&other_places(&Place::Desktop, None, &[], PLAIN)),
            ["Documents", home.as_str(), "Computer"]
        );
    }

    #[test]
    fn other_places_wear_the_icons_named_for_them() {
        let icons: PlaceIcons = &|p| match p {
            Place::Folder(_) => vec!["folder-pictures", "folder"],
            p => vec![p.icon_name()],
        };
        let pictures = Place::Folder(PathBuf::from("/home/u/Pictures"));
        let s = other_places(&folder(), Some(pictures), &[], icons);
        assert_eq!(s.rows[0].icons, ["folder-pictures", "folder"]);
        assert_eq!(s.rows[1].icons, ["user-desktop"]);
    }

    #[test]
    fn the_built_pane_follows_the_selection_and_keeps_a_collapsed_section() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("notes.txt"), "x").expect("write");
        let mut ctx = crate::tests::test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

        let titles = |ex: &Explorer| -> Vec<String> {
            ex.taskpane
                .sections
                .iter()
                .map(|s| s.title.clone())
                .collect()
        };
        assert_eq!(
            titles(&ex),
            ["File and Folder Tasks", "Other Places", "Details"]
        );
        assert_eq!(ex.pane_cmds[0][0], Command::NewFolder);
        assert_eq!(
            ex.taskpane.sections[2].body,
            reprisekit::controls::taskpane::Body::Lines(vec![
                (ex.place.title(), true),
                ("File Folder".to_string(), false),
            ])
        );

        ex.settings.pane_open.insert("Other Places".into(), false);
        ex.sv.selection.set_only(Some(0));
        ex.refresh_chrome(&mut ctx);
        assert!(!ex.taskpane.sections[1].open);
        assert!(ex.taskpane.sections[0].open);
        match &ex.taskpane.sections[0].body {
            reprisekit::controls::taskpane::Body::Links(rows) => {
                assert_eq!(rows[0].text, "Rename this file");
                assert_eq!(rows.len(), 6);
                assert!(rows[0].icon.is_some(), "every row wears an icon");
            }
            other => panic!("expected links, got {other:?}"),
        }
        assert_eq!(ex.pane_cmds[0][5], Command::Delete { erase: false });
        assert_eq!(ex.pane_cmds.len(), ex.taskpane.sections.len());
        assert!(ex.pane_cmds[2].is_empty());
    }

    #[test]
    fn a_selection_of_the_same_kind_only_rewrites_details() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join("a.txt"), "x").expect("write");
        std::fs::write(dir.path().join("b.txt"), "xy").expect("write");
        let mut ctx = crate::tests::test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.selection.set_only(Some(0));
        ex.refresh_chrome(&mut ctx);
        let details = |ex: &Explorer| match &ex.taskpane.sections[2].body {
            reprisekit::controls::taskpane::Body::Lines(lines) => lines.clone(),
            other => panic!("expected lines, got {other:?}"),
        };
        let first = details(&ex);
        ex.taskpane.sections[0].open = false;
        ex.sv.selection.set_only(Some(1));
        ex.refresh_chrome(&mut ctx);
        assert!(!ex.taskpane.sections[0].open, "the sections were kept");
        assert_ne!(details(&ex), first, "Details follows the file");
        ex.sv.selection.clear();
        ex.refresh_chrome(&mut ctx);
        assert!(ex.taskpane.sections[0].open, "a change of kind rebuilds");
    }

    #[test]
    fn the_rows_icons_follow_the_text_size() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = crate::tests::test_ctx();
        let base = ctx.theme.clone();
        ctx.theme = base.with_text_size(200);
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.follow_scale(1, &mut ctx);
        let sizes = |ex: &Explorer| -> Vec<(u32, u32)> {
            (ex.taskpane.sections.iter())
                .filter_map(|s| match &s.body {
                    reprisekit::controls::taskpane::Body::Links(rows) => Some(rows),
                    reprisekit::controls::taskpane::Body::Lines(_) => None,
                })
                .flatten()
                .map(|r| r.icon.as_ref().map_or((0, 0), |i| (i.width, i.height)))
                .collect()
        };
        let at_200 = sizes(&ex);
        assert!(!at_200.is_empty());
        assert!(at_200.iter().all(|&s| s == (32, 32)), "{at_200:?}");
        ctx.theme = base;
        ex.follow_scale(1, &mut ctx);
        let at_100 = sizes(&ex);
        assert_eq!(at_100.len(), at_200.len());
        assert!(at_100.iter().all(|&s| s == (16, 16)), "{at_100:?}");
    }

    #[test]
    fn pinned_folders_lead_the_pane_and_a_missing_one_greys() {
        let pin = |path: &str, present| Pin {
            target: Path::new(path).into(),
            label: PathBuf::from(path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into(),
            present,
        };
        let pins = [pin("/home/u/Work", true), pin("/run/media/u/Stick", false)];
        let s = sections(&folder(), None, Sel::None, 0, None, None, &pins, &[], PLAIN);
        assert_eq!(
            table(&s[0]),
            (
                "Pinned".to_string(),
                vec![("Work".to_string(), true), ("Stick".to_string(), false)]
            )
        );
        assert_eq!(
            s[0].rows[0].cmd,
            Command::GoTo(Place::Folder(PathBuf::from("/home/u/Work")))
        );
        assert_eq!(s[0].rows[1].cmd, Command::Nothing);
        assert_eq!(s[1].title, "File and Folder Tasks");
        assert_eq!(
            sections(&folder(), None, Sel::None, 0, None, None, &[], &[], PLAIN).len(),
            2
        );
    }

    #[test]
    fn a_pinned_server_wears_the_server_icon_and_a_share_its_own() {
        let pin = |uri: &str| Pin {
            target: Target::Uri(uri.into()),
            label: uri.into(),
            present: true,
        };
        let rows = pinned(&[pin("smb://nas"), pin("smb://nas/public")], &[]).rows;
        assert_eq!(rows[0].icons, SERVER);
        assert_eq!(rows[1].icons, SHARE);
    }

    #[test]
    fn a_pin_written_elsewhere_shows_in_the_pane() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let file = dir.path().join("bookmarks");
        let mut ctx = crate::tests::test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        ex.pins = Some(reprisefs::pins::Pins::start_at(file.clone(), move || {
            let _ = tx.lock().unwrap().send(());
        }));
        let wait = std::time::Duration::from_secs(30);
        rx.recv_timeout(wait).expect("the first read");
        reprisefs::pins::set_pinned(&file, dir.path(), true);
        while ex.pinned().is_empty() {
            rx.recv_timeout(wait).expect("the pin's read");
        }
        ex.wake(&mut ctx);
        assert_eq!(ex.taskpane.sections[0].title, "Pinned");
        assert_eq!(
            ex.pane_cmds[0][0],
            Command::GoTo(Place::from_path(dir.path()))
        );
    }

    #[test]
    fn picture_tasks_offer_the_slide_show_and_the_picked_pictures_verbs() {
        let none = Pictures {
            any: true,
            ..Pictures::default()
        };
        assert_eq!(
            table(&picture_tasks(none)),
            (
                "Picture Tasks".to_string(),
                vec![("View as a slide show".to_string(), true)]
            )
        );
        let one = Pictures {
            any: true,
            background: true,
            edit: true,
        };
        let rows = picture_tasks(one).rows;
        assert_eq!(
            rows.iter().map(|r| r.cmd.clone()).collect::<Vec<_>>(),
            [Command::SlideShow, Command::SetBackground, Command::Edit]
        );
        assert_eq!(
            table(&picture_tasks(Pictures::default())).1,
            [("View as a slide show".to_string(), false)],
            "greyed in a folder with no picture"
        );
    }

    #[test]
    fn music_opens_in_details_and_pictures_and_videos_in_thumbnails_below_them_too() {
        let specials = [
            (PathBuf::from("/home/u"), "user-home"),
            (PathBuf::from("/home/u/Pictures"), "folder-pictures"),
            (PathBuf::from("/home/u/Music"), "folder-music"),
            (PathBuf::from("/home/u/Videos"), "folder-videos"),
        ];
        let roots = Roots::of(&specials, |_| None);
        let view = |p: &str| kind_view(&roots, &Place::Folder(PathBuf::from(p)));
        assert_eq!(view("/home/u/Music/Album"), Some(Mode::Details));
        assert_eq!(view("/home/u/Pictures"), Some(Mode::Thumbnails));
        assert_eq!(view("/home/u/Videos/Films"), Some(Mode::Thumbnails));
        assert_eq!(view("/home/u/Documents"), None);
        assert_eq!(kind_view(&roots, &Place::Computer), None);
    }

    #[test]
    fn a_folder_inside_music_and_videos_goes_by_the_deepest_of_them_and_music_on_a_tie() {
        let at = |music: &str, videos: &str, dir: &str| {
            let specials = [
                (PathBuf::from("/home/u"), "user-home"),
                (PathBuf::from(music), "folder-music"),
                (PathBuf::from(videos), "folder-videos"),
            ];
            let roots = Roots::of(&specials, |_| None);
            let place = Place::Folder(PathBuf::from(dir));
            (Plays::of(&roots, &place), kind_view(&roots, &place))
        };
        let songs = (Some(Plays::Songs), Some(Mode::Details));
        let videos = (Some(Plays::Videos), Some(Mode::Thumbnails));
        let (outer, inner) = ("/home/u/Media", "/home/u/Media/Inner");
        assert_eq!(at(outer, inner, "/home/u/Media/Inner/Trip"), videos);
        assert_eq!(at(outer, inner, "/home/u/Media/Album"), songs);
        assert_eq!(at(inner, outer, "/home/u/Media/Inner/Album"), songs);
        assert_eq!(at(inner, outer, "/home/u/Media/Trip"), videos);
        assert_eq!(at(outer, outer, outer), songs);
    }

    #[test]
    fn a_pictures_folder_is_the_user_pictures_folder_and_below_unless_it_is_home() {
        let specials = [
            (PathBuf::from("/home/u"), "user-home"),
            (PathBuf::from("/home/u/Pictures"), "folder-pictures"),
            (PathBuf::from("/home/u/Music"), "folder-music"),
        ];
        let roots = special_roots(&specials, "folder-pictures", |_| None);
        let at = |p: &str| in_roots(&roots, Path::new(p));
        assert!(at("/home/u/Pictures"));
        assert!(at("/home/u/Pictures/2026/Trip"));
        assert!(!at("/home/u/Pictures2"));
        assert!(!at("/home/u/Music"));
        assert!(!at("/home/u"));
        let off = [
            (PathBuf::from("/home/u"), "user-home"),
            (PathBuf::from("/home/u"), "folder-pictures"),
        ];
        assert!(special_roots(&off, "folder-pictures", |_| None).is_empty());
    }

    #[test]
    fn a_symlinked_pictures_folder_counts_at_its_target_too() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (home, pics) = (dir.path().join("home"), dir.path().join("data/pics"));
        std::fs::create_dir_all(home.join("Work")).expect("home");
        std::fs::create_dir_all(pics.join("Trip")).expect("pictures");
        std::os::unix::fs::symlink(&pics, home.join("Pictures")).expect("link");
        let canon = |p: &Path| std::fs::canonicalize(p).ok();
        let specials = [
            (home.clone(), "user-home"),
            (home.join("Pictures"), "folder-pictures"),
        ];
        let roots = special_roots(&specials, "folder-pictures", canon);
        let target = canon(&pics).expect("the target");
        assert!(in_roots(&roots, &target.join("Trip")), "{roots:?}");
        assert!(in_roots(&roots, &home.join("Pictures/Trip")));
        assert!(!in_roots(&roots, &home.join("Work")));

        std::os::unix::fs::symlink(&home, dir.path().join("homelink")).expect("link");
        let to_home = [
            (home.clone(), "user-home"),
            (dir.path().join("homelink"), "folder-pictures"),
        ];
        assert!(
            special_roots(&to_home, "folder-pictures", canon).is_empty(),
            "a link to home is home"
        );
    }

    #[test]
    fn the_pictures_folders_pane_follows_the_picked_pictures() {
        let dir = tempfile::tempdir().expect("a temp dir");
        for name in ["a.png", "b.gif", "notes.txt"] {
            std::fs::write(dir.path().join(name), "x").expect("write");
        }
        let mut ctx = crate::tests::test_ctx();
        let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        assert_eq!(ex.taskpane.sections[0].title, "File and Folder Tasks");
        ex.roots.pictures = vec![dir.path().to_path_buf()];
        ex.pane_key = None;
        ex.refresh_chrome(&mut ctx);
        let at = |ex: &Explorer, name: &str| {
            (ex.items.iter())
                .position(|it| it.name == name)
                .expect("listed")
        };
        let cmds = |ex: &Explorer| ex.pane_cmds[0].clone();
        assert_eq!(ex.taskpane.sections[0].title, "Picture Tasks");
        assert_eq!(cmds(&ex), [Command::SlideShow]);
        assert!(
            (ex.cmdbar_acts.iter()).any(|a| a.run == Command::SlideShow),
            "the command bar's Slide show"
        );

        ex.sv.selection.set_only(Some(at(&ex, "a.png")));
        ex.refresh_chrome(&mut ctx);
        assert_eq!(
            cmds(&ex),
            [Command::SlideShow, Command::SetBackground, Command::Edit]
        );

        ex.sv.selection.set_only(Some(at(&ex, "b.gif")));
        ex.refresh_chrome(&mut ctx);
        assert_eq!(cmds(&ex), [Command::SlideShow], "Paint saves no GIF");

        ex.sv.selection.select_all(ex.items.len());
        ex.refresh_chrome(&mut ctx);
        assert_eq!(cmds(&ex), [Command::SlideShow]);

        let argv = |ex: &Explorer| -> Vec<String> {
            (ex.slide_show().spawn[0].iter())
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let first = dir.path().join("a.png");
        assert_eq!(argv(&ex)[..2], ["reprise-imageviewer", "--slideshow"]);
        assert_eq!(argv(&ex).last().map(String::as_str), first.to_str());

        let (a, b) = (at(&ex, "a.png"), at(&ex, "b.gif"));
        ex.items.swap(a, b);
        ex.sv.sort = None;
        let unsorted = argv(&ex);
        assert_eq!(
            unsorted.last().map(String::as_str),
            first.to_str(),
            "without a sort the viewer walks by name, from the first by name"
        );
        assert!(!unsorted.iter().any(|a| a.starts_with("--sort")));
    }
}
