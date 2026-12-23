use super::IconTheme;
use super::decode::{decode, held_count, held_misses_over};
use super::own::{self, Badged, Own, Sharp};
use crate::raster::Canvas;
use std::cell::{Cell, LazyCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Cache key for one lookup; extra directories are part of it, since the same name from
/// different `IconThemePath`s is a different icon.
fn cache_key(name: &str, extra: &[PathBuf]) -> String {
    if extra.is_empty() {
        return name.to_string();
    }
    let mut key = String::from(name);
    for dir in extra {
        key.push('\0');
        key.push_str(&dir.to_string_lossy());
    }
    key
}

/// The theme, read on first use by [`IconCache::deferred`]'s closure.
type Theme = LazyCell<Arc<IconTheme>, Box<dyn FnOnce() -> Arc<IconTheme> + Send>>;

/// Decoded icons by `(name, px, scale)`. Misses are cached as `None`, and forgotten once the
/// SVG decoder draws again after a wait. `get_shared` costs a refcount; `get` copies.
pub struct IconCache {
    theme: Theme,
    cache: HashMap<(String, i32, i32), Option<Arc<Canvas>>>,
    /// The canvas scale icons come back at; see [`IconCache::set_scale`].
    scale: i32,
    /// `has` answers by name: folder scans ask per candidate name per file.
    known: RefCell<HashMap<String, bool>>,
    /// Device px `has` decodes a name at ([`IconCache::set_probe_px`]).
    probe_px: i32,
    /// The image `has` decoded for a name and its device px, until the first fetch at that size
    /// takes it.
    probed: RefCell<HashMap<String, (i32, Canvas)>>,
    /// Entries of `cache` by [`Kind`], kept for the caps.
    pub(super) counts: [usize; 3],
    pub(super) file_cap: usize,
    /// Times the icon files were dropped at their cap; see [`IconCache::file_drops`].
    file_drops: u64,
    /// Icon files and theme names [`IconCache::get_unread`] lacked, until
    /// [`IconCache::take_wanted`].
    wanted: Vec<(String, i32)>,
    /// Theme names (and px) wanted until [`IconCache::put_icons`] brings them, with the
    /// [`held_count`] when they were wanted.
    pending: HashMap<(String, i32), u64>,
    /// Times [`IconCache::get_unread`] answered None; see [`IconCache::waits`].
    waits: u64,
    /// Names [`IconCache::has_unread`] counted without decoding, until a decode at the probe
    /// size says whether they decode.
    guessed: RefCell<HashSet<String>>,
    /// Guessed names that turned out to decode at no size; see [`IconCache::take_refused`].
    refused: Vec<String>,
    /// The count of icons the SVG decoder could not draw yet when the misses in `cache`, and the
    /// names `known` not to decode, were last forgotten ([`IconCache::forget_held_misses`]).
    held_seen: u64,
    known_held_seen: Cell<u64>,
}

/// Names come from peers, so every set is bounded: past its cap a set is dropped whole and
/// rebuilt. Each kind is counted apart, so made-up names never evict the icons on screen and
/// theme lookups never evict the icon files a host decoded off its loop.
pub(super) const HIT_CAP: usize = 2048;
pub(super) const MISS_CAP: usize = 512;
const FILE_CAP: usize = 2048;

/// What a `cache` entry counts against: a theme icon, a miss, or an icon file decoded.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Hit = 0,
    Miss = 1,
    File = 2,
}

impl Kind {
    fn of(key: &str, canvas: &Option<Arc<Canvas>>) -> Kind {
        match canvas {
            None => Kind::Miss,
            Some(_) if key.starts_with('/') => Kind::File,
            Some(_) => Kind::Hit,
        }
    }
}

impl IconCache {
    pub fn new(theme: IconTheme) -> IconCache {
        IconCache::sharing(Arc::new(theme))
    }

    /// An empty cache looking names up in `theme`, which another cache may use too.
    pub fn sharing(theme: Arc<IconTheme>) -> IconCache {
        IconCache::with(Box::new(|| theme))
    }

    /// An empty cache that calls `read` for its theme when a name is first looked up.
    pub fn deferred(read: impl FnOnce() -> IconTheme + Send + 'static) -> IconCache {
        IconCache::with(Box::new(|| Arc::new(read())))
    }

    fn with(read: Box<dyn FnOnce() -> Arc<IconTheme> + Send>) -> IconCache {
        IconCache {
            theme: LazyCell::new(read),
            cache: HashMap::new(),
            scale: 1,
            known: RefCell::new(HashMap::new()),
            probe_px: PROBE_PX,
            probed: RefCell::new(HashMap::new()),
            counts: [0; 3],
            file_cap: FILE_CAP,
            file_drops: 0,
            wanted: Vec::new(),
            pending: HashMap::new(),
            waits: 0,
            guessed: RefCell::new(HashSet::new()),
            refused: Vec::new(),
            held_seen: 0,
            known_held_seen: Cell::new(0),
        }
    }

    /// Looks names up in `theme` from now on. Icon files decoded, and what
    /// [`IconCache::take_wanted`] has yet to hand out, stay.
    pub fn set_theme(&mut self, theme: IconTheme) {
        self.theme = LazyCell::new(Box::new(|| Arc::new(theme)));
        self.known.get_mut().clear();
        self.probed.get_mut().clear();
        self.pending.clear();
        self.guessed.get_mut().clear();
        self.cache.retain(|k, _| k.0.starts_with('/'));
        self.counts = [0; 3];
        for (k, v) in &self.cache {
            self.counts[Kind::of(&k.0, v) as usize] += 1;
        }
    }

    /// [`IconCache::set_theme`] with the current theme read afresh ([`IconTheme::reload`]).
    pub fn reload(&mut self) {
        let theme = self.theme.reload();
        self.set_theme(theme);
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    /// Make every later `get` return a canvas at `scale` (at least 1): a `px` icon loads at `px
    /// * scale` device pixels and keeps its logical `px`. The compositor keeps 1.
    pub fn set_scale(&mut self, scale: i32) {
        self.scale = scale.max(1);
    }

    /// Device pixels per logical pixel the program's windows draw at.
    pub fn scale(&self) -> i32 {
        self.scale
    }

    /// `has` decodes at `px` device px from now on: the size the host fetches the names it asks
    /// about at, so the first fetch at that size reads no file.
    pub fn set_probe_px(&mut self, px: i32) {
        self.probe_px = px.max(1);
    }

    pub fn probe_px(&self) -> i32 {
        self.probe_px
    }

    pub(super) fn insert(&mut self, key: (String, i32, i32), canvas: Option<Arc<Canvas>>) {
        self.make_room(Kind::of(&key.0, &canvas), 1);
        self.insert_unchecked(key, canvas);
    }

    /// Drops every miss once the SVG decoder draws again after it could not draw some icons for a
    /// while, as any miss may be one of those.
    fn forget_held_misses(&mut self) {
        if let Some(held) = held_misses_over(self.held_seen) {
            self.held_seen = held;
            self.cache.retain(|_, v| v.is_some());
            self.counts[Kind::Miss as usize] = 0;
        }
        self.forget_held_unknown();
    }

    /// [`IconCache::forget_held_misses`] for the names `known` not to decode.
    fn forget_held_unknown(&self) {
        if let Some(held) = held_misses_over(self.known_held_seen.get()) {
            self.known_held_seen.set(held);
            self.known.borrow_mut().retain(|_, decodes| *decodes);
        }
    }

    /// Drops every entry of `kind` unless `n` more fit under its cap.
    fn make_room(&mut self, kind: Kind, n: usize) {
        let cap = match kind {
            Kind::Hit => HIT_CAP,
            Kind::Miss => MISS_CAP,
            Kind::File => self.file_cap,
        };
        if self.counts[kind as usize] + n > cap {
            self.cache.retain(|k, v| Kind::of(&k.0, v) != kind);
            self.counts[kind as usize] = 0;
            if kind == Kind::File {
                self.file_drops += 1;
            }
        }
    }

    fn insert_unchecked(&mut self, key: (String, i32, i32), canvas: Option<Arc<Canvas>>) {
        let kind = Kind::of(&key.0, &canvas);
        self.counts[kind as usize] += 1;
        if let Some(old) = self.cache.insert(key.clone(), canvas) {
            self.counts[Kind::of(&key.0, &old) as usize] -= 1;
        }
    }

    pub fn get(&mut self, name: &str, px: i32) -> Option<Canvas> {
        self.shared(name, px, &[]).map(Arc::unwrap_or_clone)
    }

    /// `get` without the copy.
    pub fn get_shared(&mut self, name: &str, px: i32) -> Option<Arc<Canvas>> {
        self.shared(name, px, &[])
    }

    /// Takes icon file `path`'s image at `px`, made by [`decode_file`](super::decode_file) at this
    /// cache's scale, so `get(path, px)` answers without reading the file.
    pub fn put_file(&mut self, path: &str, px: i32, canvas: Option<Canvas>) {
        self.put_files(vec![(path.to_string(), px, canvas)]);
    }

    /// [`IconCache::put_file`] for one read's files at once: they all land, the cap dropping
    /// the files put in before them at most once, never one of these.
    pub fn put_files(&mut self, files: Vec<(String, i32, Option<Canvas>)>) {
        self.put_files_at(files, self.scale);
    }

    /// [`IconCache::put_files`] for images decoded at `scale`, which may no longer be the
    /// cache's own.
    pub fn put_files_at(&mut self, files: Vec<(String, i32, Option<Canvas>)>, scale: i32) {
        let files: Vec<_> = files
            .into_iter()
            .filter(|(path, px, _)| path.starts_with('/') && *px > 0)
            .map(|(path, px, canvas)| ((cache_key(&path, &[]), px, scale), canvas))
            .collect();
        let decoded = files.iter().filter(|(_, c)| c.is_some()).count();
        self.make_room(Kind::File, decoded);
        self.make_room(Kind::Miss, files.len() - decoded);
        for (key, canvas) in files {
            self.insert_unchecked(key, canvas.map(Arc::new));
        }
    }

    /// Bumped each time the cap drops every icon file put in: a host that saw it change since
    /// its puts reads again what [`IconCache::file_put`] no longer has.
    pub fn file_drops(&self) -> u64 {
        self.file_drops
    }

    /// Icon file `path` at `px` as [`IconCache::put_file`] left it, without reading the file:
    /// None when it was never put at this size and scale (or was dropped since).
    pub fn file_put(&self, path: &str, px: i32) -> Option<Option<Arc<Canvas>>> {
        self.held(path, px)
    }

    /// [`IconCache::file_put`] for a theme name too: what the cache holds for `name` at `px` and
    /// its scale, without a lookup.
    pub fn held(&self, name: &str, px: i32) -> Option<Option<Arc<Canvas>>> {
        self.cache
            .get(&(cache_key(name, &[]), px, self.scale))
            .cloned()
    }

    /// The theme `get` looks names up in, for a job loading icons with [`load_icon`] to hand
    /// to [`IconCache::put_icons`].
    pub fn theme(&self) -> Arc<IconTheme> {
        Arc::clone(&self.theme)
    }

    /// Takes icons [`load_icon`] loaded from `theme` at this cache's scale, so `get` answers
    /// them without a lookup; dropped when the cache looks names up in another theme now.
    pub fn put_icons(&mut self, theme: &Arc<IconTheme>, icons: Vec<(String, i32, Option<Canvas>)>) {
        self.put_icons_at(theme, icons, self.scale);
    }

    /// [`IconCache::put_icons`] for icons loaded at `scale`, which may no longer be the cache's
    /// own: they answer at that scale, and the names wanted at this one are asked for again.
    pub fn put_icons_at(
        &mut self,
        theme: &Arc<IconTheme>,
        icons: Vec<(String, i32, Option<Canvas>)>,
        scale: i32,
    ) {
        if !Arc::ptr_eq(theme, &self.theme) {
            return;
        }
        for (name, px, canvas) in icons {
            let key = (cache_key(&name, &[]), px, scale);
            let wanted_at = self.pending.remove(&(name.clone(), px));
            // A miss while the SVG decoder could not draw may be one it draws later: the guess
            // stands, and the miss goes once the decoder draws again.
            let held = canvas.is_none() && wanted_at.is_some_and(|at| at != held_count());
            if px == self.probe_px && self.guessed.get_mut().remove(&name) && !held {
                self.settle_guess(name, canvas.is_some());
            }
            if !self.cache.contains_key(&key) {
                self.insert(key, canvas.map(Arc::new));
            }
        }
    }

    /// A guessed name's decode came back: one that failed no longer counts for `has`.
    fn settle_guess(&mut self, name: String, decodes: bool) {
        if !decodes {
            self.known.get_mut().insert(name.clone(), false);
            self.refused.push(name);
        }
    }

    /// `name` counts for [`IconCache::has`] and [`IconCache::has_unread`] as a name that decodes at
    /// no size, until the theme changes: a host that saw it land broken picks the next name.
    pub fn refuse(&mut self, name: &str) {
        self.known.get_mut().insert(name.to_string(), false);
    }

    /// The names [`IconCache::has_unread`] counted that turned out to decode at no size, since the
    /// last call: a host picks again where one of them was picked.
    pub fn take_refused(&mut self) -> Vec<String> {
        std::mem::take(&mut self.refused)
    }

    /// [`IconCache::get_shared`] for a host whose loop must neither wait on a mount nor draw an
    /// SVG: None while `name` at `px` is not ready. An icon file not put yet, and a theme icon
    /// whose file is an SVG or a large PNG, go on [`IconCache::take_wanted`]; other theme icons
    /// load here as `get_shared` loads them.
    pub fn get_unread(&mut self, name: &str, px: i32) -> Option<Option<Arc<Canvas>>> {
        let got = if name.starts_with('/') {
            self.file_unread(name, px)
        } else {
            self.lookup(name, px, &[], true, true)
        };
        if got.is_none() {
            self.waits += 1;
        }
        got
    }

    fn file_unread(&mut self, name: &str, px: i32) -> Option<Option<Arc<Canvas>>> {
        if px <= 0 {
            return Some(None);
        }
        self.forget_held_misses();
        let put = self.file_put(name, px);
        if put.is_none() {
            self.want(name, px);
        }
        put
    }

    fn want(&mut self, name: &str, px: i32) {
        if !self.wanted.iter().any(|(f, p)| f == name && *p == px) {
            self.wanted.push((name.to_string(), px));
        }
    }

    /// Icon files `files` may be new or other ones: each held at this scale goes on
    /// [`IconCache::take_wanted`], one that was missing too, and what is held answers until the
    /// host puts it again.
    pub fn read_files_again<'a>(&mut self, files: impl IntoIterator<Item = &'a str>) {
        let files: HashSet<&str> = files.into_iter().filter(|f| f.starts_with('/')).collect();
        let held: Vec<(String, i32)> = (self.cache.keys())
            .filter(|(f, _, scale)| *scale == self.scale && files.contains(f.as_str()))
            .map(|(f, px, _)| (f.clone(), *px))
            .collect();
        for (file, px) in held {
            self.want(&file, px);
        }
    }

    /// How many times [`IconCache::get_unread`] has answered None: a host that reads it before
    /// and after a draw learns whether the draw showed something in an icon's place.
    pub fn waits(&self) -> u64 {
        self.waits
    }

    /// The icon files and theme names (with px) [`IconCache::get_unread`] lacked since the last
    /// call, each once: the host loads a file with [`decode_file`](super::decode_file) for
    /// [`IconCache::put_file`] and a name with [`load_icon`] for [`IconCache::put_icons`], off
    /// its loop.
    pub fn take_wanted(&mut self) -> Vec<(String, i32)> {
        let px = self.probe_px;
        let guessed: Vec<String> = self.guessed.get_mut().iter().cloned().collect();
        for name in guessed {
            let wanted = (name.clone(), px);
            if self.pending.contains_key(&wanted) {
                continue;
            }
            match self.cache.get(&(cache_key(&name, &[]), px, self.scale)) {
                Some(art) => {
                    let decodes = art.is_some();
                    self.guessed.get_mut().remove(&name);
                    self.settle_guess(name, decodes);
                }
                None => {
                    self.want(&name, px);
                    self.pending.insert(wanted, held_count());
                }
            }
        }
        std::mem::take(&mut self.wanted)
    }

    pub fn theme_name(&self) -> String {
        self.theme.chain.first().cloned().unwrap_or_default()
    }

    /// Whether the theme chain has a file of `name` that decodes, at any size: a name whose
    /// files are all broken gives way to the next name a caller tries. A name Reprise draws
    /// itself ([`Own`], [`own::last`]) always counts.
    pub fn has(&self, name: &str) -> bool {
        self.has_with(name, false)
    }

    /// [`IconCache::has`] for a loop that draws no SVG: a name whose file is an SVG or a large
    /// PNG counts as one that decodes, without decoding it.
    pub fn has_unread(&self, name: &str) -> bool {
        self.has_with(name, true)
    }

    /// [`IconTheme::rank`]: `names`, alternatives for one icon, in the order to try them.
    pub fn rank<'a>(&self, names: &[&'a str]) -> Vec<&'a str> {
        self.theme.rank(names)
    }

    fn has_with(&self, name: &str, defer: bool) -> bool {
        if Own::of(name).is_some() || Badged::of(name).is_some() || own::last(name).is_some() {
            return true;
        }
        self.forget_held_unknown();
        if let Some(&known) = self.known.borrow().get(name) {
            return known;
        }
        let px = self.probe_px;
        let sharp = Sharp::of(name);
        let names = sharp
            .as_ref()
            .map_or(std::slice::from_ref(&name), |s| s.names);
        let found = (names.iter()).find_map(|n| {
            (self.theme).find_colour_first(n, px, 1, &[], |p| take(&p, px, defer), glyph(n, true))
        });
        let (found, art) = match found {
            Some(Found::Art(art)) => (true, Some(art)),
            Some(Found::Costly) => (true, None),
            Some(Found::Held) | None => (false, None),
        };
        let mut known = self.known.borrow_mut();
        let mut probed = self.probed.borrow_mut();
        // Peer-driven names: bounded like the cache's misses, dropped whole at the cap.
        if known.len() >= HIT_CAP {
            known.clear();
            probed.clear();
            self.guessed.borrow_mut().clear();
        }
        known.insert(name.to_string(), found);
        if found && art.is_none() {
            self.guessed.borrow_mut().insert(name.to_string());
        }
        // `lookup` never takes a probe for a [`Sharp`] name.
        if let (Some(art), None) = (art, &sharp) {
            probed.insert(name.to_string(), (px, art));
        }
        found
    }

    /// A tray or notification icon: `name` is an icon name or an absolute path, `extra`
    /// directories (`IconThemePath`) are searched first, and a theme's glyph stays a glyph, for
    /// the bar to ink.
    pub fn get_with_extra(&mut self, name: &str, px: i32, extra: &[PathBuf]) -> Option<Canvas> {
        let found = self.lookup(name, px, extra, false, false).flatten();
        found.map(Arc::unwrap_or_clone)
    }

    fn shared(&mut self, name: &str, px: i32, extra: &[PathBuf]) -> Option<Arc<Canvas>> {
        self.lookup(name, px, extra, false, true).flatten()
    }

    /// `name` at `px` from the cache, else looked up and loaded; with `defer`, None for a theme
    /// icon whose file [`costly`] judges, put on `wanted` instead of decoded. `colour_first` as
    /// in [`load_with_extra`].
    fn lookup(
        &mut self,
        name: &str,
        px: i32,
        extra: &[PathBuf],
        defer: bool,
        colour_first: bool,
    ) -> Option<Option<Arc<Canvas>>> {
        if !loadable(name, px) {
            return Some(None);
        }
        self.forget_held_misses();
        let mut key = cache_key(name, extra);
        if !colour_first {
            key.push_str("\0glyph");
        }
        let key = (key, px, self.scale);
        if let Some(hit) = self.cache.get(&key) {
            return Some(hit.clone());
        }
        let wanted = (name.to_string(), px);
        if defer && self.pending.contains_key(&wanted) {
            return None;
        }
        // `has`'s decode stands in for `load_with_extra`'s, except for a [`Sharp`] name: `has`
        // never weighs its file against the slot.
        let probe = colour_first
            && extra.is_empty()
            && !name.starts_with('/')
            && bare_name(name) == name
            && Sharp::of(name).is_none();
        let probed = self.probed.get_mut();
        let hit = probe
            && probed
                .get(name)
                .is_some_and(|(at, _)| *at == px * self.scale);
        let probed = hit
            .then(|| probed.remove(name))
            .flatten()
            .map(|(_, art)| art);
        let found = match probed {
            Some(art) => Some(Found::Art(art.at_scale(self.scale))),
            None => load_with_extra(
                &self.theme,
                name,
                px,
                self.scale,
                extra,
                defer,
                colour_first,
            ),
        };
        let canvas = match found {
            Some(Found::Costly) => {
                self.want(name, px);
                self.pending.insert(wanted, held_count());
                return None;
            }
            Some(Found::Art(art)) => Some(Arc::new(art)),
            Some(Found::Held) | None => None,
        };
        self.insert(key, canvas.clone());
        Some(canvas)
    }
}

/// What a theme lookup takes from a file: its image, or, for a loop that draws no SVG, word
/// that the file is too costly to decode there. `Held` ends the lookup with no image: the SVG
/// decoder could not draw the file yet, and another file would stand in for good.
enum Found {
    Art(Canvas),
    Costly,
    Held,
}

/// Bytes past which a PNG is [`costly`]: a few hundred px a side.
const COSTLY_PNG_BYTES: u64 = 64 << 10;

/// Whether decoding `path` would hold a loop for a frame or more: an SVG (or a file named so,
/// whatever it holds), or a PNG past [`COSTLY_PNG_BYTES`].
fn costly(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case("svg") {
        return true;
    }
    ext.eq_ignore_ascii_case("png")
        && std::fs::metadata(path).is_ok_and(|m| m.len() > COSTLY_PNG_BYTES)
}

/// `path` decoded at `dpx` for a theme lookup; a failed decode gives way to the next file,
/// unless the SVG decoder could not draw meanwhile.
fn take(path: &Path, dpx: i32, defer: bool) -> Option<Found> {
    if defer && costly(path) {
        return Some(Found::Costly);
    }
    let held = held_count();
    match decode(path, dpx as u32) {
        Some(art) => Some(Found::Art(art)),
        None if held_count() != held => Some(Found::Held),
        None => None,
    }
}

/// Whether `found` is a glyph that gives way to a colour file of `name` in its theme; never
/// for a `-symbolic` name or without `colour_first`.
fn glyph(name: &str, colour_first: bool) -> impl Fn(&Found) -> bool {
    let keep = !colour_first || name.ends_with("-symbolic");
    move |f| !keep && matches!(f, Found::Art(art) if crate::icon::is_symbolic(art))
}

/// `icon`, fetched for `want` logical px with text grown by `u`, grown as the text when the theme
/// had it only smaller, up to `want`: a 16 px icon asked for at 32 px for 200% text draws at 32 px.
pub fn grown_icon(icon: Canvas, want: i32, u: crate::theme::TextUnits) -> Canvas {
    let side = u.len(icon.width as i32).min(want);
    if icon.width as i32 >= side || icon.width != icon.height {
        return icon;
    }
    icon.resample_box(side as u32, side as u32)
}

/// `name` (an icon name or an absolute path) at `px` and `scale` as [`IconCache::get`] loads it,
/// without a cache: for a job filling one through [`IconCache::put_icons`].
pub fn load_icon(theme: &IconTheme, name: &str, px: i32, scale: i32) -> Option<Canvas> {
    loadable(name, px)
        .then(|| load_with_extra(theme, name, px, scale.max(1), &[], false, true))
        .flatten()
        .and_then(|found| match found {
            Found::Art(art) => Some(art),
            Found::Costly | Found::Held => None,
        })
}

fn loadable(name: &str, px: i32) -> bool {
    // A theme icon name has no path separator; a relative path would resolve against the
    // compositor's working directory.
    !name.is_empty() && px > 0 && (name.starts_with('/') || !name.contains('/'))
}

/// `name` without the extension some `.desktop` files carry in `Icon=`; the spec says to strip it.
pub fn bare_name(name: &str) -> &str {
    name.strip_suffix(".png")
        .or_else(|| name.strip_suffix(".svg"))
        .or_else(|| name.strip_suffix(".xpm"))
        .unwrap_or(name)
}

/// The largest device px a deferring loop draws a [`Sharp`] icon at; past it a job draws it.
const DRAWN_ON_LOOP: i32 = 64;

/// The device px [`IconCache::has`] decodes a name at until a host sets its own: a list's small
/// icon size, which the theme usually has as a bitmap.
const PROBE_PX: i32 = 16;

/// `name` at `px` and `scale`; with `colour_first`, a theme's glyph gives way to its colour
/// drawing ([`IconTheme::find_colour_first`]).
fn load_with_extra(
    theme: &IconTheme,
    name: &str,
    px: i32,
    scale: i32,
    extra: &[PathBuf],
    defer: bool,
    colour_first: bool,
) -> Option<Found> {
    let dpx = px * scale;
    let found = if name.starts_with('/') {
        decode(Path::new(name), dpx as u32).map(Found::Art)
    } else {
        let bare = bare_name(name);
        // Theme lookup is in device pixels at scale 1: a 32 px request at 2x and a 32 px
        // icon at 1x want the same file. A file that fails to decode gives way to the next.
        // No name has two rules (`own::tests`).
        match (Own::of(bare), Sharp::of(bare)) {
            _ if let Some(badged) = Badged::of(bare) => {
                // Every size and spelling of the base, as any of them may be the file linked.
                let mut bases = Vec::new();
                for n in badged.base_names() {
                    let mut collect = |p: PathBuf| -> Option<()> {
                        bases.push(p);
                        None
                    };
                    theme.find_named(n, dpx, 1, extra, true, &mut collect, &|_| false);
                }
                let mut distinct = |p: PathBuf| match bases.iter().any(|b| own::same_file(b, &p)) {
                    true => None,
                    false => take(&p, dpx, defer),
                };
                let glyph = glyph(bare, colour_first);
                let theirs = theme.find_named(bare, dpx, 1, extra, true, &mut distinct, &glyph);
                if theirs.is_none() {
                    // Colour first even for the tray, as the badge never goes on a glyph
                    // (`Badged::draw`); it is sized in logical px, so it goes on after the scale.
                    let base = load_with_extra(theme, badged.base, px, scale, extra, defer, true);
                    return match base? {
                        Found::Art(c) => Some(Found::Art(badged.draw(c, dpx))),
                        other => Some(other),
                    };
                }
                theirs
            }
            (_, Some(sharp)) => {
                // `Some(None)`: the best file is too small, so the search stops at it.
                let mut theirs = |p: PathBuf| match own::too_small(&p, dpx) {
                    true => Some(None),
                    false => take(&p, dpx, defer).map(Some),
                };
                let found = (sharp.names.iter()).find_map(|n| {
                    let glyph = glyph(n, colour_first);
                    let glyph = |f: &Option<Found>| f.as_ref().is_some_and(&glyph);
                    theme.find_colour_first(n, dpx, 1, extra, &mut theirs, glyph)
                });
                found.map(|f| match f {
                    Some(f) => f,
                    None if defer && dpx > DRAWN_ON_LOOP => Found::Costly,
                    None => Found::Art((sharp.draw)(dpx)),
                })
            }
            (Some(own), None) => {
                let mut not_generic = |p: PathBuf| match own.is_generic(&p) {
                    true => None,
                    false => take(&p, dpx, defer),
                };
                let mut names = std::iter::once(bare).chain(own.aliases.iter().copied());
                let theirs = names.find_map(|n| {
                    theme.find_named(
                        n,
                        dpx,
                        1,
                        extra,
                        true,
                        &mut not_generic,
                        &glyph(n, colour_first),
                    )
                });
                theirs.or_else(|| Some(Found::Art(own.draw(dpx))))
            }
            (None, None) => {
                let take = |p: PathBuf| take(&p, dpx, defer);
                let found =
                    theme.find_colour_first(bare, dpx, 1, extra, take, glyph(bare, colour_first));
                let found = found.or_else(|| own::last(bare).map(|draw| Found::Art(draw(dpx))));
                if found.is_none() {
                    log::debug!("no icon named \"{bare}\" decodes at {dpx} px");
                }
                found
            }
        }
    };
    match found? {
        Found::Art(c) => Some(Found::Art(c.at_scale(scale))),
        other => Some(other),
    }
}
