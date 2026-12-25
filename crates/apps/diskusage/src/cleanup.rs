//! The Clean Up box over [`reprisefs::cleanup`]'s parts. Program caches, the last one, gets a row
//! per cache once it is counted: its check sets theirs, and is set while all of theirs are.

use repriseapp::{Poster, Waker};
use reprisefs::cleanup::{Cache, Found, JOURNAL_DAYS, Packages, Part, Places, Uncleaned};
use reprisefs::props::short_size;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{BAND_ABOVE, CANCEL, Control, Form, Item, OK};
use reprisekit::controls::listbox::{self, ListBox};
use reprisekit::controls::msgbox::Message;
use reprisekit::icontheme::IconCache;
use reprisekit::raster::Rect;
use reprisekit::theme::TextUnits;
use reprisekit::tr;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

pub const CLIENT_W: i32 = 380;
const MARGIN: i32 = 10;
const DRIVE_PX: i32 = 32;
const INTRO_X: i32 = MARGIN + DRIVE_PX + 10;
const LABEL_Y: i32 = MARGIN + DRIVE_PX + 10;
const LIST_Y: i32 = LABEL_Y + 16;
/// The list's frame and the slack that keeps every row in view when the rows grow with the text.
const LIST_EXTRA: i32 = 8;
const ABOUT_H: i32 = 70;

const DRIVE: &str = "drive";
const LIST: &str = "parts";
const TOTAL: &str = "total";
const ABOUT: &str = "about";

pub struct Cleaned {
    pub part: Part,
    /// Bytes gone: the confirmed size, or for a part that failed what a count afterwards misses.
    /// None of the crash dumps go.
    pub freed: u64,
    pub left: Option<Uncleaned>,
}

impl Cleaned {
    /// Why some of it stays; None as well where the password prompt was dismissed.
    pub fn failure(&self) -> Option<String> {
        Some(match self.left.as_ref()? {
            Uncleaned::Dismissed => return None,
            Uncleaned::NotAllowed => tr!("cleanup-not-allowed"),
            Uncleaned::Held => tr!("cleanup-held"),
            Uncleaned::Failed(e) => e.to_string(),
        })
    }
}

fn icon_name(p: Part) -> &'static str {
    match p {
        Part::RecycleBin => "user-trash-full",
        Part::Thumbnails => "image-x-generic",
        Part::Caches => "folder",
        Part::Coredumps => "application-x-executable",
        Part::Flatpak | Part::Packages => "package-x-generic",
        Part::Journals => "text-x-generic",
    }
}

pub fn name(p: Part) -> String {
    match p {
        Part::RecycleBin => tr!("cleanup-recycle-bin"),
        Part::Thumbnails => tr!("cleanup-thumbnails"),
        Part::Caches => tr!("cleanup-caches"),
        Part::Coredumps => tr!("cleanup-coredumps"),
        Part::Flatpak => tr!("cleanup-flatpak"),
        Part::Packages => tr!("cleanup-packages"),
        Part::Journals => tr!("cleanup-journals"),
    }
}

/// `held`: a prepared update needs the packages ([`Found::held`]).
fn about(p: Part, places: &Places, held: bool) -> String {
    match p {
        Part::RecycleBin => tr!("cleanup-about-recycle-bin"),
        Part::Thumbnails => tr!("cleanup-about-thumbnails"),
        Part::Caches => tr!("cleanup-about-caches"),
        Part::Coredumps => tr!("cleanup-about-coredumps"),
        Part::Flatpak => tr!("cleanup-about-flatpak"),
        Part::Packages if held => tr!("cleanup-about-packages-held"),
        Part::Packages => match places.packages {
            Some(Packages::Apt { .. }) => tr!("cleanup-about-packages-apt"),
            _ => tr!("cleanup-about-packages-pacman"),
        },
        Part::Journals => tr!("cleanup-about-journals", days = JOURNAL_DAYS),
    }
}

/// The confirm box's line saying which of a part's files the system's own tool takes.
fn taken(p: Part, places: &Places) -> Option<String> {
    match p {
        Part::Packages => Some(match places.packages {
            Some(Packages::Apt { .. }) => tr!("cleanup-confirm-packages-apt"),
            _ => tr!("cleanup-confirm-packages-pacman"),
        }),
        Part::Journals => Some(tr!("cleanup-confirm-journals", days = JOURNAL_DAYS)),
        _ => None,
    }
}

/// The rows for caches in view under the parts; the list scrolls to the rest.
const CACHES_SHOWN: usize = 3;

fn list_h(parts: usize) -> i32 {
    listbox::ROW_H * (parts + CACHES_SHOWN) as i32 + LIST_EXTRA
}

/// The most characters of a cache's name shown; a longer one ends in an ellipsis.
const NAME_MAX: usize = 60;

/// The name of a cache's entry in the cache folder, which its program chose.
fn cache_name(c: &Cache) -> Option<String> {
    let name = c.name()?.to_string_lossy();
    let shown = reprisefs::names::shown_line(&name, NAME_MAX + 1);
    Some(match shown.char_indices().nth(NAME_MAX - 1) {
        Some((cut, _)) if shown.chars().count() > NAME_MAX => format!("{}\u{2026}", &shown[..cut]),
        _ => shown,
    })
}

fn cache_row(c: &Cache) -> String {
    match cache_name(c) {
        Some(name) => tr!("cleanup-cache", name = name),
        None => tr!("cleanup-cache-others"),
    }
}

/// At 100% text. A `banded` box holds its buttons [`BAND_ABOVE`] lower, under the band's rule.
pub fn client(parts: usize, banded: bool) -> (i32, i32) {
    let about_y = LIST_Y + list_h(parts) + 30;
    let room = if banded { BAND_ABOVE } else { 0 };
    (CLIENT_W, about_y + ABOUT_H + 8 + room + BUTTON_H + 8)
}

pub struct Cleanup {
    pub form: Form,
    /// Laid out for a look with a button band ([`client`]).
    pub banded: bool,
    pub places: Places,
    /// The parts offered, each with its count once it is in.
    pub parts: Vec<(Part, Option<Found>)>,
    /// Program caches' check when [`Cleanup::sync`] last saw it.
    seen_caches: bool,
    /// Whether polkit asks the user for their own password: OK then wears no shield.
    pub admin: bool,
    /// Its own, so a count that lands after this box closed reaches no other one.
    counts: Option<Receiver<(Part, Found)>>,
    /// The row last picked or pointed at; a cache's row counts as Program caches'.
    described: Part,
    /// The row [`Cleanup::sync`] last saw picked, so a new pick takes the description.
    seen_row: Option<usize>,
    pub icon_px: i32,
    /// Set when the box goes, so its count stops.
    pub stop: Arc<AtomicBool>,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// What is checked as Clean Up opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// The parts of [`Part::checked_first`].
    Usual,
    /// Only the unused Flatpak runtimes, which an uninstall left.
    Runtimes,
}

impl First {
    fn checks(self, part: Part) -> bool {
        match self {
            First::Usual => part.checked_first(),
            First::Runtimes => part == Part::Flatpak,
        }
    }
}

impl Cleanup {
    pub fn new(places: Places, first: First, banded: bool) -> Cleanup {
        let parts: Vec<(Part, Option<Found>)> =
            places.parts().into_iter().map(|p| (p, None)).collect();
        let (w, h) = client(parts.len(), banded);
        let inner = CLIENT_W - 2 * MARGIN;
        let n = parts.len();
        let on = match first {
            First::Usual => 0,
            First::Runtimes => (parts.iter().position(|(p, _)| *p == Part::Flatpak)).unwrap_or(0),
        };
        let mut list = ListBox::new(parts.iter().map(|(p, _)| name(*p)).collect(), Some(on));
        list.checks = parts.iter().map(|(p, _)| first.checks(*p)).collect();
        list.detail = vec![tr!("cleanup-counting"); n];
        list.greyed = vec![false; n];
        list.greyed_unavailable = true;
        list.detail_right = true;
        let files = tr!("cleanup-files");
        let mut items = vec![
            Item::picture(DRIVE, Rect::new(MARGIN, MARGIN, DRIVE_PX, DRIVE_PX), None),
            Item::lines(
                "intro",
                Rect::new(INTRO_X, MARGIN, CLIENT_W - INTRO_X - MARGIN, DRIVE_PX),
                &[&tr!("cleanup-intro")],
            ),
            Item::label_at("files", MARGIN, LABEL_Y, inner, &files),
            Item::new(
                LIST,
                Rect::new(MARGIN, LIST_Y, inner, list_h(n)),
                Control::ListBox { list, icons: vec![None; n] },
            )
            .named(reprisekit::text::split_mnemonic(&files).0.trim_end_matches([':', ' '])),
        ];
        let total_y = LIST_Y + list_h(n) + 8;
        items.push(Item::label_at(TOTAL, MARGIN, total_y, inner, ""));
        let about_y = total_y + 22;
        items.push(Item::group(
            "about-group",
            Rect::new(MARGIN, about_y, inner, ABOUT_H),
            &tr!("cleanup-description"),
        ));
        items.push(Item::lines(
            ABOUT,
            Rect::new(MARGIN + 10, about_y + 18, inner - 20, ABOUT_H - 26),
            &[],
        ));
        let by = h - BUTTON_H - 8;
        items.push(
            Item::push_button(OK, w - 2 * BUTTON_W - 14, by, &reprisekit::kit_tr!("ok"))
                .enabled(false)
                .default(),
        );
        items.push(Item::push_button(CANCEL, w - BUTTON_W - 8, by, &reprisekit::kit_tr!("cancel")));
        let described = parts.get(on).map_or(Part::RecycleBin, |(p, _)| *p);
        let mut form = Form::new(items);
        let band_y = by - BAND_ABOVE;
        form.band = Some(Rect::new(0, band_y, w, h - band_y));
        let mut c = Cleanup {
            form,
            banded,
            places,
            parts,
            seen_caches: false,
            admin: reprisebus::polkit::is_admin(),
            counts: None,
            described,
            seen_row: None,
            icon_px: 0,
            stop: Arc::new(AtomicBool::new(false)),
        };
        c.sync();
        c
    }

    fn list(&self) -> &ListBox {
        match self.form.item(LIST).map(|it| &it.control) {
            Some(Control::ListBox { list, .. }) => list,
            _ => unreachable!("the box holds its list"),
        }
    }

    fn list_mut(&mut self) -> (&mut ListBox, &mut Vec<Option<Rc<reprisekit::raster::Canvas>>>) {
        match self.form.item_mut(LIST).map(|it| &mut it.control) {
            Some(Control::ListBox { list, icons }) => (list, icons),
            _ => unreachable!("the box holds its list"),
        }
    }

    fn row(&self, part: Part) -> usize {
        (self.parts.iter()).position(|(p, _)| *p == part).expect("an offered part")
    }

    /// The part row `i` is, or is a cache of.
    fn part_at(&self, i: usize) -> Option<Part> {
        let last = self.parts.len().checked_sub(1)?;
        (i < self.list().items.len()).then(|| self.parts[i.min(last)].0)
    }

    fn cache_rows(&self) -> Option<(usize, std::ops::Range<usize>)> {
        let i = (self.parts.iter()).position(|(p, f)| *p == Part::Caches && f.is_some())?;
        Some((i, self.parts.len()..self.list().items.len()))
    }

    #[cfg(test)]
    pub fn checked(&self, part: Part) -> bool {
        self.list().checks[self.row(part)]
    }

    #[cfg(test)]
    pub fn set_checked(&mut self, part: Part, on: bool) {
        let i = self.row(part);
        self.list_mut().0.checks[i] = on;
    }

    #[cfg(test)]
    /// Whether `part` was counted with nothing it can remove: its row greys and stays unchecked.
    pub fn greyed(&self, part: Part) -> bool {
        self.list().greyed[self.row(part)]
    }

    pub fn load_icons(&mut self, cache: &mut IconCache, px: i32) {
        if self.icon_px == px {
            return;
        }
        self.icon_px = px;
        if let Some(drive) = cache.get("drive-harddisk", DRIVE_PX) {
            self.form.set_picture(DRIVE, drive);
        }
        let rows = 0..self.list().items.len();
        let parts: Vec<Part> = rows.filter_map(|i| self.part_at(i)).collect();
        let (_, icons) = self.list_mut();
        *icons = parts.iter().map(|p| cache.get(icon_name(*p), px).map(Rc::new)).collect();
    }

    /// Counts each part on a thread, until the box closes.
    pub fn count(&mut self, waker: Waker) {
        let (post, counts) = Poster::channel(waker);
        self.counts = Some(counts);
        let (places, stop) = (self.places.clone(), self.stop.clone());
        std::thread::spawn(move || {
            for p in places.parts() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                post.post((p, places.measure(p, &stop)));
            }
        });
    }

    /// Takes the counts that came in; false when none did.
    pub fn woke(&mut self) -> bool {
        let counts: Vec<_> = self.counts.iter().flat_map(Receiver::try_iter).collect();
        let came = !counts.is_empty();
        for (part, found) in counts {
            self.found(part, found);
        }
        came
    }

    /// Program caches' count adds a row per cache, checked as its own row is.
    pub fn found(&mut self, part: Part, found: Found) {
        let some = found.removable && (found.size > 0 || !found.items.is_empty());
        let i = self.row(part);
        let (list, icons) = self.list_mut();
        list.detail[i] = short_size(found.size);
        list.greyed[i] = !some;
        let on = list.checks[i];
        for c in &found.caches {
            list.items.push(cache_row(c));
            list.checks.push(on);
            list.detail.push(short_size(c.size));
            list.greyed.push(c.size == 0);
            icons.push(None);
        }
        // The new rows have no icon yet.
        self.icon_px = 0;
        self.parts[i].1 = Some(found);
        self.sync();
    }

    /// Program caches come with only the caches checked. Empty while a checked part is counting.
    pub fn picked(&self) -> Vec<(Part, Found)> {
        let checks = &self.list().checks;
        let checked = |i: usize| checks[i];
        if (self.parts.iter().enumerate()).any(|(i, (_, f))| f.is_none() && checked(i)) {
            return Vec::new();
        }
        (self.parts.iter().enumerate())
            .filter_map(|(i, (p, f))| {
                let mut f = f.clone()?;
                if !f.caches.is_empty() {
                    let mut on = checks[self.parts.len()..].iter();
                    f.caches.retain(|_| on.next() == Some(&true));
                    f.size = f.caches.iter().map(|c| c.size).sum();
                    return (!f.caches.is_empty()).then_some((*p, f));
                }
                checked(i).then_some((*p, f))
            })
            .collect()
    }

    /// A change of Program caches' check sets its caches'; else it is set while all that take space
    /// are.
    fn sync_caches(&mut self) {
        let Some((i, rows)) = self.cache_rows().filter(|(_, rows)| !rows.is_empty()) else {
            return;
        };
        let seen = self.seen_caches;
        let (list, _) = self.list_mut();
        if list.checks[i] != seen {
            let on = list.checks[i];
            for r in rows {
                list.checks[r] = on && !list.greyed[r];
            }
        } else {
            list.checks[i] =
                !list.greyed[i] && rows.into_iter().all(|r| list.checks[r] || list.greyed[r]);
        }
        self.seen_caches = list.checks[i];
    }

    /// Whether what is checked asks for an administrator who is not the user.
    pub fn shielded(&self) -> bool {
        let root = |(p, f): &(Part, Found)| p.as_root() || f.items.iter().any(|r| r.system);
        !self.admin && self.picked().iter().any(root)
    }

    fn describe(&mut self) {
        let mut counts = self.parts.iter();
        let held = counts.any(|(p, f)| *p == self.described && f.as_ref().is_some_and(|f| f.held));
        let text = about(self.described, &self.places, held);
        self.form.set_lines(ABOUT, &[text]);
    }

    pub fn sync(&mut self) {
        let (list, _) = self.list_mut();
        for (c, &g) in list.checks.iter_mut().zip(&list.greyed) {
            *c &= !g;
        }
        let row = list.selected;
        self.sync_caches();
        if row != self.seen_row
            && let Some(p) = row.and_then(|i| self.part_at(i))
        {
            self.described = p;
        }
        self.seen_row = row;
        let picked = self.picked();
        let total: u64 = picked.iter().map(|(_, f)| f.size).sum();
        let ok = !picked.is_empty();
        let total = match ok {
            true => tr!("cleanup-total", size = short_size(total)),
            false if self.parts.iter().any(|(_, f)| f.is_none()) => tr!("cleanup-counting"),
            false => tr!("cleanup-total", size = short_size(0)),
        };
        self.form.set_text(TOTAL, &total);
        self.form.set_enabled(OK, ok);
        let shield = self.shielded();
        if let Some(button) = self.form.item_mut(OK) {
            button.shield = shield;
        }
        self.describe();
    }

    /// Takes a greyed row too; true when the description changed.
    pub fn point(&mut self, x: i32, y: i32, u: TextUnits) -> bool {
        let (top, row_h) = (u.len(LIST_Y) + 2, u.len(listbox::ROW_H));
        let foot = top + u.len(list_h(self.parts.len())) - 4;
        let inside = (u.len(MARGIN)..u.len(CLIENT_W - MARGIN)).contains(&x);
        let row = (inside && (top..foot).contains(&y))
            .then(|| ((y - top) / row_h) as usize + self.list().top);
        match row.and_then(|i| self.part_at(i)) {
            Some(p) if p != self.described => {
                self.described = p;
                self.describe();
                true
            }
            _ => false,
        }
    }

    pub fn confirm_text(&self) -> Message {
        let mut lines = Vec::new();
        for (p, f) in self.picked() {
            let size = short_size(f.size);
            lines.push(match &f.folder {
                Some(folder) => tr!(
                    "cleanup-confirm-folder-row",
                    part = name(p),
                    folder = folder.display().to_string(),
                    size = size
                ),
                None => tr!("cleanup-confirm-row", part = name(p), size = size),
            });
            lines.extend(taken(p, &self.places));
            lines.extend(f.bin.left_out());
            lines.extend(f.caches.iter().map(|c| {
                let size = short_size(c.size);
                match cache_name(c) {
                    Some(name) => tr!("cleanup-confirm-cache", name = name, size = size),
                    None => tr!("cleanup-confirm-cache-others", size = size),
                }
            }));
            lines.extend(f.items.iter().map(|r| {
                let installation = if r.system { "system" } else { "user" };
                tr!(
                    "cleanup-confirm-runtime",
                    runtime = format!("{}/{}/{}", r.id, r.arch, r.branch),
                    installation = installation
                )
            }));
        }
        Message::from(tr!("cleanup-confirm")).then(Message::list(&lines, 0))
    }
}

/// Removes only as far as the count the confirm box named.
pub fn clean(places: Places, parts: Vec<(Part, Found)>, waker: Waker) -> Receiver<Vec<Cleaned>> {
    let (post, done) = Poster::channel(waker);
    std::thread::spawn(move || {
        let cleaned = (parts.into_iter())
            .map(|(part, f)| {
                let left = places.clean(part, &f).err();
                let freed = match (&left, part) {
                    (None, _) => f.size,
                    (Some(_), Part::Coredumps) => 0,
                    // pkexec asks before its tool starts, Flatpak between two installations.
                    (Some(Uncleaned::Dismissed | Uncleaned::NotAllowed), p) if p.as_root() => 0,
                    (Some(_), _) => f.size.saturating_sub(places.left(part, &f)),
                };
                Cleaned { part, freed, left }
            })
            .collect();
        post.post(cleaned);
    });
    done
}
