use super::IconCache;
use crate::raster::Canvas;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Logical px at 100% text: List and Details, Icons, Tiles, then Thumbnails' icon for an item
/// without a picture, filling the frame inside its 1 px border.
pub const LISTING_PX: [i32; 4] = [16, 32, 48, 94];

/// One icon name's canvases at [`ListingIcons::sizes`].
pub type ListingSizes = [Option<std::rc::Rc<Canvas>>; 4];

/// A file listing's icons by name: each is loaded once and shared by every entry wearing it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListingIcons {
    by_name: HashMap<String, ListingSizes>,
    device: i32,
    /// None is [`LISTING_PX`].
    px: Option<[i32; 4]>,
    /// The sizes theme icons are fetched at; None is all four. Icon files always hold all four.
    drawn: Option<[bool; 4]>,
    /// See [`ListingIcons::unread`].
    unread: bool,
    /// Names wearing a blank stand-in at some size.
    waiting: HashSet<String>,
}

impl ListingIcons {
    /// For a host that draws device px at `scale` from a scale-1 cache.
    pub fn device(scale: i32) -> ListingIcons {
        ListingIcons {
            device: scale,
            ..ListingIcons::default()
        }
    }

    /// `px` is [`LISTING_PX`] grown with the text.
    pub fn with_sizes(self, px: [i32; 4]) -> ListingIcons {
        let px = Some(px);
        ListingIcons { px, ..self }
    }

    /// Theme icons are fetched only at these of [`ListingIcons::sizes`]; [`ListingIcons::draw`]
    /// adds sizes.
    pub fn drawing(self, drawn: [bool; 4]) -> ListingIcons {
        let drawn = Some(drawn);
        ListingIcons { drawn, ..self }
    }

    /// For a host whose loop decodes no SVG: a size not ready yet wears a blank canvas until
    /// [`ListingIcons::landed`] swaps it.
    pub fn unread(self) -> ListingIcons {
        ListingIcons {
            unread: true,
            ..self
        }
    }

    /// A theme icon at the drawn sizes, an icon file at all four. With `own`, a name the theme
    /// lacks wears Reprise's own picture ([`standin`](crate::art::standin)).
    fn fetch(&mut self, cache: &mut IconCache, name: &str, own: bool) -> ListingSizes {
        let (k, sizes, file) = (self.device.max(1), self.sizes(), name.starts_with('/'));
        let drawn = self.drawn;
        let own = own && !file;
        std::array::from_fn(|i| {
            (file || drawn.is_none_or(|d| d[i]))
                .then(|| {
                    one(
                        cache,
                        self.unread,
                        own,
                        &mut self.waiting,
                        name,
                        sizes[i] * k,
                    )
                })
                .flatten()
        })
    }

    /// A view now draws the `drawn` sizes too: each name's old and new canvases, for the entries to
    /// swap at once.
    pub fn draw(
        &mut self,
        cache: &mut IconCache,
        drawn: [bool; 4],
    ) -> Vec<(ListingSizes, ListingSizes)> {
        let Some(held) = self.drawn else {
            return Vec::new();
        };
        let wider = std::array::from_fn(|i| held[i] || drawn[i]);
        if wider == held {
            return Vec::new();
        }
        self.drawn = Some(wider);
        let k = self.device.max(1);
        let sizes = self.sizes();
        let mut swaps = Vec::new();
        for (name, sizes_held) in &mut self.by_name {
            if name.starts_with('/') {
                continue;
            }
            let mut new = sizes_held.clone();
            for i in (0..wider.len()).filter(|&i| wider[i] && !held[i]) {
                let own = !name.starts_with('/');
                new[i] = one(
                    cache,
                    self.unread,
                    own,
                    &mut self.waiting,
                    name,
                    sizes[i] * k,
                );
            }
            swaps.push((std::mem::replace(sizes_held, new.clone()), new));
        }
        swaps
    }

    /// Logical px.
    pub fn sizes(&self) -> [i32; 4] {
        self.px.unwrap_or(LISTING_PX)
    }

    /// False when unchanged; [`ListingIcons::refetch`] swaps the names already held.
    pub fn set_sizes(&mut self, px: [i32; 4]) -> bool {
        let old = self.sizes();
        self.px = Some(px);
        old != px
    }

    pub fn get(&mut self, cache: &mut IconCache, name: &str) -> ListingSizes {
        if let Some(held) = self.by_name.get(name) {
            return held.clone();
        }
        let held = self.fetch(cache, name, true);
        self.by_name.insert(name.to_string(), held.clone());
        held
    }

    /// Each name's old and new canvases, after `cache` changed scale or size. An icon file `cache`
    /// lacks at some size keeps its old ones and is returned second, for the host to decode off its
    /// loop and hand to [`ListingIcons::put`].
    pub fn refetch(
        &mut self,
        cache: &mut IconCache,
    ) -> (Vec<(ListingSizes, ListingSizes)>, Vec<String>) {
        let (k, sizes) = (self.device.max(1), self.sizes());
        let mut swaps = Vec::new();
        let mut files = Vec::new();
        let names: Vec<String> = self.by_name.keys().cloned().collect();
        for name in names {
            let new = if name.starts_with('/') {
                let put = sizes.map(|px| cache.file_put(&name, px * k));
                if put.iter().any(Option::is_none) {
                    files.push(name);
                    continue;
                }
                put.map(|c| {
                    c.flatten()
                        .map(|c| std::rc::Rc::new(Arc::unwrap_or_clone(c)))
                })
            } else {
                self.fetch(cache, &name, true)
            };
            let held = self.by_name.get_mut(&name).expect("a held name");
            swaps.push((std::mem::replace(held, new.clone()), new));
        }
        (swaps, files)
    }

    pub fn waits(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Fetches the names wearing a stand-in again: each changed name's old and new canvases, and
    /// the names that decode at no size, which `cache` refuses ([`IconCache::refuse`]) so the
    /// host's next pick moves on.
    pub fn landed(
        &mut self,
        cache: &mut IconCache,
    ) -> (Vec<(ListingSizes, ListingSizes)>, Vec<String>) {
        let mut swaps = Vec::new();
        let mut broken = Vec::new();
        for name in std::mem::take(&mut self.waiting) {
            // A name that landed broken stays empty, so the host picks the next one.
            let new = self.fetch(cache, &name, false);
            if self.waiting.contains(&name) && new == self.by_name[&name] {
                continue;
            }
            if !self.waiting.contains(&name) && new.iter().all(Option::is_none) {
                cache.refuse(&name);
                broken.push(name.clone());
            }
            let held = self.by_name.get_mut(&name).expect("a held name");
            swaps.push((std::mem::replace(held, new.clone()), new));
        }
        (swaps, broken)
    }

    /// `worn` is one of the name's canvases.
    pub fn name_of(&self, worn: &std::rc::Rc<Canvas>) -> Option<&str> {
        self.by_name
            .iter()
            .find(|(_, sizes)| sizes.iter().flatten().any(|c| std::rc::Rc::ptr_eq(c, worn)))
            .map(|(name, _)| name.as_str())
    }

    /// Takes icon file `path`'s canvases; returns the old and new ones, None when no entry wears
    /// it.
    pub fn put(
        &mut self,
        path: &str,
        art: [Option<Canvas>; 4],
    ) -> Option<(ListingSizes, ListingSizes)> {
        let sizes = self.by_name.get_mut(path)?;
        let new = art.map(|c| c.map(std::rc::Rc::new));
        Some((std::mem::replace(sizes, new.clone()), new))
    }
}

/// With `unread`, blank while `name` is not ready, which `waiting` notes. With `own`, a name the
/// cache has no icon for wears Reprise's own picture.
fn one(
    cache: &mut IconCache,
    unread: bool,
    own: bool,
    waiting: &mut HashSet<String>,
    name: &str,
    px: i32,
) -> Option<Rc<Canvas>> {
    let got = if !unread {
        cache.get(name, px)
    } else {
        match cache.get_unread(name, px) {
            Some(icon) => icon.map(Arc::unwrap_or_clone),
            None => {
                waiting.insert(name.to_string());
                let s = cache.scale();
                return Some(Rc::new(
                    Canvas::new((px * s) as u32, (px * s) as u32).at_scale(s),
                ));
            }
        }
    };
    let s = cache.scale();
    got.or_else(|| own.then(|| crate::art::standin::draw(&[name], px, s)))
        .map(Rc::new)
}
