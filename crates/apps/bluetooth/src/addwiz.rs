//! The Add Bluetooth Device Wizard. Nothing here reads the bus: the host feeds it snapshots,
//! the agent's requests and the pairing's result, and turns the [`Outcome`]s into commands.

use repriseapp::Ctx;
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{BUTTON_H, LINE_H};
use reprisekit::controls::form::{self, Item};
use reprisekit::controls::metrics::ControlMetrics;
use reprisekit::controls::tilelist::{self, Entry, Press, TILE_H, Tile, TileList};
use reprisekit::controls::wizard::{self, Header, INTERIOR_BODY, Wizard};
use reprisekit::interface::Interface;
use reprisekit::interfaces;
use reprisekit::look::Paint;
use reprisekit::pointer::Click;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{TextRenderer, wrap};
use reprisekit::theme::Theme;
use reprisekit::tr;
use reprisekit::trayart::TrayArt;

use crate::bz::{AgentRequest, Ask, Device, Snapshot};
use crate::icons::Icons;
use crate::passkey;

const READY: &str = "ready";
const STATUS: &str = "status";
const AGAIN: &str = "again";
const AGAIN_W: i32 = 100;

pub const LIST: Rect = Rect::new(
    INTERIOR_BODY.x,
    INTERIOR_BODY.y,
    INTERIOR_BODY.width,
    INTERIOR_BODY.height - BUTTON_H - 8,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Search,
    Pairing,
    Finish,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Close,
    StartDiscovery,
    StopDiscovery,
    SearchAgain,
    Pair(String),
    Cancel {
        discovery: bool,
        pairing: Option<String>,
    },
}

pub struct AddWizard {
    pub step: Step,
    pub page: Wizard,
    pub found: Vec<Device>,
    pub list: TileList,
    pub target: Option<Device>,
    pub ask: Option<AgentRequest>,
    discovering: bool,
    /// Finish: Ok(why the connect failed, if it did) when the device was
    /// added, Err(reason) when it was not.
    result: Option<Result<Option<String>, String>>,
    ready: bool,
    /// The interface the header's picture is drawn for ([`header_icon`]).
    interface: Interface,
}

fn para(
    id: &'static str,
    s: &str,
    body: Rect,
    y: i32,
    text: &TextRenderer,
    forms: &Theme,
) -> (Item, i32) {
    let lines = wrap(text, s, forms.text.len(body.width), forms.fonts.size_px);
    let refs: Vec<&str> = lines.iter().map(|l| &*l.text).collect();
    let item = Item::lines_at(id, body.x, y, body.width, &refs);
    (item, y + LINE_H * lines.len() as i32 + 12)
}

/// The interior pages' Bluetooth picture as interface `i` draws it in the notification area.
fn header_icon(i: Interface) -> Canvas {
    interfaces::tray_art(i, TrayArt::Bluetooth { on: true }, 32)
}

impl AddWizard {
    pub fn new(text: &TextRenderer, forms: &Theme) -> AddWizard {
        let mut w = AddWizard {
            step: Step::Welcome,
            page: Wizard::new(Header::default(), vec![], true, false),
            found: Vec::new(),
            list: TileList::new(TILE_H),
            target: None,
            ask: None,
            discovering: false,
            result: None,
            ready: false,
            interface: interfaces::interface_of(forms),
        };
        w.go(Step::Welcome, text, forms);
        w
    }

    /// The found-devices list on the page as last drawn: it grows with the page and moves with
    /// the body's scroll.
    pub fn list_rect(&self) -> Rect {
        let (dx, dy) = self.page.fit.offset();
        let r = Rect::new(LIST.x - dx, LIST.y - dy, LIST.width, LIST.height);
        self.page.form.units().rect(r)
    }

    /// Where the list shows: the body's view while the body scrolls.
    fn list_clip(&self) -> Option<Rect> {
        let (fit, form) = (&self.page.fit, &self.page.form);
        fit.scrolls(form).then(|| fit.clip(form))
    }

    /// Whether (`x`, `y`) is on the part of the list that shows.
    pub fn on_list(&self, x: i32, y: i32) -> bool {
        self.list_rect().contains(x, y) && self.list_clip().is_none_or(|r| r.contains(x, y))
    }

    pub fn target_path(&self) -> Option<&str> {
        self.target.as_ref().map(|d| d.path.as_str())
    }

    fn target_name(&self) -> String {
        self.target
            .as_ref()
            .map(|d| (crate::bz::one_line(&d.alias), &d.address))
            .map_or_else(
                || tr!("wizard-the-device"),
                |(alias, address)| match alias.is_empty() {
                    true => address.clone(),
                    false => alias,
                },
            )
    }

    pub fn reason(&self) -> Option<&str> {
        match &self.result {
            Some(Err(r)) => Some(r),
            _ => None,
        }
    }

    pub fn status(&self) -> String {
        if self.discovering {
            tr!("wizard-searching")
        } else if self.found.is_empty() {
            tr!("wizard-none-found")
        } else {
            tr!("wizard-search-finished")
        }
    }

    fn go(&mut self, step: Step, text: &TextRenderer, forms: &Theme) {
        self.step = step;
        self.page = match step {
            Step::Welcome => {
                let b = INTERIOR_BODY;
                let (intro, y) = para("intro", &tr!("wizard-intro"), b, b.y, text, forms);
                let (how, y) = para("how", &tr!("wizard-how"), b, y, text, forms);
                let check = Item::check(READY, b.x, y, &tr!("wizard-ready")).checked(self.ready);
                let mut w = Wizard::new(
                    Header {
                        title: tr!("wizard-welcome-title"),
                        subtitle: tr!("wizard-welcome-subtitle"),
                        icon: Some(header_icon(self.interface)),
                    },
                    vec![intro, how, check],
                    true,
                    false,
                );
                w.set_next_enabled(self.ready);
                w
            }
            Step::Search => {
                let y = LIST.bottom() + 8;
                let items = vec![
                    Item::label_at(STATUS, LIST.x, y + 5, LIST.width - AGAIN_W - 8, ""),
                    Item::button_at(
                        AGAIN,
                        LIST.right() - AGAIN_W,
                        y,
                        AGAIN_W,
                        &tr!("wizard-search-again"),
                        true,
                    ),
                ];
                Wizard::new(
                    Header {
                        title: tr!("wizard-select-title"),
                        subtitle: tr!("wizard-select-subtitle"),
                        icon: Some(header_icon(self.interface)),
                    },
                    items,
                    false,
                    false,
                )
            }
            Step::Pairing => {
                let name = self.target_name();
                let items = match &self.ask {
                    Some(req) => passkey::items(&req.ask, &name, INTERIOR_BODY, text, forms, true),
                    None => {
                        let b = INTERIOR_BODY;
                        vec![
                            para(
                                "connecting",
                                &tr!("wizard-connecting", name = name.as_str()),
                                b,
                                b.y,
                                text,
                                forms,
                            )
                            .0,
                        ]
                    }
                };
                let mut w = Wizard::new(
                    Header {
                        title: tr!("wizard-adding-title", name = name.as_str()),
                        subtitle: tr!("wizard-adding-subtitle"),
                        icon: Some(header_icon(self.interface)),
                    },
                    items,
                    false,
                    false,
                );
                w.set_back_enabled(false);
                // A typed code goes straight into the field.
                if self
                    .ask
                    .as_ref()
                    .is_some_and(|r| matches!(r.ask, Ask::PinCode | Ask::Passkey))
                {
                    w.form.focus_id(passkey::CODE);
                }
                let ready = self
                    .ask
                    .as_ref()
                    .is_some_and(|r| passkey::ready(&r.ask, &w.form));
                w.set_next_enabled(ready);
                w
            }
            Step::Finish => {
                let name = self.target_name();
                let lines: Vec<String> = match &self.result {
                    Some(Ok(None)) => vec![
                        tr!("wizard-added", name = name.as_str()),
                        tr!("wizard-added-ready"),
                    ],
                    Some(Ok(Some(e))) => vec![
                        tr!(
                            "wizard-added-unconnected",
                            name = name.as_str(),
                            error = e.as_str()
                        ),
                        tr!("wizard-added-unconnected-hint"),
                    ],
                    Some(Err(reason)) => vec![
                        tr!("wizard-failed", name = name.as_str()),
                        reason.clone(),
                        tr!("wizard-failed-hint"),
                    ],
                    None => vec![],
                };
                let outcome = match &self.result {
                    Some(Ok(None)) => "added",
                    Some(Ok(Some(_))) => "unconnected",
                    _ => "failed",
                };
                let b = INTERIOR_BODY;
                let mut items = Vec::new();
                let mut y = b.y;
                for (i, l) in lines.iter().enumerate() {
                    const IDS: [&str; 3] = ["finish0", "finish1", "finish2"];
                    let (item, next) = para(IDS[i.min(2)], l, b, y, text, forms);
                    items.push(item);
                    y = next;
                }
                let failed = matches!(self.result, Some(Err(_)));
                let mut w = Wizard::new(
                    Header {
                        title: tr!("wizard-finish-title"),
                        subtitle: tr!("wizard-finish-subtitle", outcome = outcome),
                        icon: Some(header_icon(self.interface)),
                    },
                    items,
                    !failed,
                    true,
                );
                w.set_cancel_enabled(false);
                w
            }
        };
        if step == Step::Search {
            self.sync_search();
        }
    }

    fn sync_search(&mut self) {
        let status = self.status();
        self.page.form.set_text(STATUS, &status);
        let picked = self.list.selected_row().is_some();
        self.page.set_next_enabled(picked);
    }

    fn fail(&mut self, reason: &str, text: &TextRenderer, forms: &Theme) {
        self.ask = None;
        self.result = Some(Err(reason.to_string()));
        self.go(Step::Finish, text, forms);
    }

    pub fn refresh(&mut self, s: &Snapshot, text: &TextRenderer, forms: &Theme) {
        if matches!(self.step, Step::Search | Step::Pairing) {
            match &s.adapter {
                None => return self.fail(&tr!("wizard-adapter-removed"), text, forms),
                Some(a) if !a.powered => {
                    return self.fail(&tr!("wizard-radio-off"), text, forms);
                }
                _ => {}
            }
        }
        self.discovering = s.adapter.as_ref().is_some_and(|a| a.discovering);
        match self.step {
            Step::Search => {
                let keep = self
                    .list
                    .selected_row()
                    .and_then(|i| self.found.get(i))
                    .map(|d| d.path.clone());
                self.found = s
                    .devices
                    .iter()
                    .filter(|d| !d.paired && d.heard && d.name.is_some())
                    .cloned()
                    .collect();
                self.list.entries = (0..self.found.len()).map(Entry::Row).collect();
                self.list.labels = self.found.iter().map(|d| d.alias.clone()).collect();
                self.list
                    .select_row(keep.and_then(|p| self.found.iter().position(|d| d.path == p)));
                self.list.clamp(self.list_rect(), self.page.form.units());
                self.sync_search();
            }
            Step::Pairing => {
                if let Some(d) = self
                    .target_path()
                    .and_then(|p| s.devices.iter().find(|d| d.path == p))
                {
                    self.target = Some(d.clone());
                }
            }
            Step::Welcome | Step::Finish => {}
        }
    }

    pub fn agent(
        &mut self,
        req: AgentRequest,
        text: &TextRenderer,
        forms: &Theme,
    ) -> Result<(), AgentRequest> {
        if self.step != Step::Pairing || self.target_path() != Some(req.device.as_str()) {
            return Err(req);
        }
        self.ask = Some(req);
        self.go(Step::Pairing, text, forms);
        Ok(())
    }

    /// BlueZ called off the request it is waiting on. True when the
    /// wizard held it; a shown code, which BlueZ does not wait on, is
    /// not what the call is about and stays up.
    pub fn agent_cancel(&mut self, text: &TextRenderer, forms: &Theme) -> bool {
        if !self.ask.as_ref().is_some_and(|r| r.done.is_some()) {
            return false;
        }
        self.ask = None;
        if self.step == Step::Pairing {
            self.go(Step::Pairing, text, forms);
        }
        true
    }

    pub fn paired(
        &mut self,
        device: &str,
        connect_error: Option<String>,
        text: &TextRenderer,
        forms: &Theme,
    ) {
        if self.step == Step::Pairing && self.target_path() == Some(device) {
            self.ask = None;
            self.result = Some(Ok(connect_error));
            self.go(Step::Finish, text, forms);
        }
    }

    pub fn pair_failed(
        &mut self,
        device: &str,
        reason: String,
        text: &TextRenderer,
        forms: &Theme,
    ) {
        if self.step == Step::Pairing && self.target_path() == Some(device) {
            self.fail(&reason, text, forms);
        }
    }

    fn next(&mut self, text: &TextRenderer, forms: &Theme) -> Outcome {
        match self.step {
            Step::Welcome => {
                self.go(Step::Search, text, forms);
                Outcome::StartDiscovery
            }
            Step::Search => {
                let Some(d) = self
                    .list
                    .selected_row()
                    .and_then(|i| self.found.get(i))
                    .cloned()
                else {
                    return Outcome::None;
                };
                let path = d.path.clone();
                self.target = Some(d);
                self.result = None;
                self.go(Step::Pairing, text, forms);
                Outcome::Pair(path)
            }
            Step::Pairing => {
                let Some(req) = self.ask.as_mut() else {
                    return Outcome::None;
                };
                let Some(a) = passkey::answer(&req.ask, &self.page.form) else {
                    return Outcome::None;
                };
                req.answer(a);
                self.ask = None;
                self.go(Step::Pairing, text, forms);
                Outcome::Redraw
            }
            Step::Finish => Outcome::Close,
        }
    }

    pub fn event(&mut self, ev: form::Event, text: &TextRenderer, forms: &Theme) -> Outcome {
        match self.page.event(ev) {
            wizard::Event::None => Outcome::None,
            wizard::Event::Redraw => Outcome::Redraw,
            wizard::Event::Page(form::Event::Changed(READY)) => {
                self.ready = self.page.form.checked(READY).unwrap_or(false);
                self.page.set_next_enabled(self.ready);
                Outcome::Redraw
            }
            wizard::Event::Page(form::Event::Pressed(AGAIN)) => {
                self.found.clear();
                self.list = TileList::new(TILE_H);
                self.discovering = true;
                self.sync_search();
                Outcome::SearchAgain
            }
            wizard::Event::Page(form::Event::Changed(_)) => {
                if let Some(req) = &self.ask {
                    let ready = passkey::ready(&req.ask, &self.page.form);
                    self.page.set_next_enabled(ready);
                }
                Outcome::Redraw
            }
            wizard::Event::Page(_) => Outcome::Redraw,
            wizard::Event::Back => match self.step {
                Step::Search => {
                    self.go(Step::Welcome, text, forms);
                    Outcome::StopDiscovery
                }
                Step::Finish if self.reason().is_some() => {
                    self.result = None;
                    self.target = None;
                    self.found.clear();
                    self.list = TileList::new(TILE_H);
                    self.go(Step::Search, text, forms);
                    Outcome::StartDiscovery
                }
                _ => Outcome::None,
            },
            wizard::Event::Next => self.next(text, forms),
            wizard::Event::Finish => Outcome::Close,
            wizard::Event::Cancel => Outcome::Cancel {
                discovery: self.step == Step::Search,
                pairing: (self.step == Step::Pairing)
                    .then(|| self.target_path().map(str::to_string))
                    .flatten(),
            },
        }
    }

    pub fn list_press(
        &mut self,
        at: Click,
        text: &TextRenderer,
        forms: &Theme,
        cm: &ControlMetrics,
    ) -> Outcome {
        if self.step != Step::Search {
            return Outcome::None;
        }
        match self.list.press(self.list_rect(), at, cm) {
            Press::None => Outcome::None,
            Press::Redraw => Outcome::Redraw,
            Press::Row {
                changed, activate, ..
            } => {
                self.sync_search();
                if activate {
                    self.next(text, forms)
                } else if changed {
                    Outcome::Redraw
                } else {
                    Outcome::None
                }
            }
        }
    }

    /// A key on the Search page's list. A typed letter stays on the list whether or not a device
    /// starts with it, so it never reaches a button's access key.
    pub fn list_key(&mut self, key: &form::Key, cm: &ControlMetrics) -> bool {
        if self.step != Step::Search {
            return false;
        }
        let rect = self.list_rect();
        if let Some(form::Key::Char(c)) = crate::typed(key)
            && reprisekit::selection::types_ahead(c)
        {
            if self.list.jump(c, rect, cm) {
                self.sync_search();
                self.reveal_selected(cm);
            }
            return true;
        }
        if !self.list.key(key, rect, cm) {
            return false;
        }
        self.sync_search();
        self.reveal_selected(cm);
        true
    }

    /// Scrolls the body as little as it takes for the list's selected row to show.
    fn reveal_selected(&mut self, cm: &ControlMetrics) -> bool {
        let Some(row) = self.list.selected_row() else {
            return false;
        };
        let lay = tilelist::layout(&self.list, self.list_rect(), cm);
        let slot = (lay.slots.iter()).find(|s| self.list.entries[s.entry] == Entry::Row(row));
        slot.is_some_and(|s| {
            (self.page.fit).show(&mut self.page.form, s.rect.intersect(&lay.inner))
        })
    }

    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        let px = self.page.form.units().px(ctx.base_px());
        let (mut focus, view) = self.page.access_view(tree, ROOT, &ctx.text, px);
        if self.step == Step::Search {
            let lay = tilelist::layout(&self.list, self.list_rect(), &ctx.theme.controls());
            let from = tree.pushed();
            focus = Some(tilelist::access(
                &self.list,
                &lay,
                |i| {
                    (
                        self.found[i].alias.clone(),
                        self.found[i].kind.name().to_string(),
                    )
                },
                tree,
                view.unwrap_or(ROOT),
                "found",
                &tr!("wizard-found-list"),
            ));
            if let Some(clip) = self.list_clip() {
                tree.clip(from, clip);
            }
        }
        if let Some(f) = focus {
            tree.set_focus(f);
        }
    }

    /// Draws the header's picture as interface `i` does; a look change reaches the program only
    /// as a draw.
    pub fn follow_interface(&mut self, i: Interface) {
        if self.interface == i {
            return;
        }
        self.interface = i;
        self.page.header.icon = Some(header_icon(i));
    }

    pub fn draw(&self, c: &mut Canvas, ctx: &Ctx, icons: &Icons) {
        let forms = ctx.forms();
        let back = wizard::draw(
            c,
            &ctx.text,
            &Paint {
                s: 1,
                ..forms.paint()
            },
            &self.page,
            true,
            forms.fonts.size_px,
        )
        .back;
        if self.step != Step::Search {
            return;
        }
        let px = ctx.theme.fonts.size_px;
        let lay = tilelist::layout(&self.list, self.list_rect(), &ctx.theme.controls());
        let paint = Paint {
            s: 1,
            back,
            ..ctx.theme.paint()
        };
        let clip = self.list_clip().unwrap_or(c.bounds());
        c.with_clip(clip, |c| {
            tilelist::draw(
                c,
                &ctx.text,
                &paint,
                &self.list,
                &lay,
                px,
                |c, r, i, sel| {
                    let d = &self.found[i];
                    let icon = icons.tile(d.kind, lay.text);
                    let tile = Tile {
                        icon: Some(&icon),
                        title: &d.alias,
                        tag: "",
                        detail: "",
                        caption: &d.kind.name(),
                        greyed: false,
                    };
                    tilelist::draw_tile(c, &ctx.text, &paint, r, &tile, sel, px, lay.text);
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bz::{Adapter, Answer, Kind};
    use reprisekit::access::accesskit::Role;
    use reprisekit::theme::{FontConfig, Metrics, Theme};

    struct T {
        text: TextRenderer,
        forms: Theme,
    }

    fn t() -> T {
        T {
            text: TextRenderer::load(&FontConfig::default()),
            forms: Theme::default(),
        }
    }

    fn dev(path: &str, name: Option<&str>, paired: bool, heard: bool) -> Device {
        Device {
            path: path.into(),
            name: name.map(Into::into),
            alias: name.unwrap_or("AA-BB").into(),
            kind: Kind::Gamepad,
            paired,
            heard,
            ..Device::default()
        }
    }

    fn snap(powered: bool, discovering: bool) -> Snapshot {
        Snapshot {
            adapter: Some(Adapter {
                path: "/a".into(),
                powered,
                discovering,
                ..Adapter::default()
            }),
            devices: vec![
                dev("/a/pad", Some("Pad"), false, true),
                dev("/a/cans", Some("Cans"), true, true),
                dev("/a/anon", None, false, true),
                dev("/a/old", Some("Old"), false, false),
            ],
            ..Snapshot::default()
        }
    }

    fn at_search(t: &T) -> AddWizard {
        let mut w = AddWizard::new(&t.text, &t.forms);
        w.page.form.set_check(READY, true);
        w.event(form::Event::Changed(READY), &t.text, &t.forms);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &t.text, &t.forms),
            Outcome::StartDiscovery
        );
        w.refresh(&snap(true, true), &t.text, &t.forms);
        w
    }

    /// The Search page listing `n` devices, fitted at 150% text to a client 464 px tall.
    fn cut_short_search(t: &T, n: usize) -> (AddWizard, Theme) {
        let mut w = at_search(t);
        let mut s = snap(true, true);
        s.devices = (0..n)
            .map(|i| dev(&format!("/a/d{i}"), Some(&format!("Dev {i}")), false, true))
            .collect();
        w.refresh(&s, &t.text, &t.forms);
        let forms = t.forms.with_form_text(150);
        w.page.form.drawn_with(&Paint {
            s: 1,
            ..forms.paint()
        });
        let client = (forms.text.len(wizard::CLIENT.0), 464);
        let px = forms.fonts.size_px;
        w.page.fit.fit(&mut w.page.form, client, &t.text, px);
        assert!(w.page.fit.scrolls(&w.page.form));
        (w, forms)
    }

    #[test]
    fn under_glass_the_header_wears_the_notification_areas_bluetooth() {
        let header = |w: &AddWizard| w.page.header.icon.clone();
        let glass = T {
            forms: reprisekit::interfaces::theme_for(Interface::Glass),
            ..t()
        };
        let mut w = at_search(&glass);
        let art = TrayArt::Bluetooth { on: true };
        let drawn = Some(interfaces::tray_art(Interface::Glass, art, 32));
        assert_eq!(header(&w), drawn);
        w.follow_interface(Interface::Classic);
        let classic = Some(interfaces::tray_art(Interface::Classic, art, 32));
        assert_ne!(classic, drawn);
        assert_eq!(header(&w), classic);
        assert_eq!(header(&at_search(&t())), classic);
    }

    #[test]
    fn a_search_page_cut_short_moves_its_list_with_the_body_and_clips_it() {
        let t = t();
        let (mut w, forms) = cut_short_search(&t, 4);
        let u = forms.text;
        let top = w.list_rect();
        assert!(w.page.fit.wheel(&mut w.page.form, 1000));
        let dy = w.page.fit.offset().1;
        let r = w.list_rect();
        assert_eq!(
            r.y,
            u.rect(Rect {
                y: LIST.y - dy,
                ..LIST
            })
            .y
        );
        assert_eq!(r.height, top.height, "the list keeps its height");
        let clip = w.page.fit.clip(&w.page.form);
        assert!(r.y < clip.y, "{r:?} starts under the header {clip:?}");
        assert!(
            !w.on_list(r.x + 4, r.y + 1),
            "the hidden top takes no press"
        );
        assert!(w.on_list(r.x + 4, clip.y + 1));
    }

    #[test]
    fn home_on_a_list_scrolled_under_the_header_scrolls_the_body_to_its_first_row() {
        let t = t();
        let (mut w, forms) = cut_short_search(&t, 12);
        let cm = forms.controls();
        assert!(
            w.list_key(&form::Key::Down, &cm),
            "the first key selects a row"
        );
        assert!(w.list_key(&form::Key::End, &cm));
        assert!(w.page.fit.wheel(&mut w.page.form, 1000));
        let end = w.page.fit.offset().1;
        assert!(w.list_key(&form::Key::Home, &cm));
        assert_eq!(w.list.selected_row(), Some(0));
        let lay = tilelist::layout(&w.list, w.list_rect(), &cm);
        let slot = (lay.slots.iter())
            .find(|s| w.list.entries[s.entry] == Entry::Row(0))
            .expect("the list shows its first row");
        let clip = w.page.fit.clip(&w.page.form);
        assert!(w.page.fit.offset().1 < end, "the body scrolled back up");
        let shown = clip.intersect(&slot.rect);
        assert_eq!(shown, slot.rect, "{slot:?} shows in {clip:?}");
    }

    #[test]
    fn the_list_cut_short_is_read_inside_the_bodys_view() {
        let t = t();
        let (w, forms) = cut_short_search(&t, 12);
        let ctx = crate::tests::test_ctx()
            .with_text_size(150)
            .with_size(w.page.fit.client());
        let mut tree = Tree::window("wizard", ctx.size);
        w.access(&mut tree, &ctx);
        let view = (tree.nodes())
            .find(|(_, n)| n.role() == Role::ScrollView)
            .map(|(id, n)| (id, n.bounds().unwrap()))
            .expect("the body's scroll view");
        let list = (tree.nodes())
            .find(|(_, n)| n.role() == Role::ListBox)
            .map(|(id, _)| id)
            .expect("the device list");
        let under = tree.get(view.0).unwrap().children().contains(&list);
        assert!(under, "the list hangs under the view");
        let next = forms
            .text
            .rect(w.page.form.item(wizard::NEXT).unwrap().rect);
        let rows = tree
            .nodes()
            .filter(|(_, n)| n.role() == Role::ListBoxOption);
        let mut cut = 0;
        for (_, n) in rows {
            let b = n.bounds().unwrap();
            let inside = b.y0 >= view.1.y0 && b.y1 <= view.1.y1;
            let outside = b.y1 <= view.1.y0 || b.y0 >= view.1.y1;
            assert!(inside || outside, "{b:?} is cut to {:?}", view.1);
            if inside {
                assert!(b.y1 <= next.y as f64, "{b:?} stays above Next {next:?}");
            }
            cut += usize::from(inside);
        }
        assert!(cut > 0, "rows show in the view");
    }

    fn pick_first(w: &mut AddWizard, t: &T) {
        let lay = tilelist::layout(&w.list, LIST, &ControlMetrics::CLASSIC);
        let r = lay.slots[0].rect;
        w.list_press(
            Metrics::default().click(r.x + 20, r.y + 20, 0),
            &t.text,
            &t.forms,
            &ControlMetrics::CLASSIC,
        );
    }

    #[test]
    fn every_control_on_every_page_has_a_name() {
        let (text, forms) = (TextRenderer::load(&FontConfig::default()), Theme::default());
        let ctx = crate::tests::test_ctx();
        let mut found = Vec::new();
        let mut check = |page: &str, w: &AddWizard| {
            w.page.form.drawn_with(&forms.paint());
            let mut tree = Tree::window("Add a device", wizard::CLIENT);
            w.access(&mut tree, &ctx);
            found.extend(tree.unnamed().into_iter().map(|n| format!("{page}: {n}")));
        };
        let mut w = AddWizard::new(&text, &forms);
        check("welcome", &w);
        w.page.form.set_check(READY, true);
        w.event(form::Event::Changed(READY), &text, &forms);
        w.event(form::Event::Pressed(wizard::NEXT), &text, &forms);
        w.refresh(&snap(true, true), &text, &forms);
        check("searching", &w);
        w.refresh(&snap(true, false), &text, &forms);
        w.list.select_row(Some(0));
        w.sync_search();
        check("searched", &w);
        w.event(form::Event::Default, &text, &forms);
        check("connecting", &w);
        for ask in [
            Ask::PinCode,
            Ask::Passkey,
            Ask::ShowPin("0000".into()),
            Ask::Confirm(1),
        ] {
            let req = AgentRequest {
                device: "/a/pad".into(),
                ask: ask.clone(),
                done: None,
            };
            w.agent(req, &text, &forms).unwrap();
            check(&format!("{ask:?}"), &w);
        }
        let mut w = AddWizard::new(&text, &forms);
        w.target = Some(dev("/a/pad", Some("Pad"), false, true));
        w.step = Step::Pairing;
        w.pair_failed("/a/pad", "Authentication Failed".into(), &text, &forms);
        check("failed", &w);
        assert_eq!(found, Vec::<String>::new());
    }

    /// Every page fits its text under every interface and text size: Welcome, the search
    /// running and done, connecting, each pairing request, and each way it finishes.
    #[test]
    fn every_page_fits_its_text() {
        let asks = [
            Ask::PinCode,
            Ask::Passkey,
            Ask::ShowPin("0000".into()),
            Ask::ShowPasskey(123_456),
            Ask::Confirm(123_456),
            Ask::Authorize,
        ];
        let over = reprisekit::interfaces::form_overflows(|_, forms, text| {
            let mut pages = Vec::new();
            let mut w = AddWizard::new(text, forms);
            pages.push(("welcome".to_string(), w.page.form.clone()));
            w.page.form.set_check(READY, true);
            w.event(form::Event::Changed(READY), text, forms);
            w.event(form::Event::Pressed(wizard::NEXT), text, forms);
            w.refresh(&snap(true, true), text, forms);
            pages.push(("searching".into(), w.page.form.clone()));
            w.refresh(&snap(true, false), text, forms);
            pages.push(("searched".into(), w.page.form.clone()));
            w.list.select_row(Some(0));
            w.sync_search();
            w.event(form::Event::Default, text, forms);
            pages.push(("connecting".into(), w.page.form.clone()));
            for ask in &asks {
                let req = AgentRequest {
                    device: "/a/pad".into(),
                    ask: ask.clone(),
                    done: None,
                };
                w.agent(req, text, forms).unwrap();
                pages.push((format!("{ask:?}"), w.page.form.clone()));
            }
            let finished = [
                None,
                Some(Ok("Host is down".to_string())),
                Some(Err("Authentication Failed".to_string())),
            ];
            for how in finished {
                let mut w = AddWizard::new(text, forms);
                w.target = Some(dev("/a/pad", Some("Pad"), false, true));
                w.step = Step::Pairing;
                match &how {
                    None => w.paired("/a/pad", None, text, forms),
                    Some(Ok(e)) => w.paired("/a/pad", Some(e.clone()), text, forms),
                    Some(Err(e)) => w.pair_failed("/a/pad", e.clone(), text, forms),
                }
                pages.push((format!("finish {how:?}"), w.page.form.clone()));
            }
            pages
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn welcome_next_waits_for_the_check() {
        let t = t();
        let mut w = AddWizard::new(&t.text, &t.forms);
        assert_eq!(
            w.event(form::Event::Default, &t.text, &t.forms),
            Outcome::None,
            "Next is greyed"
        );
        w.page.form.set_check(READY, true);
        w.event(form::Event::Changed(READY), &t.text, &t.forms);
        assert_eq!(
            w.event(form::Event::Default, &t.text, &t.forms),
            Outcome::StartDiscovery
        );
        assert_eq!(w.step, Step::Search);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::BACK), &t.text, &t.forms),
            Outcome::StopDiscovery
        );
        assert_eq!(w.step, Step::Welcome);
    }

    #[test]
    fn search_lists_named_unpaired_devices_in_range() {
        let t = t();
        let w = at_search(&t);
        let names: Vec<&str> = w.found.iter().map(|d| d.alias.as_str()).collect();
        assert_eq!(
            names,
            ["Pad"],
            "paired, nameless and out-of-range devices are left out"
        );
        assert_eq!(w.status(), "Searching for Bluetooth devices...");
    }

    #[test]
    fn a_letter_no_device_starts_with_stays_on_the_found_list() {
        let t = t();
        let mut w = at_search(&t);
        let mut s = snap(true, true);
        s.devices.push(dev("/a/mouse", Some("Mouse"), false, true));
        s.devices.push(dev("/a/buds", Some("Buds"), false, true));
        w.refresh(&s, &t.text, &t.forms);
        let cm = ControlMetrics::CLASSIC;
        let picked = |w: &AddWizard| w.list.selected_row().map(|i| w.found[i].path.clone());
        assert!(
            w.list_key(
                &form::Key::Edit(reprisekit::textedit::EditKey::Insert("b".into())),
                &cm
            ),
            "B is Buds, not < Back"
        );
        assert_eq!(w.step, Step::Search);
        assert_eq!(picked(&w).as_deref(), Some("/a/buds"));
        assert!(
            w.list_key(
                &form::Key::Edit(reprisekit::textedit::EditKey::Insert("n".into())),
                &cm
            ),
            "no device starts with N"
        );
        assert_eq!(
            (w.step, picked(&w).as_deref()),
            (Step::Search, Some("/a/buds")),
            "and Next is not pressed"
        );
    }

    #[test]
    fn picking_a_device_pairs_it() {
        let t = t();
        let mut w = at_search(&t);
        assert_eq!(
            w.event(form::Event::Default, &t.text, &t.forms),
            Outcome::None,
            "nothing picked"
        );
        pick_first(&mut w, &t);
        assert_eq!(
            w.event(form::Event::Default, &t.text, &t.forms),
            Outcome::Pair("/a/pad".into())
        );
        assert_eq!(w.step, Step::Pairing);
        assert_eq!(w.target_path(), Some("/a/pad"));
    }

    #[test]
    fn enter_after_picking_a_device_with_the_keyboard_presses_next() {
        let t = t();
        let mut w = at_search(&t);
        assert_eq!(w.page.form.focus(), None, "greyed Next holds no focus");
        assert!(w.list_key(&form::Key::Down, &ControlMetrics::CLASSIC));
        assert!(w.list.selected_row().is_some());
        let next = w.page.form.index_of(wizard::NEXT);
        assert_eq!(w.page.form.focus(), next, "lit again, Next has it back");
        let ev = w.page.form.key(form::Key::Enter);
        assert!(matches!(w.event(ev, &t.text, &t.forms), Outcome::Pair(_)));
    }

    #[test]
    fn the_targets_requests_become_the_page_and_others_come_back() {
        let t = t();
        let mut w = at_search(&t);
        pick_first(&mut w, &t);
        w.event(form::Event::Default, &t.text, &t.forms);
        let (done, wait) = async_channel::bounded(1);
        let other = AgentRequest {
            device: "/a/else".into(),
            ask: Ask::Authorize,
            done: None,
        };
        assert!(w.agent(other, &t.text, &t.forms).is_err());
        let mine = AgentRequest {
            device: "/a/pad".into(),
            ask: Ask::Confirm(1),
            done: Some(done),
        };
        assert!(w.agent(mine, &t.text, &t.forms).is_ok());
        assert_eq!(
            w.event(form::Event::Default, &t.text, &t.forms),
            Outcome::Redraw
        );
        assert_eq!(wait.try_recv(), Ok(Answer::Accept));
        assert!(w.ask.is_none(), "back to Connecting");
    }

    #[test]
    fn a_passkey_request_takes_typed_digits() {
        let t = t();
        let mut w = at_search(&t);
        pick_first(&mut w, &t);
        w.event(form::Event::Default, &t.text, &t.forms);
        let (done, wait) = async_channel::bounded(1);
        let req = AgentRequest {
            device: "/a/pad".into(),
            ask: Ask::Passkey,
            done: Some(done),
        };
        assert!(w.agent(req, &t.text, &t.forms).is_ok());
        for ch in "123456".chars() {
            let ev = w.page.form.key(form::Key::Char(ch));
            w.event(ev, &t.text, &t.forms);
        }
        assert_eq!(w.page.form.edit_text(passkey::CODE), "123456");
        w.event(form::Event::Default, &t.text, &t.forms);
        assert_eq!(wait.try_recv(), Ok(Answer::Passkey(123456)));
    }

    #[test]
    fn a_confirm_request_keeps_alt_n_for_next() {
        let t = t();
        let mut w = at_search(&t);
        pick_first(&mut w, &t);
        w.event(form::Event::Default, &t.text, &t.forms);
        let (done, _wait) = async_channel::bounded(1);
        let req = AgentRequest {
            device: "/a/pad".into(),
            ask: Ask::Confirm(7),
            done: Some(done),
        };
        assert!(w.agent(req, &t.text, &t.forms).is_ok());
        assert_eq!(
            w.page.form.key(form::Key::Access('d')),
            form::Event::Changed(passkey::NO)
        );
        assert_eq!(
            w.page.form.key(form::Key::Access('n')),
            form::Event::Pressed(wizard::NEXT)
        );
    }

    #[test]
    fn bluez_cancel_takes_only_a_request_it_waits_on() {
        let t = t();
        let mut w = at_search(&t);
        pick_first(&mut w, &t);
        w.event(form::Event::Default, &t.text, &t.forms);
        let shown = AgentRequest {
            device: "/a/pad".into(),
            ask: Ask::ShowPasskey(123456),
            done: None,
        };
        assert!(w.agent(shown, &t.text, &t.forms).is_ok());
        assert!(
            !w.agent_cancel(&t.text, &t.forms),
            "a shown code is not claimed"
        );
        assert!(w.ask.is_some(), "and stays up");
        let (done, _wait) = async_channel::bounded(1);
        let waiting = AgentRequest {
            device: "/a/pad".into(),
            ask: Ask::Passkey,
            done: Some(done),
        };
        assert!(w.agent(waiting, &t.text, &t.forms).is_ok());
        assert!(w.agent_cancel(&t.text, &t.forms));
        assert!(w.ask.is_none());
    }

    #[test]
    fn paired_goes_to_finish_and_a_failure_offers_back() {
        let t = t();
        let mut w = at_search(&t);
        pick_first(&mut w, &t);
        w.event(form::Event::Default, &t.text, &t.forms);
        w.pair_failed(
            "/a/pad",
            "The device did not accept the pairing.".into(),
            &t.text,
            &t.forms,
        );
        assert_eq!(w.step, Step::Finish);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::BACK), &t.text, &t.forms),
            Outcome::StartDiscovery
        );
        assert_eq!(w.step, Step::Search);
        w.refresh(&snap(true, true), &t.text, &t.forms);
        pick_first(&mut w, &t);
        w.event(form::Event::Default, &t.text, &t.forms);
        w.paired("/a/pad", None, &t.text, &t.forms);
        assert_eq!(w.step, Step::Finish);
        assert_eq!(
            w.event(form::Event::Default, &t.text, &t.forms),
            Outcome::Close
        );
    }

    #[test]
    fn radio_off_fails_the_search() {
        let t = t();
        let mut w = at_search(&t);
        w.refresh(&snap(false, false), &t.text, &t.forms);
        assert_eq!(w.step, Step::Finish);
        assert_eq!(w.reason(), Some("Bluetooth was turned off."));
        let mut w = at_search(&t);
        w.refresh(&Snapshot::default(), &t.text, &t.forms);
        assert_eq!(w.reason(), Some("The Bluetooth adapter was removed."));
    }

    #[test]
    fn cancel_stops_what_is_running() {
        let t = t();
        let mut w = at_search(&t);
        assert_eq!(
            w.event(form::Event::Cancel, &t.text, &t.forms),
            Outcome::Cancel {
                discovery: true,
                pairing: None
            }
        );
        let mut w = at_search(&t);
        pick_first(&mut w, &t);
        w.event(form::Event::Default, &t.text, &t.forms);
        assert_eq!(
            w.event(form::Event::Cancel, &t.text, &t.forms),
            Outcome::Cancel {
                discovery: false,
                pairing: Some("/a/pad".into())
            }
        );
    }
}
