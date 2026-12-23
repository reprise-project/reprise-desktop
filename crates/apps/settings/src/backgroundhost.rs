use crate::backgroundpage::{OwnKey, Target};
use crate::registry::{self, Page};
use crate::{SettingsApp, appearancepage, backgroundpage, displaypage, pages, wallpapers};
use repriseapp::Ctx;
use repriseapp::decode::{Decoded, Decoders};
use repriseapp::thumbs::{self, Thumbs};
use reprisekit::raster::Rect;
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl SettingsApp {
    /// The monitors the Use for list offers: every connected one, labelled as the Display page
    /// labels it, while two or more are connected.
    pub(crate) fn bg_monitors(&self) -> Vec<backgroundpage::Monitor> {
        let heads = &self.display.connected;
        if heads.len() < 2 {
            return Vec::new();
        }
        let names = displaypage::head_names(heads);
        (heads.iter().zip(&names).enumerate())
            .map(|(i, (h, name))| {
                let (w, ht) = displaypage::logical_size(h.current_mode(), h.transform, h.scale);
                let label = displaypage::head_label(i + 1, name);
                backgroundpage::Monitor {
                    name: h.name.clone(),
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

    /// What the Background page's Use for picks.
    fn bg_target(&self) -> backgroundpage::Target {
        let page = &self.sheet.pages[Page::Background.index()];
        backgroundpage::target(page, &self.want, &self.bg_monitors())
    }

    /// The pending settings as the Background page shows them, for the desktop or monitor Use for
    /// picks.
    pub(crate) fn bg(&self) -> Cow<'_, crate::model::Settings> {
        backgroundpage::view(&self.want, &self.bg_target())
    }

    /// The pending settings as the Background page's monitor shows them.
    fn bg_preview(&self) -> Cow<'_, crate::model::Settings> {
        backgroundpage::preview(&self.want, &self.bg_target())
    }

    /// Refill the Use for list and follow what it picks.
    pub(crate) fn follow_use_for(&mut self) {
        let monitors = self.bg_monitors();
        let page = &mut self.sheet.pages[Page::Background.index()];
        backgroundpage::follow_use_for(page, &self.want, &monitors);
    }

    pub(crate) fn connected_names(&self) -> Vec<String> {
        self.display
            .connected
            .iter()
            .map(|h| h.name.clone())
            .collect()
    }

    /// Make `picked` the pending wallpaper of the desktop or monitor Use for picks, or of all of
    /// them: every connected monitor then shows it, giving up a picture of its own.
    fn set_wallpaper(&mut self, picked: String) {
        match self.bg_target() {
            Target::Desktop(n) => backgroundpage::set_for_desktop(&mut self.want, n, picked),
            Target::Monitor(name) => {
                backgroundpage::set_for_monitor(&mut self.want, &name, OwnKey::Wallpaper, picked)
            }
            Target::All => {
                let names = self.connected_names();
                backgroundpage::set_for_all(&mut self.want, &names, picked);
            }
        }
    }

    /// A pick for all monitors: every connected one takes it, giving up its own `key`.
    fn for_all_monitors(&mut self, key: OwnKey) {
        let names = self.connected_names();
        backgroundpage::clear_for_monitors(&mut self.want, &names, key);
    }

    /// The Position combo moved: the monitor Use for picks takes it as its own, else it is the
    /// position for all, which every connected monitor then takes.
    pub(crate) fn pick_position(&mut self) {
        let page = &self.sheet.pages[Page::Background.index()];
        let Some(value) = (page.combo_selected(backgroundpage::POSITION))
            .and_then(|i| crate::model::POSITIONS.get(i))
            .map(|(v, _)| v.to_string())
        else {
            return;
        };
        match self.bg_target() {
            Target::Monitor(name) => {
                backgroundpage::set_for_monitor(&mut self.want, &name, OwnKey::Position, value)
            }
            _ => {
                self.want.wallpaper_position = value;
                self.for_all_monitors(OwnKey::Position);
            }
        }
    }

    /// The wallpaper list's icons and the built-ins' thumbnails at the list's icon size, then the
    /// list refilled with them.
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

    /// Asks for the thumbnails of the user's pictures the Background list shows without a row
    /// icon, through the shared thumbnail cache; asks for rows that left the view, or made while
    /// the page is closed, are forgotten. Runs before each draw.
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
            self.picture_thumbs = Some(Thumbs::new(
                Arc::new(Decoders::default_set()),
                thumbs::cache_for(setting),
                setting.external_thumbnailers,
                wake,
            ));
        }
        let Some(t) = self.picture_thumbs.as_mut() else {
            return;
        };
        let keep: HashSet<&Path> = wanted.iter().map(PathBuf::as_path).collect();
        t.retain(|p, s| s == scale && keep.contains(p));
        for p in wanted {
            t.request(p, 0, scale);
        }
        t.follow_thumbnailers();
    }

    /// The pictures' thumbnails that arrived, made row icons and put on the list. Returns whether
    /// any arrived.
    pub(crate) fn take_picture_thumbs(&mut self) -> bool {
        let Some(t) = self.picture_thumbs.as_mut() else {
            return false;
        };
        let (px, scale) = self.picture_icons_at;
        // Home's thumbnailers landed late: the next draw asks again for what got none.
        let mut any = t.take_thumbnailers_landed();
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

    /// The listed built-ins' thumbnails at the list's icon size, in the glass colour and mode
    /// `want` draws in now; [`Self::thumbs_follow_mode`] draws them again when that mode turns or
    /// the list gains a built-in.
    pub(crate) fn draw_thumbs(&mut self, ctx: &Ctx) {
        let (px, scale) = (crate::menuhost::list_icon_px(ctx), ctx.icons.scale());
        let glass = appearancepage::glass(&self.want);
        let built = self.list_rows.builtins();
        self.thumbs_for = Some((glass.mode, built.clone()));
        self.thumbing = Some(self.spawn(move || {
            built
                .into_iter()
                .map(|b| (b, backgroundpage::thumb(b, &glass, px, scale)))
                .collect()
        }));
    }

    /// Draw the thumbnails again once `want`'s mode draws otherwise than they were drawn, as a
    /// schedule does with no event, or the list shows a built-in they were not drawn for; runs
    /// before each draw.
    pub(crate) fn thumbs_follow_mode(&mut self, ctx: &Ctx) {
        let mode = appearancepage::glass(&self.want).mode;
        if self.thumbs_for.as_ref().is_some_and(|(m, drawn)| {
            *m != mode || !self.list_rows.builtins().iter().all(|b| drawn.contains(b))
        }) {
            self.draw_thumbs(ctx);
        }
    }

    /// Refill the Background list from `wallpapers` with the pending one picked and scrolled into
    /// view (once, when the scan lands).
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
        let bg = self.bg_preview().into_owned();
        let file = backgroundpage::monitor_file(&bg, self.listed(), self.live_slide());
        let spread = backgroundpage::spread(&self.want, &self.bg_target(), &self.bg_monitors());
        backgroundpage::show(
            &mut self.sheet.pages[Page::Background.index()],
            &bg,
            &file,
            self.picture.as_ref(),
            spread.as_ref(),
            self.listing.is_some() || self.decoding.is_some(),
        );
    }

    fn listed(&self) -> &[PathBuf] {
        self.listed.as_ref().map_or(&[], |(_, p)| p.as_slice())
    }

    fn live_slide(&self) -> Option<&Path> {
        backgroundpage::live_slide(&self.loaded, &self.want, self.slide_now.as_deref())
    }

    /// The compositor's state file changed: reread the picture its slideshow shows on
    /// [`SettingsApp::home`] and, when it moved, put it on the monitor. A read past its wait is
    /// taken on a wake.
    pub(crate) fn follow_slide(&mut self) -> bool {
        let Some(path) = self.compositor_state.clone() else {
            return false;
        };
        let read = move || repriseconf::slideshow_picture(&path);
        match self.ask_home("slide", |l| &l.slide, read) {
            Some(now) => self.slide_read(now),
            None => false,
        }
    }

    /// Takes the slideshow's picture as [`SettingsApp::follow_slide`] read it; whether it moved.
    pub(crate) fn slide_read(&mut self, now: Option<PathBuf>) -> bool {
        if now == self.slide_now {
            return false;
        }
        self.slide_now = now;
        self.want_preview();
        self.show_monitor();
        true
    }

    /// List the pending slideshow folder on a thread unless it is listed, unchanged since, or being listed already.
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
        if let Some(w) = &mut self.folder_watch {
            w.follow(&folder);
        }
        let dir = folder.clone();
        self.listing = Some((
            folder,
            self.spawn(move || reprisefs::pictures::in_folder(&dir)),
        ));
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

    /// A Background row was picked; the file the config already names keeps its spelling (`~/...`).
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
        self.set_wallpaper(
            picked
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
    }

    /// The file Use for's pick already shows was picked, in the config's spelling: every monitor
    /// takes the one for all, and a monitor showing the shared one takes it as its own.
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

    /// Browse... picked `path`: it joins the list if absent and becomes pending, keeping the config's spelling.
    pub(crate) fn browsed(&mut self, path: PathBuf) {
        // The dialog has just listed `path`, and the rows it is held to
        // are local folders the scan read, so the disk answers at once.
        wallpapers::place(&mut self.wallpapers, &path);
        if wallpapers::expand(&self.bg().wallpaper).as_ref() != Some(&path) {
            self.set_wallpaper(path.to_string_lossy().into_owned());
        } else {
            self.pick_shown();
        }
        self.fill_wallpapers();
        self.want_preview();
        pages::follow(&mut self.sheet, &self.want);
        self.show_monitor();
    }

    /// Browse... picked the slideshow folder `path`.
    pub(crate) fn slide_folder(&mut self, path: PathBuf) {
        if wallpapers::expand(&self.want.slideshow).as_ref() != Some(&path) {
            self.want.slideshow = path.to_string_lossy().into_owned();
        }
        self.for_all_monitors(OwnKey::Wallpaper);
        self.fill_wallpapers();
        self.want_preview();
        pages::follow(&mut self.sheet, &self.want);
        self.show_monitor();
    }

    /// Decode the pending wallpaper for the monitor unless shown or a decode is under way; that one's end calls this again. A slideshow folder is listed first.
    pub(crate) fn want_preview(&mut self) {
        self.list_slide_folder();
        let want =
            backgroundpage::monitor_file(&self.bg_preview(), self.listed(), self.live_slide());
        let Some(file) = backgroundpage::next_decode(
            &want,
            self.picture.as_ref().map(|p| p.path.as_str()),
            self.decoding.is_some(),
        ) else {
            return;
        };
        // A built-in is drawn at the screen's shape, as large as a picture is decoded, so fine lines shrink smoothly.
        let rx = match backgroundpage::builtin(&want) {
            Some(b) => self.spawn(move || {
                let (w, h) = backgroundpage::DECODE_MAX;
                let canvas = backgroundpage::draw_builtin(b, &Default::default(), w, h);
                Some(Decoded {
                    canvas,
                    width: w,
                    height: h,
                    profile: Default::default(),
                })
            }),
            None => self.spawn(move || {
                let kept = repriseconf::backgrounds_path();
                let file = reprisefs::keptpicture::standing(&kept, &file);
                Decoders::default_set().decode_file(&file, backgroundpage::DECODE_MAX)
            }),
        };
        self.decoding = Some((want, rx));
    }
}
