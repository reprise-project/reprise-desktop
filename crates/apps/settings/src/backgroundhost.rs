use crate::backgroundpage::{OwnKey, Target};
use crate::registry::{self, Page};
use crate::wake::touching;
use crate::{SettingsApp, appearancepage, backgroundpage, displaypage, pages, wallpapers};
use repriseapp::Ctx;
use repriseapp::filedlg::path_text;
use repriseapp::thumbs::Thumbs;
use reprisefs::folderwatch;
use reprisekit::raster::Rect;
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// Before the monitor goes blank while its picture is read. Tests wait as long as it takes.
pub(crate) const PREVIEW_WAIT: std::time::Duration =
    if cfg!(test) { std::time::Duration::from_secs(60) } else { repriseapp::listjob::WAIT };

impl SettingsApp {
    /// Every connected one, while two or more are.
    pub(crate) fn bg_monitors(&self) -> Vec<backgroundpage::Monitor> {
        let heads = self.display.model.connected();
        if heads.len() < 2 {
            return Vec::new();
        }
        let names = displaypage::head_names(heads);
        let plugs = crate::outputwrite::plugs(heads);
        (heads.iter().zip(plugs).zip(&names).enumerate())
            .map(|(i, ((h, plug), name))| {
                let (w, ht) = displaypage::logical_size(h.current_mode(), h.transform, h.scale);
                let label = displaypage::head_label(i + 1, name);
                backgroundpage::Monitor {
                    plug,
                    keep: match label.ends_with(name.as_str()) {
                        true => displaypage::head_telling_end(h, name),
                        false => 0,
                    },
                    label,
                    rect: match h.enabled {
                        true => Rect::new(h.position.0, h.position.1, w, ht),
                        false => Rect::default(),
                    },
                }
            })
            .collect()
    }

    pub(crate) fn bg_target(&self) -> backgroundpage::Target {
        let page = &self.sheet.pages[Page::Background.index()];
        backgroundpage::target(page, &self.want, &self.bg_monitors())
    }

    pub(crate) fn bg(&self) -> Cow<'_, crate::model::Settings> {
        backgroundpage::view(&self.want, &self.bg_target())
    }

    fn bg_preview(&self) -> Cow<'_, crate::model::Settings> {
        backgroundpage::preview(&self.want, &self.bg_target())
    }

    pub(crate) fn follow_use_for(&mut self) {
        let monitors = self.bg_monitors();
        let page = &mut self.sheet.pages[Page::Background.index()];
        backgroundpage::follow_use_for(page, &self.want, &monitors, &self.use_for);
        self.use_for = self.bg_target();
    }

    /// For all, every connected monitor gives up a picture of its own.
    fn set_wallpaper(&mut self, picked: String) {
        match self.bg_target() {
            Target::Desktop(n) => backgroundpage::set_for_desktop(&mut self.want, n, picked),
            Target::Monitor(plug) => {
                backgroundpage::set_for_monitor(&mut self.want, &plug, OwnKey::Wallpaper, picked)
            }
            Target::All => {
                let plugs = crate::outputwrite::plugs(self.display.model.connected());
                backgroundpage::set_for_all(&mut self.want, &plugs, picked);
            }
        }
    }

    fn for_all_monitors(&mut self, key: OwnKey) {
        let plugs = crate::outputwrite::plugs(self.display.model.connected());
        backgroundpage::clear_for_monitors(&mut self.want, &plugs, key);
    }

    /// The monitor Use for picks takes it as its own, else every connected monitor does.
    pub(crate) fn pick_position(&mut self) {
        let page = &self.sheet.pages[Page::Background.index()];
        let Some(value) = (page.combo_selected(backgroundpage::POSITION))
            .and_then(|i| crate::model::POSITIONS.get(i))
            .map(|(v, _)| v.to_string())
        else {
            return;
        };
        match self.bg_target() {
            Target::Monitor(plug) => {
                backgroundpage::set_for_monitor(&mut self.want, &plug, OwnKey::Position, value)
            }
            _ => {
                self.want.wallpaper_position = value;
                self.for_all_monitors(OwnKey::Position);
            }
        }
    }

    /// Reads and watches what only this page shows, once it opens.
    pub(crate) fn ensure_background(&mut self, ctx: &mut Ctx) {
        if registry::open(&self.sheet) != Page::Background || self.wallpaper_icons.is_some() {
            return;
        }
        self.load_wallpaper_icons(ctx);
        if let Some(path) = self.compositor_state.clone() {
            self.follow_file(&path, self.slide_moved.clone());
        }
        let had = self.wallpapers.clone();
        self.scan = self.spawn_outside(move || wallpapers::scan(&had));
        self.want_preview();
    }

    pub(crate) fn load_wallpaper_icons(&mut self, ctx: &mut Ctx) {
        let px = crate::menuhost::list_icon_px(ctx);
        self.wallpaper_icons = Some(crate::welcome::row_icons(&mut ctx.icons, px));
        self.folder_icon = ctx.icons.get("folder", px);
        let at = (px, ctx.icons.scale());
        if self.picture_icons_at != at {
            self.picture_icons.clear();
            self.picture_icons_at = at;
        }
        self.fill_wallpapers();
        self.draw_thumbs(ctx);
    }

    /// Through the shared thumbnail cache; asks for rows that left the view, or made while the page
    /// is closed, are forgotten. Runs before each draw.
    pub(crate) fn ask_picture_thumbs(&mut self, ctx: &Ctx) {
        let (px, scale) = self.picture_icons_at;
        let shown = px != 0
            && registry::open(&self.sheet) == Page::Background
            && !backgroundpage::slideshow(&self.bg());
        let wanted: Vec<PathBuf> = match shown {
            true => backgroundpage::pictures_in_view(
                &self.sheet.pages[Page::Background.index()],
                &self.list_rows,
                &self.wallpapers,
                &ctx.forms().controls(),
            )
            .into_iter()
            .filter(|p| !self.picture_icons.contains_key(*p))
            .cloned()
            .collect(),
            false => Vec::new(),
        };
        if self.picture_thumbs.is_none() && !wanted.is_empty() {
            let Some(wake) = self.waker.clone() else {
                return;
            };
            let setting = self.want.thumbnail_setting();
            self.picture_thumbs = Some(Thumbs::with_setting(setting, wake));
        }
        if let Some(t) = self.picture_thumbs.as_mut() {
            t.ask_only(wanted, scale);
        }
    }

    /// Whether any arrived.
    pub(crate) fn take_picture_thumbs(&mut self) -> bool {
        let Some(t) = self.picture_thumbs.as_mut() else {
            return false;
        };
        let (px, scale) = self.picture_icons_at;
        // Home's thumbnailers landed late: the next draw asks again for what got none.
        let mut any = t.take_let_go();
        for done in t.drain().into_iter().filter(|d| d.scale == scale) {
            let icon = backgroundpage::picture_icon(&done.thumb, px, scale);
            self.picture_icons.insert(done.path, Rc::new(icon));
            any = true;
        }
        if any && !backgroundpage::slideshow(&self.bg()) {
            backgroundpage::set_pictures(
                &mut self.sheet.pages[Page::Background.index()],
                &self.list_rows,
                &self.wallpapers,
                &self.picture_icons,
            );
        }
        any
    }

    /// In the glass colour and mode `want` draws in now; [`Self::thumbs_follow_glass`] redraws them.
    pub(crate) fn draw_thumbs(&mut self, ctx: &Ctx) {
        let (px, scale) = (crate::menuhost::list_icon_px(ctx), ctx.icons.scale());
        let glass = appearancepage::glass(&self.want);
        let built = self.list_rows.builtins();
        self.thumbs_for = Some((glass.color, glass.mode, built.clone()));
        self.thumbing = Some(self.spawn(move || {
            built.into_iter().map(|b| (b, backgroundpage::thumb(b, &glass, px, scale))).collect()
        }));
    }

    /// A schedule turns the mode with no event, so this runs before each draw.
    pub(crate) fn thumbs_follow_glass(&mut self, ctx: &Ctx) {
        let glass = appearancepage::glass(&self.want);
        if self.thumbs_for.as_ref().is_some_and(|(color, mode, drawn)| {
            (*color, *mode) != (glass.color, glass.mode)
                || !self.list_rows.builtins().iter().all(|b| drawn.contains(b))
        }) {
            self.draw_thumbs(ctx);
        }
    }

    /// The pending one is scrolled into view once, when the scan lands.
    pub(crate) fn fill_wallpapers(&mut self) {
        self.follow_use_for();
        let folders = self.slide_folders();
        let target = self.bg_target();
        let (slides, slideshow) = {
            let v = self.bg();
            (backgroundpage::slideshow(&v), v.slideshow.clone())
        };
        let picked = backgroundpage::picked(&self.want, &target);
        let page = &mut self.sheet.pages[Page::Background.index()];
        if slides {
            backgroundpage::fill_folders(page, &folders, &slideshow, self.folder_icon.as_ref());
        } else {
            self.list_rows = backgroundpage::fill(
                page,
                &target,
                &self.wallpapers,
                picked,
                self.wallpaper_icons.as_ref(),
                &self.thumbs,
            );
            let listed: HashSet<&PathBuf> = self.wallpapers.iter().collect();
            self.picture_icons.retain(|p, _| listed.contains(p));
            let pictures = &self.picture_icons;
            backgroundpage::set_pictures(page, &self.list_rows, &self.wallpapers, pictures);
        }
    }

    pub(crate) fn slide_folders(&self) -> Vec<PathBuf> {
        backgroundpage::folders(&self.wallpapers, wallpapers::expand(&self.want.slideshow))
    }

    pub(crate) fn show_monitor(&mut self) {
        self.follow_use_for();
        self.want_preview();
        let bg = self.bg_preview().into_owned();
        let file = backgroundpage::monitor_file(&bg, self.listed(), self.live_slide());
        let spread = backgroundpage::spread(&self.want, &self.bg_target(), &self.bg_monitors());
        let pending =
            (self.listing.is_some() || self.decoding.is_some()) && !self.preview_overdue();
        backgroundpage::show(
            &mut self.sheet.pages[Page::Background.index()],
            &bg,
            &file,
            self.picture.as_ref(),
            spread.as_ref(),
            pending,
        );
    }

    /// Whether the preview has waited longer than [`PREVIEW_WAIT`], as for a share that hangs.
    pub(crate) fn preview_overdue(&self) -> bool {
        self.preview_asked.is_some_and(|at| at.elapsed() >= PREVIEW_WAIT)
    }

    fn preview_asks(&mut self) {
        self.preview_asked = Some(Instant::now());
        if let Some(waker) = &self.waker {
            waker.wake_after(PREVIEW_WAIT);
        }
    }

    fn listed(&self) -> &[PathBuf] {
        self.listed.as_ref().map_or(&[], |(_, p)| p.as_slice())
    }

    fn live_slide(&self) -> Option<&Path> {
        backgroundpage::live_slide(&self.loaded, &self.want, self.slide_now.as_deref())
    }

    /// After the compositor's state file changed. A read past its wait is taken on a wake.
    pub(crate) fn follow_slide(&mut self) -> bool {
        let Some(path) = self.compositor_state.clone() else {
            return false;
        };
        let read = move || repriseconf::slideshow_picture(&path);
        let land = |a: &mut SettingsApp, now| {
            a.slide_read(now);
        };
        self.ask_home("slide", read, land).is_some_and(|now| self.slide_read(now))
    }

    /// Whether it moved.
    pub(crate) fn slide_read(&mut self, now: Option<PathBuf>) -> bool {
        if now == self.slide_now {
            return false;
        }
        self.slide_now = now;
        self.show_monitor();
        true
    }

    /// On a thread, unless it is listed, unchanged since, or being listed already.
    fn list_slide_folder(&mut self) {
        let Some(folder) = wallpapers::expand(&self.want.slideshow) else {
            self.slides_touched.store(false, Ordering::Release);
            return;
        };
        let is = |f: &PathBuf| *f == folder;
        // A change during a listing is kept for when that listing lands.
        if self.listing.as_ref().is_some_and(|(f, _)| is(f)) {
            return;
        }
        let touched = self.slides_touched.swap(false, Ordering::AcqRel);
        if !touched && self.listed.as_ref().is_some_and(|(f, _)| is(f)) {
            return;
        }
        if self.folder_watch.as_ref().is_none_or(|(f, _)| !is(f))
            && let Some(waker) = &self.waker
        {
            let (dir, touched) = (folder.clone(), self.slides_touched.clone());
            let watch = folderwatch::follow(move || vec![(dir, None)], touching(waker, touched));
            self.folder_watch = watch.map(|w| (folder.clone(), w));
        }
        let dir = folder.clone();
        self.listing = Some((folder, self.spawn(move || reprisefs::pictures::in_folder(&dir))));
        self.preview_asks();
    }

    /// The Picture / Slideshow combo moved: a slideshow starts on [`backgroundpage::slideshow_start`] (else Pictures), and Picture keeps the folder it leaves for the next switch.
    pub(crate) fn pick_mode(&mut self) {
        let page = &self.sheet.pages[Page::Background.index()];
        let slides = page.combo_selected(backgroundpage::MODE) == Some(1);
        if slides == backgroundpage::slideshow(&self.want) {
            return;
        }
        if slides {
            self.for_all_monitors(OwnKey::Wallpaper);
            self.want.slideshow =
                backgroundpage::slideshow_start(&self.last_slideshow, &self.want.wallpaper)
                    .unwrap_or_else(|| wallpapers::start_dir().to_string_lossy().into_owned());
        } else {
            self.last_slideshow = std::mem::take(&mut self.want.slideshow);
            if let Some(edits) = &mut self.state_unread {
                edits.slideshow = true;
            }
            let folder = self.last_slideshow.clone();
            self.keep_state(|e| e.slideshow(&folder));
        }
        self.fill_wallpapers();
    }

    /// The file the config already names keeps its spelling (`~/...`).
    pub(crate) fn pick_wallpaper(&mut self) {
        let row = backgroundpage::selected(&self.sheet.pages[Page::Background.index()]);
        if backgroundpage::slideshow(&self.bg()) {
            let folders = self.slide_folders();
            if let Some(f) = row.and_then(|i| folders.get(i)) {
                if wallpapers::expand(&self.want.slideshow).as_ref() != Some(f) {
                    self.want.slideshow = f.to_string_lossy().into_owned();
                }
                self.for_all_monitors(OwnKey::Wallpaper);
            }
            return;
        }
        let picked = match row.and_then(|i| self.list_rows.row(i)) {
            Some(backgroundpage::Row::Builtin(b)) => {
                self.set_wallpaper(b.uri());
                return;
            }
            Some(backgroundpage::Row::None) if matches!(self.bg_target(), Target::Monitor(_)) => {
                self.set_wallpaper(repriseconf::config::PLAIN_WALLPAPER.into());
                return;
            }
            Some(backgroundpage::Row::Picture(i)) => self.wallpapers.get(i).cloned(),
            _ => None,
        };
        if picked.is_some() && picked == wallpapers::expand(&self.bg().wallpaper) {
            return self.pick_shown();
        }
        self.set_wallpaper(picked.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
    }

    /// For a pick of the file already shown, which keeps the config's spelling: every monitor takes
    /// the one for all, and a monitor showing the shared one takes it as its own.
    fn pick_shown(&mut self) {
        match self.bg_target() {
            Target::All => self.for_all_monitors(OwnKey::Wallpaper),
            Target::Monitor(_) => {
                let shown = self.bg().wallpaper.clone();
                self.set_wallpaper(shown);
            }
            Target::Desktop(_) => {}
        }
    }

    /// It joins the list if absent, keeping the config's spelling.
    pub(crate) fn browsed(&mut self, path: PathBuf) {
        let text = match path_text(&path) {
            Ok(text) => text,
            Err(why) => return self.fail(&why),
        };
        // The dialog has just listed `path`, and the rows it is held to
        // are local folders the scan read, so the disk answers at once.
        wallpapers::place(&mut self.wallpapers, &path);
        if wallpapers::expand(&self.bg().wallpaper).as_ref() != Some(&path) {
            self.set_wallpaper(text);
        } else {
            self.pick_shown();
        }
        self.fill_wallpapers();
        pages::follow(&mut self.sheet, &self.want);
        self.show_monitor();
    }

    pub(crate) fn slide_folder(&mut self, path: PathBuf) {
        let text = match path_text(&path) {
            Ok(text) => text,
            Err(why) => return self.fail(&why),
        };
        if wallpapers::expand(&self.want.slideshow).as_ref() != Some(&path) {
            self.want.slideshow = text;
        }
        self.for_all_monitors(OwnKey::Wallpaper);
        self.fill_wallpapers();
        pages::follow(&mut self.sheet, &self.want);
        self.show_monitor();
    }

    /// One decode at a time, unless it is overdue: its end calls this again. A slideshow folder is
    /// listed first. Nothing before the page first opens.
    pub(crate) fn want_preview(&mut self) {
        if self.wallpaper_icons.is_none() {
            return;
        }
        self.list_slide_folder();
        let want =
            backgroundpage::monitor_file(&self.bg_preview(), self.listed(), self.live_slide());
        let shown = self.picture.as_ref().map(|p| p.path.as_str());
        let busy = (self.decoding.as_ref())
            .is_some_and(|(asked, _)| *asked == want || !self.preview_overdue());
        if backgroundpage::needs_decode(&want, shown, busy) {
            let file = want.clone();
            self.decoding = Some((want, self.spawn(move || backgroundpage::decode(&file))));
            self.preview_asks();
        }
    }
}
