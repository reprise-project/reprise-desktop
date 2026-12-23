//! User Accounts main window: every account in a list (yours under its own
//! heading) with picture, name and administrator status, over Add...,
//! Remove and Properties. Under a look with page inks ([`Users::restyle`]) it is a settings page:
//! the three are task links in a side pane, a heading tops the list and Close sits on the
//! button band. Under a look whose frame's glass runs under the client ([`Users::set_row`]) the
//! nav row tops it all, its crumbs Control Panel ▸ System ▸ User Accounts. It reads no bus; the
//! host feeds it accounts and acts on the [`Outcome`]s it returns.

use repriseapp::Ctx;
use repriseapp::navrow::Nav;
use repriseapp::oneshot;
use reprisekit::access::{self, Tree};
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::tilelist::{self, Entry, Press, TILE_H, Tile, TileList};
use reprisekit::look::Paint;
use reprisekit::look::widgets::{draw_dialog_band, page};
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::room;
use reprisekit::style::PageInks;
use reprisekit::theme::TextUnits;
use reprisekit::{kit_tr, tr};

use crate::acct::{PasswordMode, User};

pub const CLIENT: (i32, i32) = (380, 384);

pub const ADD: &str = "add";
pub const REMOVE: &str = "remove";
pub const PROPS: &str = "props";
pub const CLOSE: &str = "close";

const MARGIN: i32 = 12;
pub const LIST: Rect = Rect::new(MARGIN, 32, CLIENT.0 - 2 * MARGIN, 264);
const ROW_Y: i32 = LIST.y + LIST.height + 8;
const CLOSE_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;

/// The window as a settings page: the side pane, then the content as wide as [`CLIENT`]'s.
pub const PANE_CLIENT: (i32, i32) = (CLIENT.0 + PANE_W, CLIENT.1);
const PANE_W: i32 = 150;
/// The task links in the pane: their left edge, the first one's top and their pitch.
const TASK_X: i32 = 12;
const TASK_Y: i32 = 16;
const TASK_PITCH: i32 = 22;
const HEADING: Rect = Rect::new(PANE_W + MARGIN, 10, LIST.width, 21);
const PANE_LIST: Rect = Rect::new(PANE_W + MARGIN, 56, LIST.width, BAND_Y - MARGIN - 56);
/// The button band's top row.
const BAND_Y: i32 = CLOSE_Y - form::BAND_ABOVE;
/// The narrowest the list gets in a client cut narrow ([`Users::fit`]).
const MIN_LIST_W: i32 = 220;
/// The space between Add and Remove in the plain window.
const ROW_GAP: i32 = 6;
/// The narrowest the plain window's list gets: as wide as Add, Remove and Properties in a row.
const MIN_ROW_W: i32 = 3 * BUTTON_W + 2 * ROW_GAP;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Close,
    Add,
    Remove(u32),
    Properties(u32),
}

pub struct Users {
    pub form: Form,
    pub list: TileList,
    pub rows: Vec<User>,
    pub pictures: Vec<Canvas>,
    pub list_focus: bool,
    pub failed: Option<String>,
    pub loaded: bool,
    /// A change is under way: Remove greys until it lands.
    pub busy: bool,
    /// What a long change is doing, shown in place of the intro while it runs.
    status: Option<String>,
    /// Laid out as a settings page with a side pane ([`Users::restyle`]).
    pane: bool,
    /// Add and Remove wear the administrator shield ([`Users::shield_tasks`]).
    shield: bool,
    /// The nav row across the top, while [`Users::row_height`] is not 0.
    pub nav: Nav,
    /// The nav row's height on the surface; 0 while it is off.
    top: i32,
    /// How much shorter than its design the list is laid out at 100%, so the buttons under it
    /// stay in a client cut short ([`Users::fit`]).
    short: i32,
    /// How much narrower than its design the list is laid out at 100%, so the buttons at its
    /// right stay in a client cut narrow ([`Users::fit`]).
    narrow: i32,
}

/// The list's entries: your account under one heading, the rest under another, each name holding
/// `query` (any case) shown.
pub fn entries(rows: &[User], query: &str) -> Vec<Entry> {
    let query = query.trim().to_lowercase();
    let mut out = Vec::new();
    let mut others = false;
    for (i, u) in rows.iter().enumerate() {
        if !u.shown_name().to_lowercase().contains(&query) {
            continue;
        }
        if u.you {
            out.push(Entry::Header(tr!("accounts-your-account")));
        } else if !others {
            out.push(Entry::Header(tr!("accounts-other-accounts")));
            others = true;
        }
        out.push(Entry::Row(i));
    }
    out
}

/// The window as a settings page: Add, Properties and Remove as task links in the pane, the
/// intro under the heading, Close on the band.
fn pane_form() -> Form {
    let x = PANE_W + MARGIN;
    let task_w = PANE_W - 2 * TASK_X;
    let task = |k: i32| TASK_Y + k * TASK_PITCH;
    Form::new(vec![
        Item::label_at(
            "intro",
            x,
            HEADING.bottom() + 6,
            LIST.width,
            &tr!("accounts-intro"),
        ),
        Item::task_at(ADD, TASK_X, task(0), task_w, &tr!("accounts-task-add")),
        Item::task_at(
            PROPS,
            TASK_X,
            task(1),
            task_w,
            &tr!("accounts-task-properties"),
        ),
        Item::task_at(
            REMOVE,
            TASK_X,
            task(2),
            task_w,
            &tr!("accounts-task-remove"),
        ),
        Item::button(
            CLOSE,
            Rect::new(PANE_LIST.right() - BUTTON_W, CLOSE_Y, BUTTON_W, BUTTON_H),
            &kit_tr!("close"),
            true,
            true,
        ),
    ])
}

fn window_form() -> Form {
    Form::new(vec![
        Item::label_at("intro", MARGIN, 12, LIST.width, &tr!("accounts-intro")),
        Item::button_at(ADD, MARGIN, ROW_Y, BUTTON_W, &tr!("accounts-add"), true),
        Item::button_at(
            REMOVE,
            MARGIN + BUTTON_W + ROW_GAP,
            ROW_Y,
            BUTTON_W,
            &tr!("accounts-remove"),
            false,
        ),
        Item::button_at(
            PROPS,
            LIST.right() - BUTTON_W,
            ROW_Y,
            BUTTON_W,
            &tr!("accounts-properties"),
            false,
        ),
        Item::rule("rule", Rect::new(MARGIN, CLOSE_Y - 10, LIST.width, 1)),
        Item::button(
            CLOSE,
            Rect::new(LIST.right() - BUTTON_W, CLOSE_Y, BUTTON_W, BUTTON_H),
            &kit_tr!("close"),
            true,
            true,
        ),
    ])
}

impl Users {
    pub fn new() -> Users {
        let mut u = Users {
            form: window_form(),
            list: TileList::new(TILE_H),
            rows: Vec::new(),
            pictures: Vec::new(),
            list_focus: false,
            failed: None,
            loaded: false,
            busy: false,
            status: None,
            pane: false,
            shield: false,
            nav: Nav::default(),
            top: 0,
            short: 0,
            narrow: 0,
        };
        u.write();
        u
    }

    /// Lay the window out for a client `(w, h)` at text size `u`: in one cut short the list
    /// gives up height, down to a tile and a half, and the buttons under it move up with its
    /// bottom; in one cut narrow it gives up width, down to [`MIN_LIST_W`] ([`MIN_ROW_W`] plain),
    /// and the buttons at its right move left with its right edge and the lines across it
    /// narrow.
    pub fn fit(&mut self, (w, h): (i32, i32), u: TextUnits) {
        let full = self.design_list();
        let room = (u.within(w), u.within(h - self.top));
        let short = room::give(self.client().1 - room.1, full.height, TILE_H * 3 / 2);
        let least = if self.pane { MIN_LIST_W } else { MIN_ROW_W };
        let narrow = (self.client().0 - room.0).clamp(0, (full.width - least).max(0));
        let (dx, dy) = (narrow - self.narrow, short - self.short);
        if (dx, dy) == (0, 0) {
            return;
        }
        let below = full.bottom() - self.short;
        let right = full.right() - self.narrow;
        for it in self.form.items.iter_mut() {
            if it.rect.y >= below {
                it.rect.y -= dy;
            }
            if it.rect.right() == right {
                match it.rect.x <= full.x {
                    true => it.rect.width -= dx,
                    false => it.rect.x -= dx,
                }
            }
        }
        (self.short, self.narrow) = (short, narrow);
        self.list.clamp(self.list_rect(), self.form.units());
    }

    fn design_list(&self) -> Rect {
        if self.pane { PANE_LIST } else { LIST }
    }

    /// Lay the window out as a settings page with a side pane (`pane`), or plain.
    pub fn restyle(&mut self, pane: bool) {
        if self.pane == pane {
            return;
        }
        self.pane = pane;
        self.form = if pane { pane_form() } else { window_form() };
        self.shield_tasks(self.shield);
        (self.short, self.narrow) = (0, 0);
        self.set_row(self.top);
        self.write();
        self.show_status();
    }

    /// Show `status` in place of the intro until it is set back to None.
    pub fn set_status(&mut self, status: Option<String>) {
        self.status = status;
        self.show_status();
    }

    fn show_status(&mut self) {
        let intro = tr!("accounts-intro");
        self.form
            .set_text("intro", self.status.as_deref().unwrap_or(&intro));
    }

    /// Add and Remove wear the administrator shield while `on`: for a Standard account, adding
    /// and removing an account ask for an administrator.
    pub fn shield_tasks(&mut self, on: bool) {
        self.shield = on;
        self.form.set_shield(ADD, on);
        self.form.set_shield(REMOVE, on);
    }

    /// The client at 100%, under the nav row.
    pub fn client(&self) -> (i32, i32) {
        if self.pane { PANE_CLIENT } else { CLIENT }
    }

    /// Lay the nav row `h` tall across the top of a settings page, the rest moved down under
    /// it; 0 takes it away. The row's search filters the list only while it shows.
    pub fn set_row(&mut self, h: i32) {
        let top = if self.pane { h } else { 0 };
        let toggled = (top > 0) != (self.top > 0);
        self.top = top;
        self.form.origin = (0, self.top);
        if toggled {
            self.filter();
        }
    }

    /// The text the list is filtered by: the row's search while the row shows.
    fn query(&self) -> &str {
        match self.top > 0 {
            true => self.nav.row.search.text(),
            false => "",
        }
    }

    /// The nav row's height on the surface; 0 while it is off.
    pub fn row_height(&self) -> i32 {
        self.top
    }

    /// `r`, laid out at 100% under the row, on the surface at the text size of the last draw.
    fn at(&self, r: Rect) -> Rect {
        let r = self.form.units().rect(r);
        Rect::new(r.x, r.y + self.top, r.width, r.height)
    }

    /// The pane's heading, as narrow as the list, at the text size the form was last drawn at.
    fn heading(&self) -> Rect {
        let r = HEADING;
        self.at(Rect::new(r.x, r.y, r.width - self.narrow, r.height))
    }

    /// The list's rect at the text size the form was last drawn at.
    pub fn list_rect(&self) -> Rect {
        let r = self.design_list();
        self.at(Rect::new(
            r.x,
            r.y,
            r.width - self.narrow,
            r.height - self.short,
        ))
    }

    pub fn selected(&self) -> Option<&User> {
        self.list.selected_row().and_then(|i| self.rows.get(i))
    }

    fn selected_uid(&self) -> Option<u32> {
        self.selected().map(|u| u.uid)
    }

    /// The accounts as read, with pictures. The selection follows its account; with none, yours is
    /// picked. The first read hands the keyboard to the list, the window's first stop.
    pub fn refresh(&mut self, rows: Vec<User>, pictures: Vec<Canvas>) {
        let first = !self.loaded;
        let keep = self.selected_uid();
        self.rows = rows;
        self.pictures = pictures;
        self.list.entries = entries(&self.rows, self.query());
        self.list.labels = (self.rows.iter())
            .map(|u| u.shown_name().to_string())
            .collect();
        let yours = self.rows.iter().position(|u| u.you);
        let pick = keep
            .and_then(|uid| self.rows.iter().position(|u| u.uid == uid))
            .or(yours);
        self.list.select_row(pick);
        self.list.clamp(self.list_rect(), self.form.units());
        self.failed = None;
        self.loaded = true;
        self.write();
        if first {
            self.focus_first();
        }
    }

    /// The nav row's search changed: the list shows the accounts whose names hold it. A
    /// selected account the search hides stays unselected after the query clears.
    pub fn filter(&mut self) {
        let keep = self.list.selected_row();
        self.list.entries = entries(&self.rows, self.query());
        self.list.select_row(keep);
        self.list.clamp(self.list_rect(), self.form.units());
        self.write();
    }

    pub fn fail(&mut self, why: String) {
        self.rows.clear();
        self.pictures.clear();
        self.list.entries.clear();
        self.list.labels.clear();
        self.list.select_row(None);
        self.failed = Some(why);
        self.loaded = true;
        self.write();
        if self.list_focus {
            self.list_focus = false;
            self.form.focus_edge(false);
        }
    }

    pub fn blank_text(&self) -> Option<String> {
        match &self.failed {
            Some(why) => Some(why.clone()),
            None if !self.loaded => Some(tr!("accounts-reading")),
            None => None,
        }
    }

    fn write(&mut self) {
        let picked = self.selected().map(|u| u.you);
        let live = self.failed.is_none() && self.loaded;
        self.form.set_enabled(ADD, live);
        // Your own account cannot be deleted from inside its session.
        self.form
            .set_enabled(REMOVE, picked == Some(false) && !self.busy);
        self.form.set_enabled(PROPS, picked.is_some());
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::None => Outcome::None,
            form::Event::Pressed(id) => {
                self.list_focus = false;
                match (id, self.selected()) {
                    (ADD, _) => Outcome::Add,
                    (REMOVE, Some(u)) if !u.you && !self.busy => Outcome::Remove(u.uid),
                    (PROPS, Some(u)) => Outcome::Properties(u.uid),
                    (CLOSE, _) => Outcome::Close,
                    _ => Outcome::Redraw,
                }
            }
            form::Event::Default if self.list_focus => match self.selected_uid() {
                Some(uid) => Outcome::Properties(uid),
                None => Outcome::None,
            },
            form::Event::Default | form::Event::Cancel => Outcome::Close,
            _ => Outcome::Redraw,
        }
    }

    /// A left press inside [`Users::list_rect`]: the list takes the keyboard and picks a row; a double click opens Properties.
    pub fn list_press(&mut self, at: Click, cm: &ControlMetrics) -> Outcome {
        if self.blank_text().is_some() {
            return Outcome::None;
        }
        self.list_focus = true;
        self.form.set_focus(None);
        match self.list.press(self.list_rect(), at, cm) {
            Press::None => Outcome::None,
            Press::Redraw => Outcome::Redraw,
            Press::Row { activate, .. } => {
                self.write();
                match (activate, self.selected_uid()) {
                    (true, Some(uid)) => Outcome::Properties(uid),
                    _ => Outcome::Redraw,
                }
            }
        }
    }

    /// A key while the list holds the keyboard; None leaves it to the form.
    pub fn list_key(&mut self, key: &form::Key, cm: &ControlMetrics) -> Option<Outcome> {
        if self.blank_text().is_some() {
            return None;
        }
        if *key == form::Key::Enter {
            return self.selected_uid().map(Outcome::Properties);
        }
        if self.list.key(key, self.list_rect(), cm) {
            self.write();
            return Some(Outcome::Redraw);
        }
        None
    }

    /// Tab (`back` for Shift+Tab): the list is the stop before the form's first and after its
    /// last, while the accounts have loaded. Arriving from outside the window's stops, Tab
    /// takes the first and Shift+Tab the last.
    pub fn tab(&mut self, back: bool) {
        if self.list_focus {
            self.list_focus = false;
            self.form.focus_edge(back);
            return;
        }
        let moved = match self.form.focus() {
            Some(_) => self.form.tab_no_wrap(back),
            None if self.form.parked() => self.form.tab_from_parked(back),
            None => back && self.form.focus_edge(true),
        };
        if moved {
            return;
        }
        match self.blank_text() {
            None => {
                self.list_focus = true;
                self.form.set_focus(None);
            }
            Some(_) => {
                self.form.focus_edge(back);
            }
        }
    }

    /// The keyboard arriving from the nav row: the first stop.
    pub fn focus_first(&mut self) {
        self.list_focus = false;
        self.form.set_focus(None);
        self.tab(false);
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        self.write();
    }

    pub fn delete_key(&self) -> Outcome {
        match self.selected() {
            Some(u) if !u.you && !self.busy => Outcome::Remove(u.uid),
            _ => Outcome::None,
        }
    }

    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        let px = ctx.forms().fonts.size_px;
        oneshot::access_form(&self.form, tree, &ctx.text, px);
        let root = access::ROOT;
        let row = (self.top > 0).then(|| {
            let lay = self.nav.layout(ctx);
            self.nav.access(&lay, tree, root, ctx)
        });
        if let Some(Some(f)) = row {
            tree.set_focus(f);
        }
        if self.pane {
            let r = self.heading();
            tree.push(
                root,
                "heading",
                access::label(r, &tr!("accounts-heading"), true),
            );
        }
        let list = self.list_rect();
        if let Some(line) = self.blank_text() {
            tree.push(root, "empty", access::label(list, &line, true));
            return;
        }
        let lay = tilelist::layout(&self.list, list, &ctx.theme.controls());
        let row = tilelist::access(
            &self.list,
            &lay,
            |i| {
                (
                    self.rows[i].shown_name().to_string(),
                    caption(&self.rows[i]),
                )
            },
            tree,
            root,
            "accounts",
            &tr!("accounts-list"),
        );
        if self.list_focus {
            tree.set_focus(row);
        }
    }

    /// The window: the form, then the list over its rect, both at the text size.
    pub fn draw(&self, c: &mut Canvas, ctx: &Ctx) {
        let cs = &ctx.theme.colors;
        let forms = ctx.forms();
        let form_paint = Paint {
            s: 1,
            ..forms.paint()
        };
        c.fill_rect(c.bounds(), cs.button_face);
        let fpx = forms.fonts.size_px;
        self.form.drawn_with(&form_paint);
        let form_paint = match page::inks(&form_paint).filter(|_| self.pane) {
            Some(inks) => self.draw_page(c, ctx, &form_paint, &inks, fpx),
            None => form_paint,
        };
        form::draw(c, &ctx.text, &form_paint, &self.form, !self.list_focus, fpx);
        let row = (self.top > 0).then(|| self.nav.layout(ctx));
        if let Some(lay) = &row {
            self.nav.draw(c, lay, ctx);
        }
        let px = ctx.theme.fonts.size_px;
        let paint = Paint {
            s: 1,
            ..ctx.theme.paint()
        };
        let cm = ctx.theme.controls();
        let list = self.list_rect();
        if let Some(line) = self.blank_text() {
            tilelist::draw_blank(c, &ctx.text, &paint, list, &cm, &line, px);
            return;
        }
        let lay = tilelist::layout(&self.list, list, &cm);
        tilelist::draw(
            c,
            &ctx.text,
            &paint,
            &self.list,
            &lay,
            px,
            |c, r, i, sel| {
                let u = &self.rows[i];
                let cap = caption(u);
                let tile = Tile {
                    icon: self.pictures.get(i),
                    title: u.shown_name(),
                    tag: "",
                    detail: "",
                    caption: &cap,
                    greyed: false,
                };
                tilelist::draw_tile(c, &ctx.text, &paint, r, &tile, sel, px, lay.text);
            },
        );
        if let Some(lay) = &row {
            self.nav.draw_lists(c, lay, ctx);
        }
    }
}

impl Users {
    /// The settings page under the form: white content over the band, the side pane down to the
    /// band and the heading. Returns the paint the form draws with.
    fn draw_page<'a>(
        &self,
        c: &mut Canvas,
        ctx: &Ctx,
        p: &Paint<'a>,
        inks: &PageInks,
        px: u32,
    ) -> Paint<'a> {
        let (w, h) = (PANE_CLIENT.0 - self.narrow, PANE_CLIENT.1 - self.short);
        let client = self.at(Rect::new(0, 0, w, h));
        let band_y = self.at(Rect::new(0, BAND_Y - self.short, 0, 0)).y;
        let content = draw_dialog_band(c, p, client, band_y);
        let pane_w = self.at(Rect::new(0, 0, PANE_W, 0)).width;
        let pane = Rect::new(0, client.y, pane_w, band_y - client.y);
        page::draw_pane(c, p, pane);
        let heading = tr!("accounts-heading");
        page::draw_heading(c, &ctx.text, inks, self.heading(), &heading, px);
        content
    }
}

pub fn caption(u: &User) -> String {
    tr!(
        "accounts-caption",
        kind = u.kind(),
        login = u.login.as_str(),
        on = match u.password_mode {
            _ if u.off && u.expired => "off",
            _ if u.off => "locked",
            PasswordMode::Empty => "none",
            _ if u.logged_on => "yes",
            _ => "no",
        }
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `n` list pictures: the silhouette at the list's 32 px.
    pub fn faces(n: usize) -> Vec<Canvas> {
        vec![reprisekit::art::userpic::silhouette(32); n]
    }

    pub fn user(uid: u32, login: &str, admin: bool, you: bool) -> User {
        User {
            path: format!("/org/freedesktop/Accounts/User{uid}"),
            uid,
            login: login.into(),
            real_name: String::new(),
            admin,
            icon: String::new(),
            home: format!("/home/{login}"),
            you,
            remote: Some(false),
            ..User::default()
        }
    }

    fn three() -> Vec<User> {
        vec![
            user(1000, "jo", true, true),
            user(1001, "al", false, false),
            user(1002, "sam", true, false),
        ]
    }

    /// The window fits its text, Add and Remove shielded, under every interface and text size.
    #[test]
    fn the_window_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut window = Users::new();
            window.shield_tasks(true);
            let mut page = Users::new();
            page.restyle(true);
            page.shield_tasks(true);
            let mut handing = Users::new();
            handing.set_status(Some(tr!("accounts-handing")));
            let mut page_handing = Users::new();
            page_handing.restyle(true);
            page_handing.set_status(Some(tr!("accounts-handing")));
            vec![
                ("users".into(), window.form),
                ("page".into(), page.form),
                ("handing".into(), handing.form),
                ("page handing".into(), page_handing.form),
            ]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_client_cut_short_shrinks_the_list_and_keeps_the_buttons_on_it() {
        let u150 = reprisekit::theme::Theme::default().with_form_text(150).text;
        for pane in [false, true] {
            let mut u = Users::new();
            u.restyle(pane);
            let wide = u150.size(u.client()).0;
            u.fit((wide, 464), u150);
            let full = u150.rect(u.design_list());
            let shown = u150.rect(Rect::new(0, 0, 0, u.design_list().height - u.short));
            assert!(shown.height < full.height, "pane {pane}: the list shrinks");
            for it in &u.form.items {
                assert!(
                    u150.rect(it.rect).bottom() <= 464,
                    "pane {pane}: {} {:?} inside the client",
                    it.id,
                    it.rect
                );
            }
            u.fit(u150.size(u.client()), u150);
            assert_eq!(u.short, 0, "pane {pane}: the whole client gives it back");
            let close = u.form.item(CLOSE).unwrap().rect;
            assert_eq!(close.y, CLOSE_Y, "pane {pane}: Close back at its place");
        }
    }

    /// At 200% a list cut short under "Other accounts" still shows the start of the next
    /// account, so the group does not read as empty.
    #[test]
    fn at_200_percent_a_list_cut_short_shows_part_of_the_next_account() {
        let theme = reprisekit::theme::Theme::default().with_text_size(200);
        let (cm, t) = (theme.controls(), theme.text);
        let mut u = Users::new();
        u.restyle(true);
        u.form.drawn_with(&theme.paint());
        u.refresh(
            vec![user(1000, "jo", true, true), user(1001, "sam", true, false)],
            faces(2),
        );
        let short = u.design_list().height - 165;
        u.fit((t.size(u.client()).0, t.len(u.client().1 - short)), t);
        let lay = tilelist::layout(&u.list, u.list_rect(), &cm);
        assert_eq!(
            lay.page, 3,
            "your account and the Other accounts heading show whole"
        );
        let other = lay.slots.last().expect("a slot");
        assert_eq!(
            u.list.entries[other.entry],
            Entry::Row(1),
            "sam shows in part"
        );
        assert!(other.rect.y < lay.inner.bottom() && other.rect.bottom() > lay.inner.bottom());
    }

    #[test]
    fn a_client_cut_narrow_narrows_the_list_and_keeps_close_on_it() {
        let u150 = reprisekit::theme::Theme::default().with_form_text(150).text;
        let mut u = Users::new();
        u.restyle(true);
        let full = u150.size(u.client());
        u.fit((688, full.1), u150);
        let room = u150.within(688);
        let right = PANE_LIST.right() - u.narrow;
        assert!(u.narrow > 0 && right <= room, "the list narrows to {right}");
        for it in &u.form.items {
            assert!(
                it.rect.right() <= room,
                "{} {:?} inside the client",
                it.id,
                it.rect
            );
        }
        let close = u.form.item(CLOSE).unwrap().rect;
        assert_eq!(
            close.right(),
            right,
            "Close stays under the list's right edge"
        );
        assert_eq!(u.form.item("intro").unwrap().rect.right(), right);
        u.fit((u150.len(300), full.1), u150);
        assert_eq!(
            PANE_LIST.width - u.narrow,
            MIN_LIST_W,
            "never under its least width"
        );
        u.fit(full, u150);
        assert_eq!(u.narrow, 0, "the whole client gives it back");
        let close = u.form.item(CLOSE).unwrap().rect;
        assert_eq!(close.right(), PANE_LIST.right(), "Close back at its place");
        assert_eq!(u.form.item("intro").unwrap().rect.width, LIST.width);
    }

    #[test]
    fn the_plain_window_cut_narrow_keeps_properties_clear_of_remove() {
        let u200 = reprisekit::theme::Theme::default().with_form_text(200).text;
        let mut u = Users::new();
        let full = u200.size(u.client());
        u.fit((u200.len(150), full.1), u200);
        let remove = u.form.item(REMOVE).unwrap().rect;
        let props = u.form.item(PROPS).unwrap().rect;
        assert_eq!(LIST.width - u.narrow, MIN_ROW_W);
        assert!(
            props.x >= remove.right(),
            "Properties {props:?} right of Remove {remove:?}"
        );
    }

    fn enabled(u: &Users, id: &str) -> bool {
        matches!(
            u.form.item(id).map(|i| &i.control),
            Some(
                form::Control::Button { enabled: true, .. }
                    | form::Control::Link { enabled: true, .. }
            )
        )
    }

    /// As a settings page Add, Properties and Remove are task links in the pane, live as the
    /// buttons are; the list moves right of the pane and the window widens by it.
    #[test]
    fn a_settings_page_turns_the_buttons_into_task_links() {
        let mut u = Users::new();
        u.refresh(three(), faces(3));
        u.restyle(true);
        assert_eq!(u.client(), PANE_CLIENT);
        assert!(u.list_rect().x >= PANE_W, "{:?}", u.list_rect());
        for id in [ADD, PROPS, REMOVE] {
            let control = &u.form.item(id).unwrap().control;
            assert!(
                matches!(control, form::Control::Link { task: true, .. }),
                "{id}"
            );
        }
        assert!(enabled(&u, ADD) && enabled(&u, PROPS) && !enabled(&u, REMOVE));
        u.list_focus = true;
        u.list_key(&form::Key::Down, &ControlMetrics::CLASSIC);
        assert!(enabled(&u, REMOVE), "another account can go");
        assert_eq!(u.event(form::Event::Pressed(REMOVE)), Outcome::Remove(1001));
        u.restyle(false);
        assert_eq!(u.client(), CLIENT);
        let control = &u.form.item(REMOVE).unwrap().control;
        assert!(matches!(
            control,
            form::Control::Button { enabled: true, .. }
        ));
    }

    #[test]
    fn add_and_remove_wear_the_shield_in_the_window_and_on_the_settings_page() {
        let shielded = |u: &Users, id| u.form.item(id).unwrap().shield;
        let mut u = Users::new();
        u.shield_tasks(true);
        assert!(shielded(&u, ADD) && shielded(&u, REMOVE) && !shielded(&u, PROPS));
        u.restyle(true);
        assert!(shielded(&u, ADD) && shielded(&u, REMOVE) && !shielded(&u, PROPS));
        u.shield_tasks(false);
        assert!(!shielded(&u, ADD) && !shielded(&u, REMOVE));
        u.shield_tasks(true);
        u.restyle(false);
        assert!(shielded(&u, REMOVE), "kept through a restyle");
        u.restyle(true);
        assert!(shielded(&u, ADD), "kept through a restyle");
    }

    /// Glass's settings page, light and dark at scale 1 and 2: the nav row over the glass, the
    /// pane under it down to the band, the heading in the heading ink and the list beside the
    /// pane.
    #[test]
    fn the_settings_page_pins_its_pixels() {
        use reprisekit::glass::{Mode, Settings};
        use reprisekit::interface::Interface;
        let mut got = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            for k in [1, 2] {
                let g = Settings {
                    mode,
                    ..Settings::default()
                };
                let theme = reprisekit::interfaces::theme_with(
                    Interface::Glass,
                    Default::default(),
                    false,
                    &g,
                );
                let row_h = reprisekit::controls::navrow::height(&theme.controls());
                let text = std::rc::Rc::new(reprisekit::text::TextRenderer::load(&theme.fonts));
                let ctx = Ctx::new(
                    theme,
                    text,
                    reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load(
                        "test",
                        &[],
                    )),
                    repriseapp::Waker::noop(),
                )
                .with_size((PANE_CLIENT.0, PANE_CLIENT.1 + row_h));
                let mut u = Users::new();
                u.restyle(true);
                u.set_row(row_h);
                repriseapp::navrow::panel::set_place(&mut u.nav, crate::navhost::ME);
                u.refresh(three(), faces(3));
                let (w, h) = ctx.size;
                let mut c = Canvas::with_scale(w as u32, h as u32, k);
                u.draw(&mut c, &ctx);
                got.push((format!("{mode:?} {k}"), reprisekit::pins::hash(&c)));
                let inks = page::inks(&ctx.forms().paint()).unwrap();
                let cs = &ctx.theme.colors;
                let glass = (0..row_h).all(|y| c.get(1, y) >> 24 == 0);
                assert!(glass, "{mode:?} x{k}: the row's edge is the glass");
                let pane = c.get(2, row_h + 200);
                assert!(
                    pane != cs.window.argb() && pane != cs.button_face.argb(),
                    "{mode:?}"
                );
                let hd = Rect::new(HEADING.x, HEADING.y + row_h, HEADING.width, HEADING.height);
                let heading = (hd.y..hd.bottom())
                    .any(|y| (hd.x..hd.right()).any(|x| c.get(x, y) == inks.heading.argb()));
                assert!(heading, "{mode:?} x{k}: the heading");
                assert_eq!(c.get(2, h - 2), cs.button_face.argb(), "the band");
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/users_page.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn yours_and_the_others_get_their_own_headings() {
        assert_eq!(
            entries(&three(), ""),
            vec![
                Entry::Header(tr!("accounts-your-account")),
                Entry::Row(0),
                Entry::Header(tr!("accounts-other-accounts")),
                Entry::Row(1),
                Entry::Row(2),
            ]
        );
    }

    #[test]
    fn a_search_shows_the_accounts_whose_names_hold_it() {
        let rows = three();
        let name = rows[2].shown_name().to_uppercase();
        assert_eq!(
            entries(&rows, &name),
            vec![Entry::Header(tr!("accounts-other-accounts")), Entry::Row(2)]
        );
        assert_eq!(entries(&rows, "zzz"), vec![]);
    }

    fn search(u: &mut Users, text: &str) {
        u.nav.row.search.clear();
        u.nav.row.search.edit.paste(text, &[]);
        u.filter();
    }

    /// Users under Glass's settings page with the row on, the accounts read.
    fn with_row() -> Users {
        let mut u = Users::new();
        u.restyle(true);
        u.set_row(30);
        u.refresh(three(), faces(3));
        u
    }

    #[test]
    fn a_search_that_hides_the_selected_account_greys_its_buttons() {
        let mut u = with_row();
        u.list.select_row(Some(2));
        search(&mut u, "sam");
        assert_eq!(u.selected().map(|s| s.uid), Some(1002));
        assert!(enabled(&u, PROPS) && enabled(&u, REMOVE));
        search(&mut u, "zzz");
        assert_eq!(u.selected().map(|s| s.uid), None);
        assert!(!enabled(&u, PROPS) && !enabled(&u, REMOVE) && enabled(&u, ADD));
        search(&mut u, "");
        assert_eq!(u.selected().map(|s| s.uid), None);
        assert!(!enabled(&u, PROPS) && !enabled(&u, REMOVE));
    }

    /// A live switch to Blue takes the row away and the filter with it; back under Glass the
    /// kept text filters again.
    #[test]
    fn a_search_filters_the_list_only_while_the_row_shows() {
        let mut u = with_row();
        search(&mut u, "zzz");
        assert!(u.list.entries.is_empty());
        u.restyle(false);
        u.set_row(0);
        assert_eq!(u.list.entries, entries(&u.rows, ""));
        u.refresh(three(), faces(3));
        assert_eq!(
            u.list.entries,
            entries(&u.rows, ""),
            "a refresh keeps it off"
        );
        assert_eq!(u.nav.row.search.text(), "zzz");
        u.restyle(true);
        u.set_row(30);
        assert!(u.list.entries.is_empty());
    }

    #[test]
    fn your_account_is_picked_first_and_cannot_be_removed() {
        let mut u = Users::new();
        assert_eq!(u.blank_text().as_deref(), Some("Reading the accounts..."));
        u.refresh(three(), faces(3));
        assert_eq!(u.selected().map(|s| s.login.as_str()), Some("jo"));
        assert!(enabled(&u, PROPS) && enabled(&u, ADD));
        assert!(!enabled(&u, REMOVE));
        assert_eq!(u.delete_key(), Outcome::None);
        u.list_focus = true;
        u.list_key(&form::Key::Down, &ControlMetrics::CLASSIC);
        assert_eq!(u.selected().map(|s| s.login.as_str()), Some("al"));
        assert!(enabled(&u, REMOVE));
        assert_eq!(u.delete_key(), Outcome::Remove(1001));
        assert_eq!(
            u.event(form::Event::Pressed(PROPS)),
            Outcome::Properties(1001)
        );
    }

    fn stop(u: &Users) -> &'static str {
        match u.form.focus() {
            _ if u.list_focus => "list",
            Some(i) => u.form.items[i].id,
            None => "none",
        }
    }

    #[test]
    fn tab_reaches_the_list_before_the_buttons() {
        let mut u = Users::new();
        u.refresh(three(), faces(3));
        u.list_focus = true;
        u.list_key(&form::Key::Down, &ControlMetrics::CLASSIC);
        u.list_focus = false;
        u.form.focus_id(CLOSE);
        let mut order = Vec::new();
        for _ in 0..6 {
            u.tab(false);
            order.push(stop(&u));
        }
        assert_eq!(order, ["list", ADD, REMOVE, PROPS, CLOSE, "list"]);
        u.tab(true);
        assert_eq!(stop(&u), CLOSE);
        u.focus_first();
        assert_eq!(stop(&u), "list");
        u.list_focus = false;
        u.form.set_focus(None);
        u.tab(true);
        assert_eq!(
            stop(&u),
            CLOSE,
            "Shift+Tab from outside takes the last stop"
        );

        u.form.focus_id(REMOVE);
        u.set_busy(true);
        assert!(u.form.parked());
        u.tab(false);
        assert_eq!(stop(&u), PROPS, "Tab steps on from the greyed Remove");
        u.set_busy(false);
        u.form.focus_id(REMOVE);
        u.set_busy(true);
        u.tab(true);
        assert_eq!(stop(&u), ADD, "Shift+Tab steps back from the greyed Remove");
        u.set_busy(false);

        u.focus_first();
        u.fail("AccountsService is not running.".into());
        assert_eq!(
            stop(&u),
            CLOSE,
            "a failed read takes the keyboard off the list"
        );
        u.focus_first();
        assert_eq!(stop(&u), CLOSE, "a list with no accounts is no stop");
    }

    #[test]
    fn enter_after_a_keyboard_remove_leaves_the_window_open() {
        let mut u = Users::new();
        u.refresh(three(), faces(3));
        u.list_focus = true;
        u.list_key(&form::Key::Down, &ControlMetrics::CLASSIC);
        u.form.focus_id(REMOVE);
        let press = u.form.key(form::Key::Enter);
        assert_eq!(u.event(press), Outcome::Remove(1001));
        u.set_busy(true);
        let again = u.form.key(form::Key::Enter);
        assert_eq!(u.event(again), Outcome::None);
    }

    #[test]
    fn the_selection_follows_its_account_across_a_refresh() {
        let mut u = Users::new();
        u.refresh(three(), faces(3));
        u.list.select_row(Some(2));
        let mut fewer = three();
        fewer.remove(1);
        u.refresh(fewer, faces(2));
        assert_eq!(u.selected().map(|s| s.uid), Some(1002));
        u.refresh(three()[..1].to_vec(), faces(1));
        assert_eq!(u.selected().map(|s| s.uid), Some(1000));
    }

    /// At 200% the list's frame and its tiles and headings grow together: a press on the third
    /// grown tile picks it.
    #[test]
    fn at_200_percent_the_tiles_grow_with_the_list() {
        let theme = reprisekit::theme::Theme::default().with_text_size(200);
        let (cm, t) = (theme.controls(), theme.text);
        let mut u = Users::new();
        u.form.drawn_with(&theme.paint());
        u.refresh(three(), faces(3));
        let list = u.list_rect();
        assert_eq!(list, t.rect(LIST));
        let lay = tilelist::layout(&u.list, list, &cm);
        let third = lay.slots[4].rect;
        assert_eq!(third.height, t.len(TILE_H));
        assert_eq!(third.y, list.y + 2 + 2 * t.len(31) + 2 * t.len(TILE_H));
        let at = theme.metrics.click(third.x + 60, third.bottom() - 4, 0);
        u.list_press(at, &cm);
        assert_eq!(u.selected().map(|s| s.login.as_str()), Some("sam"));
    }

    #[test]
    fn an_account_says_no_password_and_a_locked_one_only_what_is_known() {
        let says = |off, expired, password_mode| {
            let u = User {
                off,
                expired,
                password_mode,
                ..user(1001, "al", false, false)
            };
            caption(&u).replace("Standard user - al", "")
        };
        use PasswordMode::{Empty, Regular};
        assert_eq!(says(true, true, Regular), " - Switched off");
        assert_eq!(says(true, false, Regular), " - Password locked");
        assert_eq!(says(false, false, Empty), " - No password");
        assert_eq!(says(false, false, Regular), "");
    }

    #[test]
    fn a_failed_read_says_why_and_greys_the_buttons() {
        let mut u = Users::new();
        u.fail(reprisekit::tr!("accounts-unreadable"));
        assert_eq!(
            u.blank_text().as_deref(),
            Some(
                "User Accounts needs AccountsService. Install the accountsservice package, \
                 then open User Accounts again."
            )
        );
        assert!(!enabled(&u, ADD) && !enabled(&u, PROPS));
        assert_eq!(caption(&three()[0]), "Administrator - jo");
        let on = User {
            logged_on: true,
            ..three()[1].clone()
        };
        assert_eq!(
            caption(&on),
            format!("{} - Logged on", caption(&three()[1]))
        );
    }
}
