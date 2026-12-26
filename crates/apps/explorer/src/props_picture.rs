//! Customize's folder picture, which OK or Apply writes beside the icon
//! ([`reprisefs::meta::set_folder_look`]), and the picture picked as a shortcut's own icon
//! ([`reprisefs::shortcuticon`]).

use crate::Explorer;
use crate::dialogs::{Dialog, ProgramBrowse};
use crate::props_dialog::{PROPS, Props};
use repriseapp::filedlg::{Driven, type_keep};
use repriseapp::listjob::Job;
use repriseapp::{Child, Ctx, Event, Reply, WinId};
use reprisefs::shortcuticon::{Picture, SIDE};
use reprisekit::controls::filedlg::{DlgMode, Fields};
use reprisekit::controls::filesheet::{self, ICON_PX};
use reprisekit::icon::{IconSource, centred};
use reprisekit::raster::{Canvas, to_png_with_alpha};
use reprisekit::tr;
use std::path::{Path, PathBuf};

pub const PICTURE_BROWSE: WinId = WinId::named("picture browse");

/// The preview of the picture the sheet shows, the pictures picked for a shortcut's icon, and the
/// file dialog that picks either while it is up.
#[derive(Default)]
pub(crate) struct PicturePick {
    pub canvas: Option<Canvas>,
    job: Option<Job<Option<Canvas>>>,
    pub browse: Option<ProgramBrowse>,
    icons: Vec<(Picture, IconSource)>,
    icon_job: Option<Job<Result<OwnIcon, String>>>,
}

type OwnIcon = (Picture, Canvas);

impl PicturePick {
    /// The picture picked here that `Icon=` names by `icon`, for the write that keeps it.
    pub(crate) fn own_icon(&self, icon: Option<&str>) -> Option<Picture> {
        (self.icons.iter()).find(|(p, _)| Some(p.icon()) == icon).map(|(p, _)| p.clone())
    }

    /// What was picked on the sheet `was` before it was read again, and the file dialog up over it.
    pub(crate) fn keep_from(&mut self, was: PicturePick) {
        (self.browse, self.icons, self.icon_job) = (was.browse, was.icons, was.icon_job);
    }

    /// Nothing is written before OK or Apply, so the box and the sheet find the pictures picked in
    /// the cache.
    pub(crate) fn put_icons(&self, ctx: &mut Ctx) {
        let scale = ctx.icons.scale();
        let sizes = [ICON_PX, ctx.forms().text.icon(ICON_PX)];
        for (picture, source) in &self.icons {
            let art = |px| (picture.icon().to_string(), px, Some(drawn(source, px, scale)));
            ctx.icons.put_files(sizes.map(art).into());
        }
    }
}

/// The picture at `file` as an icon: centred in a square, small, and encoded afresh. Err with the
/// file's name when it is no picture.
fn own_icon(file: &Path) -> Result<OwnIcon, String> {
    let jailed = crate::preview::Jailed::installed();
    crate::preview::read_picture(file, &jailed, (SIDE, SIDE), 1)
        .map(|c| {
            let side = c.width.max(c.height);
            centred(c, side)
        })
        .and_then(|c| Some((Picture::new(to_png_with_alpha(&c))?, c)))
        .ok_or_else(|| crate::fileops::file_label(file))
}

fn drawn(source: &IconSource, px: i32, scale: i32) -> Canvas {
    source.to_canvas(px * scale).at_scale(scale)
}

fn preview_picture(path: &Path, scale: i32) -> Option<Canvas> {
    let px = filesheet::PREVIEW_PX;
    let edge = (px * scale) as u32;
    let jailed = crate::preview::Jailed::installed();
    let picture = crate::preview::read_picture(path, &jailed, (edge, edge), scale)?;
    Some(centred(picture, px as u32))
}

/// The sheet's preview shows the folder's icon until `picture` is read off the loop and lands
/// ([`Explorer::take_sheet_picture`]); the sheet never waits for it.
pub(crate) fn load_picture(p: &mut Props, picture: Option<PathBuf>, ctx: &Ctx) {
    let scale = ctx.icons.scale();
    let pick = &mut p.picks.picture;
    pick.canvas = None;
    pick.job =
        picture.map(|path| Job::spawn(Some(&ctx.wake), move || preview_picture(&path, scale)));
}

fn filters() -> Vec<String> {
    let globs: Vec<String> = (repriseapp::decode::EXTS.iter()).map(|e| format!("*.{e}")).collect();
    vec![
        tr!("props-picture-all-pictures", globs = globs.join(";")),
        reprisekit::kit_tr!("filter-all-files"),
    ]
}

impl Explorer {
    pub(crate) fn choose_picture(&mut self) -> Reply {
        match self.props.as_ref().map(|p| p.info.path.clone()) {
            Some(dir) => self.browse_pictures(&dir),
            None => Reply::none(),
        }
    }

    pub(crate) fn choose_icon_picture(&mut self) -> Reply {
        let pictures = crate::place::user_dirs().dir("PICTURES", "Pictures");
        self.browse_pictures(&pictures.unwrap_or_else(|| "/".into()))
    }

    fn browse_pictures(&mut self, dir: &Path) -> Reply {
        let mut host = self.dialog_host();
        let fields = Fields {
            title: tr!("browse"),
            accept_label: reprisekit::kit_tr!("open"),
            filters: filters(),
            mode: DlgMode::Open,
        };
        let dlg = host.open(dir, fields, self.forms.text);
        if let Some(p) = self.props.as_mut() {
            p.picks.picture.browse = Some(ProgramBrowse { host, dlg });
        }
        Reply::redraw_all()
    }

    pub(crate) fn picture_browse(&self) -> Option<&ProgramBrowse> {
        self.props.as_ref()?.picks.picture.browse.as_ref()
    }

    pub(crate) fn picture_browse_mut(&mut self) -> Option<&mut ProgramBrowse> {
        self.props.as_mut()?.picks.picture.browse.as_mut()
    }

    pub(crate) fn picture_browse_child(&self) -> Option<Child> {
        let b = self.picture_browse()?;
        Some(Child::resizable(PICTURE_BROWSE, tr!("browse"), b.dlg.client()))
    }

    pub(crate) fn picture_browse_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let (text, forms) = (&self.dialog_text, &self.forms);
        let Some(b) = (self.props.as_mut()).and_then(|p| p.picks.picture.browse.as_mut()) else {
            return Reply::none();
        };
        match (b.host).drive_keeping(&mut b.dlg, &ev, text, forms, ctx, type_keep) {
            Driven::Reply(r) => *r,
            Driven::Cancelled => self.close_picture_browse(),
            Driven::Picked(path) => {
                self.close_picture_browse();
                let launcher = (self.props.as_ref()).is_some_and(|p| p.info.launcher.is_some());
                match launcher {
                    true => self.icon_picture_picked(path, ctx),
                    false => self.picture_chosen(Some(path), ctx),
                }
            }
        }
    }

    fn close_picture_browse(&mut self) -> Reply {
        if let Some(p) = self.props.as_mut() {
            p.picks.picture.browse = None;
        }
        Reply::redraw_all()
    }

    pub(crate) fn picture_chosen(&mut self, picture: Option<PathBuf>, ctx: &mut Ctx) -> Reply {
        let Some(p) = self.props.as_mut() else {
            return Reply::none();
        };
        p.picture_chosen = Some(picture.clone());
        load_picture(p, picture, ctx);
        crate::props_host::wear_icons(p, ctx);
        show_picture_buttons(p);
        Reply::redraw_all()
    }

    pub(crate) fn icon_picture_picked(&mut self, path: PathBuf, ctx: &mut Ctx) -> Reply {
        if let Some(p) = self.props.as_mut() {
            p.picks.picture.icon_job = Some(Job::spawn(Some(&ctx.wake), move || own_icon(&path)));
        }
        Reply::none()
    }

    /// The picture picked in Change Icon's file dialog landed: first in the list and picked. For a
    /// file that is no picture, a box says so, and Change Icon comes back after it.
    pub(crate) fn take_icon_picture(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let p = self.props.as_mut()?;
        let landed = p.picks.picture.icon_job.as_ref()?.take()?;
        p.picks.picture.icon_job = None;
        let sheet = p.id;
        let is_box = |d: &Dialog| matches!(d, Dialog::ChangeIcon { .. });
        let (picture, canvas) = match landed {
            Ok(own) => own,
            Err(name) => {
                let change_icon = self.take_up_if(is_box)?;
                let title = tr!("dialogs-title-change-icon");
                let text = tr!("props-picture-no-icon", name = name);
                let told = self.message_over(Some(sheet), &title, text, ctx);
                let back = self.raise(change_icon);
                self.answer_ends();
                return Some(told.and(back));
            }
        };
        let (icon, source) = (picture.icon().to_string(), IconSource::from(canvas));
        let listed = drawn(&source, ICON_PX, ctx.icons.scale());
        p.picks.picture.icons.push((picture, source));
        p.picks.picture.put_icons(ctx);
        if let Some(Dialog::ChangeIcon { form, .. }) = self.dialogs.up_mut() {
            filesheet::change_icon_add(form, &icon, listed);
        }
        Some(Reply::redraw_all())
    }

    pub(crate) fn take_sheet_picture(&mut self, ctx: &mut Ctx) -> Option<Reply> {
        let p = self.props.as_mut()?;
        let landed = p.picks.picture.job.as_ref()?.take()?;
        p.picks.picture.job = None;
        p.picks.picture.canvas = landed;
        crate::props_host::wear_icons(p, ctx);
        Some(Reply { redraw_wins: vec![PROPS], ..Reply::none() })
    }
}

pub(crate) fn show_picture_buttons(p: &mut Props) {
    let one_folder = p.set.is_none() && p.info.is_dir && p.info.launcher.is_none();
    let shown = p.shown_picture().is_some();
    filesheet::set_picture_buttons(&mut p.sheet, one_folder, shown);
    let on = p.dirty();
    p.sheet.set_apply_enabled(on);
}

pub(crate) fn wear_picture(p: &mut Props) {
    let Some(canvas) = p.picks.picture.canvas.clone() else {
        return;
    };
    if p.shown_picture().is_none() {
        return;
    }
    for page in &mut p.sheet.pages {
        page.set_picture(filesheet::CUSTOM_PREVIEW, canvas.clone());
    }
}
