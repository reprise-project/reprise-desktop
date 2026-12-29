//! The file dialog behind the pages' and dialogs' Browse..., Password Prompts' Add... and the
//! Backup page's Export... and Import....

use crate::{SettingsApp, backgroundpage, wallpapers};
use repriseapp::filedlg::{Driven, path_text, type_keep};
use reprisekit::controls::filedlg::{DlgMode, Fields, FileDlg};
use std::path::PathBuf;

use repriseapp::{Ctx, Event, Reply};
use reprisekit::tr;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    /// The Startup chooser's Browse...: a desktop entry or a program file.
    Autostart,
    Wallpaper,
    LoginBackground,
    SlideFolder,
    SaverFolder,
    /// The Open With chooser's Browse....
    Program,
    /// The Password Prompts dialog's Add....
    Prompt,
    Export,
    Import,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

fn pick_keep(
    pick: Pick,
    d: &FileDlg,
) -> impl Fn(&reprisefs::listing::Item) -> bool + Clone + Send + 'static + use<> {
    let typed = type_keep(d);
    let programs = repriseapp::openwith::programs_keep(d.filter());
    move |i| match pick {
        Pick::Program | Pick::Prompt => programs(i),
        _ => typed(i),
    }
}

impl SettingsApp {
    pub(crate) fn open_add(&mut self, pick: Pick) -> Reply {
        self.add_for = pick;
        // `last`: the dialog opens where Settings' last one was confirmed, `dir` without one.
        let (dir, last, fields) = match pick {
            Pick::Autostart => (
                home(),
                true,
                Fields {
                    title: tr!("filepick-add"),
                    accept_label: reprisekit::kit_tr!("open"),
                    mode: DlgMode::Open,
                    filters: vec![
                        tr!("filepick-desktop-entries-desktop"),
                        tr!("filepick-all-files"),
                    ],
                },
            ),
            Pick::Wallpaper | Pick::LoginBackground => (
                (pick == Pick::Wallpaper)
                    .then(|| backgroundpage::slideshow_start("", &self.bg().wallpaper))
                    .flatten()
                    .map(PathBuf::from)
                    .filter(|dir| !wallpapers::is_supplied(dir))
                    .unwrap_or_else(wallpapers::start_dir),
                false,
                Fields {
                    title: tr!("filepick-browse"),
                    accept_label: reprisekit::kit_tr!("open"),
                    mode: DlgMode::Open,
                    filters: vec![
                        match pick {
                            Pick::LoginBackground => tr!("filepick-login-pictures"),
                            _ => wallpapers::filter(),
                        },
                        tr!("filepick-all-files"),
                    ],
                },
            ),
            Pick::SlideFolder => {
                let slides = wallpapers::expand(&self.want.slideshow)
                    .filter(|p| wallpapers::is_folder(p.clone()) == Some(true));
                (
                    slides.clone().unwrap_or_else(wallpapers::start_dir),
                    slides.is_none(),
                    Fields {
                        title: tr!("filepick-browse-for-folder"),
                        accept_label: reprisekit::kit_tr!("ok"),
                        mode: DlgMode::Folder,
                        filters: Vec::new(),
                    },
                )
            }
            Pick::SaverFolder => (
                (self.saver_dlg.as_ref())
                    .and_then(|d| wallpapers::expand(&d.folder()?))
                    .filter(|p| wallpapers::is_folder(p.clone()) == Some(true))
                    .or_else(crate::wallpapers::pictures)
                    .unwrap_or_else(home),
                false,
                Fields {
                    title: tr!("filepick-browse-for-folder"),
                    accept_label: reprisekit::kit_tr!("ok"),
                    mode: DlgMode::Folder,
                    filters: Vec::new(),
                },
            ),
            Pick::Program | Pick::Prompt => (
                PathBuf::from(repriseapp::openwith::PROGRAMS_DIR),
                false,
                repriseapp::openwith::browse_fields(),
            ),
            Pick::Export | Pick::Import => (
                home(),
                true,
                Fields {
                    title: if pick == Pick::Export {
                        tr!("filepick-export")
                    } else {
                        tr!("filepick-import")
                    },
                    accept_label: if pick == Pick::Export {
                        reprisekit::kit_tr!("save")
                    } else {
                        reprisekit::kit_tr!("open")
                    },
                    mode: if pick == Pick::Export { DlgMode::Save } else { DlgMode::Open },
                    filters: vec![tr!("filepick-reprise-settings-toml"), tr!("filepick-all-files")],
                },
            ),
        };
        // The sheet's last draw carries the text size the dialog grows by.
        let u = self.sheet.open().units();
        let mut d = match last {
            true => {
                let start = dir.clone();
                self.add_host.open_last(move || start, fields, u)
            }
            false => self.add_host.open(&dir, fields, u),
        };
        if pick == Pick::Export {
            let (year, month, day) = crate::backup::today();
            d.set_file_name(&format!("reprise-settings-{year:04}-{month:02}-{day:02}.toml"));
        }
        self.add = Some(d);
        Reply::redraw_all()
    }

    fn close_add(&mut self) -> Reply {
        self.add = None;
        Reply::redraw_all()
    }

    pub(crate) fn add_event(&mut self, ev: Event, ctx: &mut Ctx) -> Reply {
        let pick = self.add_for;
        let Some(d) = &mut self.add else {
            return Reply::none();
        };
        let (text, forms) = (ctx.text.clone(), ctx.forms());
        let driven =
            (self.add_host).drive_keeping(d, &ev, &text, &forms, ctx, |d| pick_keep(pick, d));
        let path = match driven {
            Driven::Reply(r) => return *r,
            Driven::Cancelled => return self.close_add(),
            Driven::Picked(path) => path,
        };
        match pick {
            Pick::Autostart => {
                self.chooser = None;
                self.browsed_startup(&path);
            }
            Pick::Wallpaper => match wallpapers::refusal(&path) {
                Some(why) => self.fail(&why),
                None => self.browsed(path),
            },
            Pick::LoginBackground => match wallpapers::refusal(&path) {
                Some(why) => self.fail(&why),
                None => self.login_picture(path),
            },
            Pick::SlideFolder => self.slide_folder(path),
            Pick::SaverFolder => match (path_text(&path), &mut self.saver_dlg) {
                (Ok(text), Some(d)) => d.set_folder(&text),
                (Err(why), Some(_)) => self.fail(&why),
                (_, None) => {}
            },
            Pick::Program | Pick::Prompt if !path.is_file() => {
                log::warn!("{} is not a file", path.display());
                return Reply::none();
            }
            Pick::Program => self.browsed_program(&path),
            Pick::Prompt => self.prompt_picked(&path),
            // The dialog stays until the file is written or proves slow.
            Pick::Export => {
                self.backup_picked(pick, path);
                return Reply::redraw_all();
            }
            Pick::Import => self.backup_picked(pick, path),
        }
        self.sync_apply();
        self.close_add()
    }
}
