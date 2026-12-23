//! Welcome's wizard pages: the interface, light or dark with the text size, the account picture,
//! the desktop background, then the keys worth knowing. The host writes each pick
//! ([`Outcome::Picked`], [`Outcome::Picture`]) and hands back the sample's theme, the account's
//! picture and the background list and monitor.

use crate::access::{ROOT, Tree};
use crate::art::userpic::{self, Picture};
use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::combo::COMBO_H;
use crate::controls::form::{self, Control, Item, Screen};
use crate::controls::listbox::{self, ListBox};
use crate::controls::navbuttons;
use crate::controls::userpicture;
use crate::controls::wizard::{self, Header, INTERIOR_BODY, Wizard};
use crate::interface::Interface;
use crate::keycap::shown_chord;
use crate::look::Paint;
use crate::raster::{Canvas, Rect};
use crate::text::{TextRenderer, wrap};
use crate::theme::Theme;
use std::rc::Rc;

pub const CLIENT: (i32, i32) = wizard::CLIENT;
/// `[accessibility] text_size`'s steps, in percent.
pub const TEXT_SIZES: [u32; 5] = [100, 125, 150, 175, 200];

const SAMPLE: &str = "sample";
/// The Appearance page's sample at its smallest, centred under the header band.
const SAMPLE_RECT: Rect = Rect::new(73, 66, 350, 188);
const ROW_Y: i32 = 268;
const INTERFACES: [(&str, Interface); 3] = [
    ("classic", Interface::Classic),
    ("blue", Interface::Blue),
    ("glass", Interface::Glass),
];

fn interface_label(i: Interface) -> String {
    match i {
        Interface::Classic => tr!("welcome-interface-classic"),
        Interface::Blue => tr!("welcome-interface-blue"),
        Interface::Glass => tr!("welcome-interface-glass"),
    }
}
const INTERFACE_W: i32 = 120;
const LIGHT: &str = "light";
const DARK: &str = "dark";
const DARK_X: i32 = SAMPLE_RECT.x + 80;
const TEXT_SIZE: &str = "text_size";
const TEXT_SIZE_W: i32 = 80;
const TEXT_LABEL_W: i32 = 62;
const KEYS: &str = "keys";
const IMPORT_TEXT: &str = "import_text";
const LINK_W: i32 = 170;
/// The picture page's picker, centred under the header band.
const PICKER_Y: i32 = 74;
const MONITOR: &str = "monitor";
/// The background page's list of wallpapers.
pub const WALLPAPER: &str = "wallpaper";
const BROWSE: &str = userpicture::BROWSE;
const MONITOR_SIZE: (i32, i32) = (191, 168);
/// The background page's monitor and the list beside it, under the header band.
const BACKGROUND_Y: i32 = 70;
/// Left of the monitor and right of the list, which takes the rest of the client's width.
const BACKGROUND_MARGIN: i32 = 24;
const LIST_GAP: i32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// Shown only after [`Welcome::offer_import`].
    Import,
    Interface,
    Look,
    Picture,
    Background,
    Ready,
}

impl Page {
    pub const ALL: [Page; 6] = [
        Page::Import,
        Page::Interface,
        Page::Look,
        Page::Picture,
        Page::Background,
        Page::Ready,
    ];

    fn at(self, step: isize) -> Page {
        let i = Page::ALL.iter().position(|p| *p == self).unwrap_or(0) as isize + step;
        Page::ALL[i.clamp(0, Page::ALL.len() as isize - 1) as usize]
    }
}

/// What the pages show picked: the config's values when Welcome opened, then the user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picks {
    pub interface: Interface,
    pub dark: bool,
    /// One of [`TEXT_SIZES`], or the config's size off them, which the Look page lists too.
    pub text_size: u32,
    /// The wallpaper picked on the background page, as the config spells it; `None` until one
    /// is picked, leaving the file's or the interface's own.
    pub wallpaper: Option<String>,
}

/// The account's picture the picture page shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    Silhouette,
    Stock(Picture),
    /// A square picture, drawn at the page's size from this one.
    Image(Canvas),
}

impl Face {
    fn draw(&self, px: u32) -> Canvas {
        match self {
            Face::Silhouette => userpic::silhouette(px),
            Face::Stock(p) => userpic::draw(*p, px),
            Face::Image(c) => c.resample_box(px, px),
        }
    }
}

/// The background page's list as the host fills it: its rows, each row's icon and the
/// wallpaper each row picks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wallpapers {
    pub list: ListBox,
    pub icons: Vec<Option<Rc<Canvas>>>,
    pub values: Vec<String>,
}

/// A program a page offers as a button; `id` comes back in [`Outcome::Open`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub id: &'static str,
    pub label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// [`Welcome::picks`] moved: write them and [`Welcome::set_sample`] the new look.
    Picked,
    Open(&'static str),
    /// A stock picture was picked on the picture page: save it as the account's.
    Picture(Picture),
    /// Browse... on the picture page or the background page ([`Welcome::page`]).
    Browse,
    /// Finish or Skip.
    Close,
}

/// The keys the last page names, as the user's binds have them; `None` drops the paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyKeys {
    pub launcher: Option<String>,
    pub clipboard: Option<String>,
    /// Holding Super shows the shortcut sheet.
    pub overlay: bool,
}

impl Default for ReadyKeys {
    fn default() -> ReadyKeys {
        ReadyKeys {
            launcher: Some("Super+Space".into()),
            clipboard: Some("Super+V".into()),
            overlay: true,
        }
    }
}

pub struct Welcome {
    pub page: Page,
    pub wizard: Wizard,
    pub picks: Picks,
    /// Read when the last page is laid out.
    pub keys: ReadyKeys,
    sample: Theme,
    links: Vec<Link>,
    /// The import page's button and the desktop whose settings it brings.
    import: Option<(Link, String)>,
    /// The Look page's text size rows: [`TEXT_SIZES`] and the picked size off them.
    sizes: Vec<u32>,
    face: Face,
    /// The stock picture picked in the grid: the one picked, else the account's own when it is one;
    /// none for a browsed file.
    stock: Option<Picture>,
    wallpapers: Wallpapers,
    screen: Screen,
}

impl Welcome {
    /// The first page with `picks`, `sample` the look they give; `links` are the last page's
    /// buttons, top to bottom.
    pub fn new(
        picks: Picks,
        sample: Theme,
        links: Vec<Link>,
        text: &TextRenderer,
        forms: &Theme,
    ) -> Welcome {
        let mut w = Welcome {
            page: Page::Interface,
            wizard: Wizard::new(Header::default(), vec![], true, false),
            picks,
            keys: ReadyKeys::default(),
            sample,
            links,
            import: None,
            sizes: TEXT_SIZES.to_vec(),
            face: Face::Silhouette,
            stock: None,
            wallpapers: Wallpapers::default(),
            screen: Screen::Black,
        };
        w.go(Page::Interface, text, forms);
        w
    }

    /// The account has settings of `desktop` that `link` imports: a page before the others offers it,
    /// and the last page does not. It shows at once with `open`, else Back leads to it.
    pub fn offer_import(
        &mut self,
        link: Link,
        desktop: String,
        open: bool,
        text: &TextRenderer,
        forms: &Theme,
    ) {
        self.import = Some((link, desktop));
        match open {
            true => self.go(Page::Import, text, forms),
            false => self.lay_out_again(text, forms),
        }
    }

    fn first(&self) -> Page {
        match self.import {
            Some(_) => Page::Import,
            None => Page::Interface,
        }
    }

    /// The page `step` pages on.
    fn turned(&self, step: isize) -> Page {
        match self.page.at(step) {
            Page::Import => self.first(),
            page => page,
        }
    }

    /// The text size the session draws for the picked one, held to the steps' range.
    fn shown_size(&self) -> u32 {
        let (lo, hi) = (TEXT_SIZES[0], TEXT_SIZES[TEXT_SIZES.len() - 1]);
        self.picks.text_size.clamp(lo, hi)
    }

    /// Show page `page`, its controls laid out for `forms`' text size.
    pub fn go(&mut self, page: Page, text: &TextRenderer, forms: &Theme) {
        self.page = page;
        self.sizes = TEXT_SIZES.to_vec();
        if !self.sizes.contains(&self.shown_size()) {
            self.sizes.push(self.shown_size());
            self.sizes.sort_unstable();
        }
        let sample = || {
            Item::new(
                SAMPLE,
                SAMPLE_RECT,
                Control::Sample {
                    themes: false,
                    theme: self.sample.clone(),
                    icon: None,
                    desktop: None,
                },
            )
        };
        let (header, items) = match page {
            Page::Import => {
                let header = Header {
                    title: tr!("welcome-interface-title"),
                    subtitle: Some(tr!("welcome-import-subtitle")),
                    icon: None,
                };
                (header, self.import_items(text, forms))
            }
            Page::Interface => {
                let mut items = vec![sample()];
                for (i, (id, interface)) in INTERFACES.into_iter().enumerate() {
                    let x = SAMPLE_RECT.x + i as i32 * INTERFACE_W;
                    items.push(
                        Item::radio(id, x, ROW_Y, &interface_label(interface), "interface")
                            .checked(self.picks.interface == interface),
                    );
                }
                let header = Header {
                    title: tr!("welcome-interface-title"),
                    subtitle: Some(tr!("welcome-interface-subtitle")),
                    icon: None,
                };
                (header, items)
            }
            Page::Look => {
                let dark = self.picks.dark;
                let sizes: Vec<String> = self.sizes.iter().map(|p| format!("{p}%")).collect();
                let refs: Vec<&str> = sizes.iter().map(String::as_str).collect();
                let combo_x = SAMPLE_RECT.right() - TEXT_SIZE_W;
                let items = vec![
                    sample(),
                    Item::radio(LIGHT, SAMPLE_RECT.x, ROW_Y, &tr!("welcome-light"), "mode")
                        .checked(!dark),
                    Item::radio(DARK, DARK_X, ROW_Y, &tr!("welcome-dark"), "mode").checked(dark),
                    Item::label_at(
                        "text_size_label",
                        combo_x - TEXT_LABEL_W - 4,
                        ROW_Y,
                        TEXT_LABEL_W,
                        &tr!("welcome-text-size"),
                    ),
                    Item::combo(
                        TEXT_SIZE,
                        combo_x,
                        ROW_Y - (COMBO_H - LINE_H) / 2 - 2,
                        TEXT_SIZE_W,
                        &refs,
                        refs.len(),
                    ),
                ];
                let header = Header {
                    title: tr!("welcome-look-title"),
                    subtitle: Some(tr!("welcome-look-subtitle")),
                    icon: None,
                };
                (header, items)
            }
            Page::Picture => {
                let x = (CLIENT.0 - userpicture::width()) / 2;
                let u = forms.text;
                let face = self.face.draw(u.px(userpicture::PREVIEW_PX));
                let mut items = userpicture::items(x, PICKER_Y, face, u);
                // Back holds the B.
                if let Some(Control::Button { label, .. }) = (items.iter_mut())
                    .find(|i| i.id == BROWSE)
                    .map(|i| &mut i.control)
                {
                    *label = tr!("welcome-browse");
                }
                let header = Header {
                    title: tr!("welcome-picture-title"),
                    subtitle: Some(tr!("welcome-picture-subtitle")),
                    icon: None,
                };
                if let Some(grid) = items.iter_mut().find(|i| i.id == userpicture::STOCK) {
                    grid.name = Some(tr!("welcome-picture-pictures"));
                    if let Control::IconList(l) = &mut grid.control {
                        l.selected = self
                            .stock
                            .and_then(|p| userpic::ALL.iter().position(|q| *q == p));
                        // Each pick is the account's at once, so the arrows only move the focus.
                        l.keyed = Some(l.selected.unwrap_or(0));
                    }
                }
                (header, items)
            }
            Page::Background => {
                let header = Header {
                    title: tr!("welcome-background-title"),
                    subtitle: Some(tr!("welcome-background-subtitle")),
                    icon: None,
                };
                (header, self.background_items())
            }
            Page::Ready => (
                Header {
                    title: tr!("welcome-ready-title"),
                    subtitle: Some(tr!("welcome-ready-subtitle")),
                    icon: None,
                },
                self.ready_items(text, forms),
            ),
        };
        let mut wizard = Wizard::new(header, items, page == self.first(), page == Page::Ready);
        if let Some(Control::Button { label, .. }) =
            wizard.form.item_mut(wizard::CANCEL).map(|i| &mut i.control)
        {
            *label = tr!("welcome-skip");
        }
        wizard.set_cancel_enabled(page != Page::Ready);
        let size = self.sizes.iter().position(|&p| p == self.shown_size());
        wizard.form.set_combo(TEXT_SIZE, size.unwrap_or(0));
        if page == Page::Interface {
            let picked = INTERFACES.iter().find(|i| i.1 == self.picks.interface);
            wizard.form.focus_id(picked.map_or(wizard::NEXT, |i| i.0));
        }
        if let (Page::Import, Some((link, _))) = (page, &self.import) {
            wizard.form.focus_id(link.id);
        }
        if matches!(page, Page::Picture | Page::Background) {
            wizard.form.focus_id(wizard::NEXT);
        }
        wizard.arrange(&forms.paint());
        self.wizard = wizard;
    }

    fn background_items(&self) -> Vec<Item> {
        let (mw, mh) = MONITOR_SIZE;
        let x = BACKGROUND_MARGIN;
        let lx = x + mw + LIST_GAP;
        let list_w = CLIENT.0 - BACKGROUND_MARGIN - lx;
        let browse_y = BACKGROUND_Y + mh - BUTTON_H;
        let list_h = browse_y - 8 - BACKGROUND_Y;
        let w = &self.wallpapers;
        vec![
            Item::new(
                MONITOR,
                Rect::new(x, BACKGROUND_Y, mw, mh),
                Control::Monitor(self.screen.clone()),
            ),
            Item::new(
                WALLPAPER,
                Rect::new(lx, BACKGROUND_Y, list_w, list_h),
                Control::ListBox {
                    list: w.list.clone(),
                    icons: w.icons.clone(),
                },
            )
            .named(tr!("welcome-background-pictures")),
            Item::button_at(
                BROWSE,
                lx + list_w - BUTTON_W,
                browse_y,
                BUTTON_W,
                &tr!("welcome-browse"),
                true,
            ),
        ]
    }

    fn ready_items(&self, text: &TextRenderer, forms: &Theme) -> Vec<Item> {
        let k = &self.keys;
        let paragraphs = [
            Some(if k.overlay {
                tr!(
                    "welcome-ready-start-hold",
                    super_key = shown_chord("Super"),
                    alt = shown_chord("Alt")
                )
            } else {
                tr!(
                    "welcome-ready-start",
                    super_key = shown_chord("Super"),
                    alt = shown_chord("Alt")
                )
            }),
            (k.launcher.as_ref()).map(|c| {
                tr!(
                    "welcome-ready-launcher",
                    keys = shown_chord(c),
                    enter = shown_chord("Enter")
                )
            }),
            (k.clipboard.as_ref()).map(|c| tr!("welcome-ready-clipboard", keys = shown_chord(c))),
            Some(tr!("welcome-ready-settings")),
        ];
        let paragraphs: Vec<String> = paragraphs.into_iter().flatten().collect();
        let imports = |l: &Link| self.import.as_ref().is_some_and(|(i, _)| i.id == l.id);
        let links = self.links.iter().filter(|l| !imports(l));
        text_and_links(KEYS, &paragraphs, links, text, forms)
    }

    fn import_items(&self, text: &TextRenderer, forms: &Theme) -> Vec<Item> {
        let Some((link, desktop)) = &self.import else {
            return Vec::new();
        };
        let paragraphs = [
            tr!("welcome-import-found", desktop = desktop.as_str()),
            tr!("welcome-import-how"),
        ];
        text_and_links(IMPORT_TEXT, &paragraphs, [link], text, forms)
    }

    /// The look the samples show, after the host wrote the picks.
    pub fn set_sample(&mut self, theme: Theme) {
        self.sample = theme;
        if let Some(Control::Sample { theme: t, .. }) =
            self.wizard.form.item_mut(SAMPLE).map(|i| &mut i.control)
        {
            *t = self.sample.clone();
        }
    }

    /// The account's picture as the system has it, shown until one is picked; a stock picture is
    /// picked in the grid.
    pub fn set_face(&mut self, face: Face, forms: &Theme) {
        if let Face::Stock(p) = face {
            self.stock = Some(p);
            if self.page == Page::Picture {
                userpicture::select(&mut self.wizard.form, Some(p));
            }
        }
        self.face = face;
        self.show_face(forms);
    }

    /// Browse... came back with `face`, a square picture: it shows and the stock pick is let go.
    pub fn browsed(&mut self, face: Canvas, forms: &Theme) {
        self.stock = None;
        if self.page == Page::Picture {
            userpicture::select(&mut self.wizard.form, None);
        }
        self.set_face(Face::Image(face), forms);
    }

    fn show_face(&mut self, forms: &Theme) {
        if self.page == Page::Picture {
            let px = forms.text.px(userpicture::PREVIEW_PX);
            let face = self.face.draw(px);
            self.wizard.form.set_picture(userpicture::PREVIEW, face);
        }
    }

    /// The background list as the host filled it, its picked row scrolled into view; the page
    /// shows it at once. Rows and pick as they were leave the shown list as it is: its scroll and
    /// the row under the pointer. Rows only added after the shown ones, with the pick as it was,
    /// keep its scroll. The letters typed go on over any rows.
    pub fn set_wallpapers(&mut self, mut w: Wallpapers) {
        let same = |a: &ListBox, b: &ListBox| a.items == b.items && a.selected == b.selected;
        let shown = match self.wizard.form.item(WALLPAPER).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => list,
            _ => &self.wallpapers.list,
        };
        if !shown.items.is_empty()
            && shown.selected == w.list.selected
            && w.list.items.starts_with(&shown.items)
        {
            w.list.top = shown.top;
        }
        self.wallpapers = w;
        if let Some(Control::ListBox { list, icons }) =
            self.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
        {
            if !same(list, &self.wallpapers.list) {
                list.refill(self.wallpapers.list.clone());
            }
            if *icons != self.wallpapers.icons {
                icons.clone_from(&self.wallpapers.icons);
            }
        }
    }

    /// The wallpapers of the background list's rows in view, laid out with `cm`; none off the
    /// background page.
    pub fn wallpapers_in_view(&self, cm: &crate::metrics::ControlMetrics) -> &[String] {
        let form = &self.wizard.form;
        let (Page::Background, Some(rect), Some(Control::ListBox { list, .. })) = (
            self.page,
            form.rect(WALLPAPER),
            form.item(WALLPAPER).map(|i| &i.control),
        ) else {
            return &[];
        };
        let values = &self.wallpapers.values;
        let shown = list.rows_shown(listbox::layout(list, rect, cm).visible);
        let top = list.top.min(values.len());
        &values[top..(top + shown).min(values.len())]
    }

    /// The wallpaper the background list's picked row picks.
    pub fn picked_wallpaper(&self) -> Option<&str> {
        let l = &self.wallpapers;
        l.list
            .selected
            .and_then(|i| l.values.get(i))
            .map(String::as_str)
    }

    pub fn set_screen(&mut self, screen: Screen) {
        if let Some(Control::Monitor(on)) =
            self.wizard.form.item_mut(MONITOR).map(|i| &mut i.control)
        {
            on.clone_from(&screen);
        }
        self.screen = screen;
    }

    /// Replaces the last page's buttons, laying that page out again while it shows; the focus
    /// stays on a control that is still there.
    pub fn set_links(&mut self, links: Vec<Link>, text: &TextRenderer, forms: &Theme) {
        if links == self.links {
            return;
        }
        self.links = links;
        if self.page == Page::Ready {
            self.lay_out_again(text, forms);
        }
    }

    /// Builds the shown page again from the picks; the focus stays on a control that is still
    /// there.
    pub fn lay_out_again(&mut self, text: &TextRenderer, forms: &Theme) {
        let form = &self.wizard.form;
        let focused = form.focus().map(|i| form.items[i].id);
        self.go(self.page, text, forms);
        if let Some(id) = focused.filter(|id| self.wizard.form.item(id).is_some()) {
            self.wizard.form.focus_id(id);
        }
    }

    /// Lay the page out again when `forms`' text size or look is not the one it was built for.
    pub fn follow(&mut self, text: &TextRenderer, forms: &Theme) {
        if self.wizard.back_orb() != navbuttons::draws_back_orb(&forms.look) {
            self.wizard.arrange(&forms.paint());
        }
        if self.wizard.form.units() != forms.text {
            self.lay_out_again(text, forms);
        }
    }

    pub fn event(&mut self, ev: form::Event, text: &TextRenderer, forms: &Theme) -> Outcome {
        match self.wizard.event(ev) {
            wizard::Event::None => Outcome::None,
            wizard::Event::Redraw => Outcome::Redraw,
            wizard::Event::Back => {
                self.go(self.turned(-1), text, forms);
                Outcome::Redraw
            }
            wizard::Event::Next => {
                self.go(self.turned(1), text, forms);
                Outcome::Redraw
            }
            wizard::Event::Page(form::Event::Changed(userpicture::STOCK)) => {
                match userpicture::picked(&self.wizard.form) {
                    Some(p) if self.stock != Some(p) => {
                        self.stock = Some(p);
                        self.set_face(Face::Stock(p), forms);
                        Outcome::Picture(p)
                    }
                    _ => Outcome::Redraw,
                }
            }
            wizard::Event::Page(form::Event::Changed(WALLPAPER)) => {
                let Some(Control::ListBox { list, .. }) =
                    self.wizard.form.item(WALLPAPER).map(|i| &i.control)
                else {
                    return Outcome::Redraw;
                };
                self.wallpapers.list = list.clone();
                let picked = list.selected.and_then(|i| self.wallpapers.values.get(i));
                match picked {
                    Some(v) if self.picks.wallpaper.as_ref() != Some(v) => {
                        self.picks.wallpaper = Some(v.clone());
                        Outcome::Picked
                    }
                    _ => Outcome::Redraw,
                }
            }
            wizard::Event::Page(form::Event::Pressed(BROWSE)) => Outcome::Browse,
            wizard::Event::Finish | wizard::Event::Cancel => Outcome::Close,
            wizard::Event::Page(form::Event::Changed(id)) => {
                let form = &self.wizard.form;
                let mut picks = self.picks.clone();
                if let Some((_, i)) = INTERFACES.iter().find(|i| i.0 == id) {
                    picks.interface = *i;
                } else if id == LIGHT || id == DARK {
                    picks.dark = form.checked(DARK).unwrap_or(false);
                } else if id == TEXT_SIZE {
                    let at = form.combo_selected(TEXT_SIZE).unwrap_or(0);
                    picks.text_size = self.sizes[at.min(self.sizes.len() - 1)];
                }
                if picks == self.picks {
                    return Outcome::Redraw;
                }
                self.picks = picks;
                Outcome::Picked
            }
            wizard::Event::Page(form::Event::Pressed(id)) => {
                let import = self.import.iter().map(|(link, _)| link);
                match self.links.iter().chain(import).find(|l| l.id == id) {
                    Some(l) => Outcome::Open(l.id),
                    None => Outcome::Redraw,
                }
            }
            wizard::Event::Page(_) => Outcome::Redraw,
        }
    }

    /// The page's `access` part; the focused node becomes the tree's focus.
    pub fn access(&self, tree: &mut Tree, text: &TextRenderer, px: u32) {
        if let Some(f) = self.wizard.access(tree, ROOT, text, px) {
            tree.set_focus(f);
        }
    }
}

/// `paragraphs` as the lines `id`, and under them a button for each of `links`.
fn text_and_links<'a>(
    id: &'static str,
    paragraphs: &[String],
    links: impl IntoIterator<Item = &'a Link>,
    text: &TextRenderer,
    forms: &Theme,
) -> Vec<Item> {
    let body = INTERIOR_BODY;
    let mut lines = Vec::new();
    for p in paragraphs {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        // A px short of the body, so a last glyph's ink past its advance stays inside.
        let wrapped = wrap(text, p, forms.text.len(body.width) - 1, forms.fonts.size_px);
        lines.extend(wrapped.into_iter().map(String::from));
    }
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut items = vec![Item::lines_at(id, body.x, body.y, body.width, &refs)];
    let mut y = body.y + LINE_H * lines.len() as i32 + 16;
    for link in links {
        let (x, w) = (body.x, LINK_W);
        items.push(Item::button_at(link.id, x, y, w, &link.label, true));
        y += BUTTON_H + 6;
    }
    items
}

pub fn draw(c: &mut Canvas, text: &TextRenderer, p: &Paint, w: &Welcome, cues: bool, px: u32) {
    wizard::draw(c, text, p, &w.wizard, cues, px);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interfaces;
    use crate::theme::FontConfig;

    fn picks() -> Picks {
        Picks {
            interface: Interface::Classic,
            dark: false,
            text_size: 100,
            wallpaper: None,
        }
    }

    /// A list as the host fills it, its second row picked.
    fn wallpapers() -> Wallpapers {
        let rows = ["(None)", "Tarn (blue)", "Flow (glass color)"];
        Wallpapers {
            list: ListBox::new(rows.iter().map(|r| r.to_string()).collect(), Some(1)),
            icons: vec![None; 3],
            values: vec![
                String::new(),
                "reprise:tarn/blue".into(),
                "reprise:flow".into(),
            ],
        }
    }

    fn links() -> Vec<Link> {
        vec![
            Link {
                id: "settings",
                label: "Open &Settings".into(),
            },
            Link {
                id: "import",
                label: "&Import from Another Desktop".into(),
            },
        ]
    }

    /// Every page, the import page last, as offering it takes its button off the last page.
    fn show(w: &mut Welcome, page: Page, text: &TextRenderer, theme: &Theme) {
        match page {
            Page::Import => w.offer_import(links().remove(1), "GNOME".into(), true, text, theme),
            page => w.go(page, text, theme),
        }
    }
    fn pages() -> [Page; 6] {
        let mut pages = Page::ALL;
        pages.rotate_left(1);
        pages
    }

    fn welcome(theme: &Theme) -> (Welcome, TextRenderer) {
        let text = TextRenderer::load(&theme.fonts);
        let mut w = Welcome::new(picks(), theme.clone(), links(), &text, theme);
        w.set_wallpapers(wallpapers());
        (w, text)
    }

    #[test]
    fn next_walks_every_page_picking_nothing_and_finish_closes() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        assert_eq!(w.page, Page::Interface);
        let next = form::Event::Pressed(wizard::NEXT);
        for page in &Page::ALL[2..] {
            assert_eq!(w.event(next, &text, &theme), Outcome::Redraw);
            assert_eq!(w.page, *page);
        }
        assert_eq!(w.event(next, &text, &theme), Outcome::Close, "Finish");
        assert_eq!(w.picks, picks(), "a page passed with Next picks nothing");
        w.event(form::Event::Pressed(wizard::BACK), &text, &theme);
        assert_eq!(w.page, Page::Background);
        w.go(Page::Interface, &text, &theme);
        w.event(form::Event::Pressed(wizard::BACK), &text, &theme);
        assert_eq!(w.page, Page::Interface, "nothing to import, no page for it");
    }

    #[test]
    fn found_settings_put_the_import_page_first_and_its_button_nowhere_else() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        let import = form::Event::Pressed("import");
        w.offer_import(links().remove(1), "GNOME".into(), true, &text, &theme);
        assert_eq!(w.page, Page::Import);
        let focused = |w: &Welcome| w.wizard.form.focus().map(|i| w.wizard.form.items[i].id);
        assert_eq!(focused(&w), Some("import"));
        assert_eq!(w.event(import, &text, &theme), Outcome::Open("import"));
        let next = form::Event::Pressed(wizard::NEXT);
        w.event(next, &text, &theme);
        assert_eq!(w.page, Page::Interface);
        w.event(form::Event::Pressed(wizard::BACK), &text, &theme);
        assert_eq!(w.page, Page::Import, "Back leads to it");
        w.go(Page::Ready, &text, &theme);
        assert!(w.wizard.form.item("import").is_none());
        assert!(w.wizard.form.item("settings").is_some());

        let (mut late, text) = welcome(&theme);
        late.go(Page::Look, &text, &theme);
        late.offer_import(links().remove(1), "GNOME".into(), false, &text, &theme);
        assert_eq!(
            late.page,
            Page::Look,
            "found late, it leaves the page shown"
        );
    }

    #[test]
    fn a_stock_picture_is_picked_shown_and_let_go_for_a_browsed_one() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Picture, &text, &theme);
        let p = userpic::ALL[5];
        userpicture::select(&mut w.wizard.form, Some(p));
        let changed = form::Event::Changed(userpicture::STOCK);
        assert_eq!(w.event(changed, &text, &theme), Outcome::Picture(p));
        let preview =
            |w: &Welcome| match w.wizard.form.item(userpicture::PREVIEW).map(|i| &i.control) {
                Some(Control::Picture { canvas, .. }) => canvas.clone(),
                _ => None,
            };
        assert_eq!(preview(&w), Some(userpic::draw(p, userpicture::PREVIEW_PX)));
        assert_eq!(
            w.event(changed, &text, &theme),
            Outcome::Redraw,
            "picked already"
        );
        let browsed = userpic::draw(userpic::ALL[0], userpicture::PREVIEW_PX);
        w.browsed(browsed.clone(), &theme);
        assert_eq!(userpicture::picked(&w.wizard.form), None);
        assert_eq!(preview(&w), Some(browsed));
        let browse = form::Event::Pressed(userpicture::BROWSE);
        assert_eq!(w.event(browse, &text, &theme), Outcome::Browse);
    }

    #[test]
    fn rows_added_after_the_shown_ones_keep_the_scroll() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Background, &text, &theme);
        let filled = |n: usize| {
            let mut list = ListBox::new((0..n).map(|i| format!("row {i}")).collect(), None);
            list.select(2, 7);
            Wallpapers {
                icons: vec![None; n],
                values: vec![String::new(); n],
                list,
            }
        };
        w.set_wallpapers(filled(30));
        let list = |w: &mut Welcome| match w.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
        {
            Some(Control::ListBox { list, .. }) => list.clone(),
            _ => panic!("the list"),
        };
        if let Some(Control::ListBox { list, .. }) =
            w.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
        {
            list.top = 20;
        }
        w.set_wallpapers(filled(60));
        let l = list(&mut w);
        assert_eq!(l.items.len(), 60, "the added rows show");
        assert_eq!(l.top, 20, "the list stays scrolled where it was");
        let mut moved = filled(60);
        moved.list.items.swap(0, 1);
        w.set_wallpapers(moved);
        assert_eq!(list(&mut w).top, 0, "other rows scroll to the pick");
    }

    #[test]
    fn the_wallpapers_in_view_are_the_scrolled_rows_on_the_background_page() {
        use crate::metrics::ControlMetrics;
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        let cm = ControlMetrics::CLASSIC;
        assert!(w.wallpapers_in_view(&cm).is_empty(), "off its page");
        w.go(Page::Background, &text, &theme);
        let values: Vec<String> = (0..60).map(|i| format!("v{i}")).collect();
        w.set_wallpapers(Wallpapers {
            list: ListBox::new(values.clone(), None),
            icons: vec![None; 60],
            values: values.clone(),
        });
        let scroll = |w: &mut Welcome, top| {
            if let Some(Control::ListBox { list, .. }) =
                w.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
            {
                list.top = top;
            }
        };
        scroll(&mut w, 20);
        let shown = w.wallpapers_in_view(&cm).len();
        assert!((2..40).contains(&shown), "a page of rows, not {shown}");
        assert_eq!(w.wallpapers_in_view(&cm), &values[20..20 + shown]);
        scroll(&mut w, 60 - shown);
        assert_eq!(
            w.wallpapers_in_view(&cm),
            &values[60 - shown..],
            "the last page"
        );
    }

    #[test]
    fn arrows_on_the_picture_grid_move_the_focus_and_space_picks_there() {
        use crate::access::accesskit::Role;
        use crate::controls::form::Key;
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Picture, &text, &theme);
        w.wizard.form.focus_id(userpicture::STOCK);
        for _ in 0..2 {
            let ev = w.wizard.form.key(Key::Right);
            assert_eq!(w.event(ev, &text, &theme), Outcome::Redraw);
        }
        assert_eq!(
            userpicture::picked(&w.wizard.form),
            None,
            "the arrows pick nothing"
        );
        let mut tree = Tree::window("", CLIENT);
        w.access(&mut tree, &text, theme.fonts.size_px);
        let third = userpic::ALL[2];
        assert_eq!(
            tree.find(Role::ListBoxOption, &third.name()),
            Some(tree.focus()),
            "a reader is on the third picture"
        );
        assert!(
            tree.find(Role::ListBox, "Pictures").is_some(),
            "the grid is named"
        );
        let ev = w.wizard.form.key(Key::Space);
        assert_eq!(w.event(ev, &text, &theme), Outcome::Picture(third));
    }

    #[test]
    fn the_accounts_stock_picture_is_picked_in_the_grid() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        let p = userpic::ALL[3];
        w.set_face(Face::Stock(p), &theme);
        w.go(Page::Picture, &text, &theme);
        assert_eq!(userpicture::picked(&w.wizard.form), Some(p));
        w.set_face(Face::Stock(userpic::ALL[1]), &theme);
        assert_eq!(
            userpicture::picked(&w.wizard.form),
            Some(userpic::ALL[1]),
            "a face landing on the page picks it there"
        );
    }

    #[test]
    fn a_new_list_scrolls_to_its_pick_and_an_unchanged_one_keeps_the_scroll() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Background, &text, &theme);
        let rows: Vec<String> = (0..30).map(|i| format!("row {i}")).collect();
        let mut list = ListBox::new(rows, None);
        list.select(25, 7);
        let filled = Wallpapers {
            icons: vec![None; 30],
            values: vec![String::new(); 30],
            list,
        };
        w.set_wallpapers(filled.clone());
        let top = |w: &Welcome| match w.wizard.form.item(WALLPAPER).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => list.top,
            _ => usize::MAX,
        };
        assert_eq!(top(&w), filled.list.top, "the picked row shows");
        assert!(top(&w) > 0);
        if let Some(Control::ListBox { list, .. }) =
            w.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
        {
            list.top = 3;
        }
        w.set_wallpapers(filled);
        assert_eq!(top(&w), 3, "the same rows keep the scroll");
    }

    #[test]
    fn a_refill_with_the_rows_and_pick_unchanged_keeps_the_hot_row_and_typed_letters() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Background, &text, &theme);
        let rows = ["(None)", "Field", "Flow", "Lake"];
        let filled = |selected| Wallpapers {
            list: ListBox::new(rows.iter().map(|r| r.to_string()).collect(), selected),
            icons: vec![None; 4],
            values: vec![String::new(); 4],
        };
        w.set_wallpapers(filled(Some(0)));
        let list = |w: &mut Welcome| match w.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
        {
            Some(Control::ListBox { list, .. }) => std::mem::take(list),
            _ => panic!("the list"),
        };
        let put = |w: &mut Welcome, l: ListBox| {
            if let Some(Control::ListBox { list, .. }) =
                w.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
            {
                *list = l;
            }
        };
        let mut l = list(&mut w);
        l.hot = Some(3);
        l.jump('f', 4);
        assert_eq!(l.selected, Some(1));
        put(&mut w, l);
        let mut refill = filled(Some(1));
        refill.icons[2] = Some(Rc::new(Canvas::new(4, 4)));
        w.set_wallpapers(refill.clone());
        let icons = match w.wizard.form.item(WALLPAPER).map(|i| &i.control) {
            Some(Control::ListBox { icons, .. }) => icons.clone(),
            _ => panic!("the list"),
        };
        assert_eq!(icons, refill.icons, "the new icons show");
        let mut l = list(&mut w);
        assert_eq!(l.hot, Some(3), "the row under the pointer stays lit");
        l.jump('l', 4);
        assert_eq!(l.selected, Some(2), "'fl' lands on Flow");
        put(&mut w, l);
        let more = ["(None)", "Field", "Flow", "Flower", "Lake"];
        w.set_wallpapers(Wallpapers {
            list: ListBox::new(more.iter().map(|r| r.to_string()).collect(), Some(2)),
            icons: vec![None; 5],
            values: vec![String::new(); 5],
        });
        let mut l = list(&mut w);
        for c in "owe".chars() {
            l.jump(c, 4);
        }
        assert_eq!(l.selected, Some(3), "new rows leave the word under way");
    }

    #[test]
    fn a_background_row_picks_its_wallpaper_and_stays_picked_across_pages() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Background, &text, &theme);
        if let Some(Control::ListBox { list, .. }) =
            w.wizard.form.item_mut(WALLPAPER).map(|i| &mut i.control)
        {
            list.selected = Some(2);
        }
        let changed = form::Event::Changed(WALLPAPER);
        assert_eq!(w.event(changed, &text, &theme), Outcome::Picked);
        assert_eq!(w.picks.wallpaper.as_deref(), Some("reprise:flow"));
        w.go(Page::Ready, &text, &theme);
        w.go(Page::Background, &text, &theme);
        let Some(Control::ListBox { list, .. }) = w.wizard.form.item(WALLPAPER).map(|i| &i.control)
        else {
            panic!("the list");
        };
        assert_eq!(list.selected, Some(2));
    }

    #[test]
    fn the_last_page_names_the_bound_keys_and_drops_an_unbound_one() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.keys = ReadyKeys {
            launcher: Some("Ctrl+Alt+L".into()),
            clipboard: None,
            overlay: false,
        };
        w.go(Page::Ready, &text, &theme);
        let Some(Control::Lines(lines)) = w.wizard.form.item(KEYS).map(|i| &i.control) else {
            panic!("the keys paragraphs");
        };
        let all = lines.join(" ");
        assert!(
            all.starts_with(
                "Press the Super key, the one with a logo beside Alt, for the Start menu. "
            ),
            "{all}"
        );
        assert!(all.contains("Ctrl+Alt+L opens a search box"), "{all}");
        assert!(!all.contains("copied"), "{all}");
    }

    #[test]
    fn links_set_on_the_last_page_lay_its_buttons_out_again_and_keep_the_focus() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Ready, &text, &theme);
        assert!(w.wizard.form.item("import").is_some());
        w.wizard.form.focus_id("settings");
        w.set_links(links()[..1].to_vec(), &text, &theme);
        assert!(w.wizard.form.item("settings").is_some());
        assert!(w.wizard.form.item("import").is_none(), "its button is gone");
        let focused = w.wizard.form.focus().map(|i| w.wizard.form.items[i].id);
        assert_eq!(focused, Some("settings"), "the focus stays on its link");
    }

    #[test]
    fn skip_closes_and_is_greyed_on_the_last_page() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::CANCEL), &text, &theme),
            Outcome::Close
        );
        w.go(Page::Ready, &text, &theme);
        assert!(matches!(
            w.wizard.form.item(wizard::CANCEL).unwrap().control,
            Control::Button { enabled: false, ref label, .. } if label == "S&kip"
        ));
    }

    #[test]
    fn a_radio_or_the_combo_moves_the_picks() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.wizard.form.set_check("classic", false);
        w.wizard.form.set_check("glass", true);
        let out = w.event(form::Event::Changed("glass"), &text, &theme);
        assert_eq!(out, Outcome::Picked);
        assert_eq!(w.picks.interface, Interface::Glass);
        w.go(Page::Look, &text, &theme);
        w.wizard.form.set_check(LIGHT, false);
        w.wizard.form.set_check(DARK, true);
        assert_eq!(
            w.event(form::Event::Changed(DARK), &text, &theme),
            Outcome::Picked
        );
        assert!(w.picks.dark);
        w.wizard.form.set_combo(TEXT_SIZE, 2);
        w.event(form::Event::Changed(TEXT_SIZE), &text, &theme);
        assert_eq!(w.picks.text_size, 150);
    }

    #[test]
    fn a_size_off_the_steps_gets_its_own_row_and_stays_until_a_step_is_picked() {
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        for (size, shown, rows) in [(110, 1, 6), (140, 2, 6), (300, 4, 5), (0, 0, 5)] {
            let at = Picks {
                text_size: size,
                ..picks()
            };
            let mut w = Welcome::new(at, theme.clone(), links(), &text, &theme);
            w.go(Page::Look, &text, &theme);
            assert_eq!(
                w.wizard.form.combo_selected(TEXT_SIZE),
                Some(shown),
                "{size}%"
            );
            assert_eq!(w.sizes.len(), rows, "{size}%");
            w.wizard.form.set_check(LIGHT, false);
            w.wizard.form.set_check(DARK, true);
            w.event(form::Event::Changed(DARK), &text, &theme);
            assert_eq!(w.picks.text_size, size, "Dark leaves {size}%");
            w.wizard.form.set_combo(TEXT_SIZE, 0);
            w.event(form::Event::Changed(TEXT_SIZE), &text, &theme);
            assert_eq!(w.picks.text_size, 100, "100% is a pick of its own");
        }
    }

    #[test]
    fn every_interface_offers_dark_and_keeps_the_pick() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.picks.dark = true;
        for i in ["blue", "glass", "classic"] {
            w.go(Page::Interface, &text, &theme);
            w.event(form::Event::Changed(i), &text, &theme);
            w.go(Page::Look, &text, &theme);
            assert_eq!(w.wizard.form.checked(DARK), Some(true), "{i}");
            assert!(
                matches!(
                    w.wizard.form.item(DARK).unwrap().control,
                    Control::Radio { enabled: true, .. }
                ),
                "{i}"
            );
        }
    }

    #[test]
    fn a_link_button_opens_its_program() {
        let theme = Theme::default();
        let (mut w, text) = welcome(&theme);
        w.go(Page::Ready, &text, &theme);
        assert_eq!(
            w.event(form::Event::Pressed("settings"), &text, &theme),
            Outcome::Open("settings")
        );
    }

    #[test]
    fn the_last_page_has_a_header_band_and_no_side_panel_as_the_others() {
        let theme = interfaces::theme_for(Interface::Classic);
        let (mut w, text) = welcome(&theme);
        let mut window = Vec::new();
        for page in pages() {
            show(&mut w, page, &text, &theme);
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            draw(&mut c, &text, &theme.paint(), &w, true, theme.fonts.size_px);
            window.push(c.get(8, 200));
        }
        assert_eq!(
            window[4], window[0],
            "the left of the body is the window colour"
        );
    }

    #[test]
    fn every_page_fits_its_text_under_every_interface() {
        let over = interfaces::form_overflows(|_, theme, text| {
            let mut w = Welcome::new(picks(), theme.clone(), links(), text, theme);
            w.set_wallpapers(wallpapers());
            let mut out = Vec::new();
            for page in pages() {
                show(&mut w, page, text, theme);
                out.push((format!("{page:?}"), w.wizard.form.clone()));
            }
            out
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    use crate::pins::fnv;

    #[test]
    fn welcome_pages_pin_under_each_interface_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for (name, i) in [
            ("Classic", Interface::Classic),
            ("Blue", Interface::Blue),
            ("Glass", Interface::Glass),
        ] {
            for s in [1, 2] {
                let theme = interfaces::theme_for(i).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let picks = Picks {
                    interface: i,
                    ..picks()
                };
                let mut w = Welcome::new(picks, interfaces::theme_for(i), links(), &text, &theme);
                w.set_wallpapers(wallpapers());
                w.set_face(Face::Stock(userpic::ALL[1]), &theme);
                for page in pages() {
                    show(&mut w, page, &text, &theme);
                    let mut c = Canvas::new((CLIENT.0 * s) as u32, (CLIENT.1 * s) as u32);
                    draw(&mut c, &text, &theme.paint(), &w, true, theme.fonts.size_px);
                    got.push((format!("{name} {page:?} {s}"), fnv(&c)));
                }
            }
        }
        crate::pins::check("welcome", &got);
    }

    #[test]
    fn every_page_draws_its_text_uncut_at_every_text_size_and_scale() {
        crate::pins::fonts();
        let mut cut = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            for pct in [100, 125, 150] {
                for s in [1, 2] {
                    let theme = interfaces::theme_for(i).with_form_text(pct).scaled(s);
                    let text = TextRenderer::load(&theme.fonts);
                    let picks = Picks {
                        interface: i,
                        ..picks()
                    };
                    let sample = interfaces::theme_for(i);
                    let mut w = Welcome::new(picks, sample, links(), &text, &theme);
                    w.set_wallpapers(wallpapers());
                    for page in pages() {
                        show(&mut w, page, &text, &theme);
                        let (cw, ch) = theme.text.size(CLIENT);
                        let mut c = Canvas::new((cw * s) as u32, (ch * s) as u32);
                        let ((), cuts) = crate::pins::clipped_ink(|| {
                            draw(&mut c, &text, &theme.paint(), &w, true, theme.fonts.size_px)
                        });
                        cut.extend(cuts.into_iter().map(|c| (i, pct, s, page, c.text, c.rows)));
                    }
                }
            }
        }
        assert_eq!(
            cut,
            Vec::new(),
            "(interface, text size, scale, page, line, ink rows cut)"
        );
    }

    #[test]
    fn a_new_text_size_lays_the_page_out_again() {
        let theme = Theme::default();
        let text = TextRenderer::load(&FontConfig::default());
        let mut w = Welcome::new(picks(), theme.clone(), links(), &text, &theme);
        let grown = theme.with_form_text(150);
        w.follow(&text, &grown);
        assert_eq!(w.wizard.form.units(), grown.text);
        assert_eq!(w.page, Page::Interface);
    }
}
