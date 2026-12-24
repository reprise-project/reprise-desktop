//! The Add Printer Wizard. Nothing here talks to cupsd: the host feeds it the devices and
//! drivers it reads and turns the [`Outcome`]s into commands.

use std::path::PathBuf;

use reprisebus::avahi::unpercent;
use reprisekit::access::{ROOT, Tree};
use reprisekit::classic::widgets::{BUTTON_H, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::listbox::ListBox;
use reprisekit::controls::wizard::{self, Header, INTERIOR_BODY, Wizard};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::escape_mnemonic;
use reprisekit::tr;

use crate::cups::{self, Device, Driver, NewPrinter, Ppd, Snapshot};
use crate::folder::check_name;

const FOUND: &str = "found";
const DEVICES: &str = "devices";
const STATUS: &str = "status";
const AGAIN: &str = "again";
const TYPED: &str = "typed";
pub(crate) const ADDRESS: &str = "address";
const SEARCH: &str = "search";
const DRIVERS: &str = "drivers";
const DISK: &str = "disk";
pub(crate) const NAME: &str = "name";
const LOCATION: &str = "location";
const DEFAULT: &str = "default";
const TEST: &str = "test";
pub(crate) const ERROR: &str = "error";

const MAX_DRIVERS: usize = 400;
/// The driver rows a picked row is scrolled into: the list shows at least this many up to 150%
/// text.
const DRIVER_ROWS: usize = 6;

const B: Rect = INTERIOR_BODY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Choose,
    Driver,
    Name,
    /// cupsd refused the account and nothing here can ask for an administrator's password: the
    /// wizard says so before any page is filled in.
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// `prompt` lets a search cupsd refuses ask for an administrator's password.
    Search {
        prompt: bool,
    },
    Drivers,
    HaveDisk,
    Add {
        /// [`AddWizard::id`]
        wizard: u64,
        printer: NewPrinter,
        default: bool,
        test_page: bool,
    },
    Close,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Network {
    Browsing,
    Found(Vec<Device>),
    Off,
}

pub struct AddWizard {
    /// Whose add an answer is for: a wizard closed before may have sent the same name.
    pub id: u64,
    pub step: Step,
    pub page: Wizard,
    icon: Option<Canvas>,
    /// What cupsd's backends found, `None` while they search. [`cups::Error::Denied`] is a
    /// search without the password prompt that cupsd refused: until Search Again asks with the
    /// prompt, only the network printers show.
    local: Option<Result<Vec<Device>, cups::Error>>,
    network: Network,
    /// The rows of the found list: both of the above.
    devices: Vec<Device>,
    /// The pick itself, as the list goes on changing behind the later pages.
    device: Option<Device>,
    /// The pick left the list: no other row takes its place until the person picks one.
    pick_left: bool,
    typed: bool,
    address: String,
    /// `None` until read.
    ppds: Option<Result<Vec<Ppd>, String>>,
    asked_ppds: bool,
    search: String,
    /// The URI `search` and the driver belong to; picking another printer resets both.
    searched_for: Option<String>,
    shown: Vec<usize>,
    ppd: Option<String>,
    file: Option<PathBuf>,
    name: String,
    /// The URI `name` was given for; another pick replaces it with a fresh suggestion.
    named_for: Option<String>,
    location: String,
    make_default: bool,
    test_page: bool,
    /// An add was sent and not answered yet.
    pub adding: bool,
    error: String,
    /// The Name page's error took new text on the page as it is: the next fit rewraps and shows it.
    pub error_moved: bool,
    /// Finish and Search Again wear the shield: adding asks for an administrator.
    shield: bool,
}

/// Words of a device's make and model that name no model.
const FILLER: [&str; 5] = ["generic", "printer", "series", "using", "driver"];

/// The `shown` driver that best names `d`, as an index into `ppds`: a model word counts ten, any
/// other word of its make and model one. Ties go to a driver whose name holds the whole MDL, then
/// to the first row.
fn best_driver(d: &Device, ppds: &[Ppd], shown: &[usize]) -> Option<usize> {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')'))
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let mdl = (d.device_id.split(';'))
        .find_map(|f| {
            let (k, v) = f.split_once(':')?;
            matches!(k.trim(), "MDL" | "MODEL").then(|| v.trim().to_lowercase())
        })
        .unwrap_or_default();
    let maker = words(&d.maker());
    let mdl_words = words(&mdl);
    let mut want: Vec<(String, usize)> = words(&d.make_model)
        .into_iter()
        .chain(maker.iter().cloned())
        .chain(mdl_words.iter().cloned())
        .filter(|w| !FILLER.contains(&w.as_str()))
        .map(|w| {
            let model = w.chars().any(|c| c.is_ascii_digit())
                || mdl_words.contains(&w) && !maker.contains(&w);
            let weight = if model { 10 } else { 1 };
            (w, weight)
        })
        .collect();
    want.sort();
    want.dedup();
    let score = |i: usize| {
        let have = words(&ppds[i].make_model);
        (want.iter())
            .filter(|(w, _)| have.contains(w))
            .map(|(_, n)| n)
            .sum::<usize>()
    };
    let names_mdl = |i: usize| !mdl.is_empty() && ppds[i].make_model.to_lowercase().contains(&mdl);
    let (_, i) = shown
        .iter()
        .enumerate()
        .max_by_key(|&(row, &i)| (score(i), names_mdl(i), std::cmp::Reverse(row)))?;
    Some(*i)
}

fn para(id: &'static str, y: i32, s: &str) -> Item {
    Item::label_at(id, B.x, y, B.width, s)
}

fn list_selected(form: &Form, id: &str) -> Option<usize> {
    match form.item(id).map(|i| &i.control) {
        Some(Control::ListBox { list, .. }) => list.selected,
        _ => None,
    }
}

/// What address `uri` calls the printer: its host, or the end of its path where that is a share or
/// a device. Never its user name.
fn address_name(uri: &str) -> String {
    let uri = cups::without_userinfo(uri);
    let uri = uri.split(['?', '#']).next().unwrap_or_default();
    let name = match uri.split_once("://") {
        Some((scheme, rest)) if !scheme.eq_ignore_ascii_case("smb") => {
            let host = rest.split('/').next().unwrap_or_default();
            match host.strip_prefix('[') {
                Some(v6) => v6.split(']').next(),
                None => host.split(':').next(),
            }
        }
        _ => uri.trim_end_matches('/').rsplit('/').next(),
    };
    unpercent(name.unwrap_or_default())
}

pub fn suggest_name(from: &str) -> String {
    let words: Vec<String> = from
        .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '.'))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let name = words.join("_");
    let name: String = name.chars().take(60).collect();
    if name.is_empty() {
        "Printer".into()
    } else {
        name
    }
}

fn free_name(base: &str, s: &Snapshot) -> String {
    let taken = |n: &str| s.printers.iter().any(|p| p.name.eq_ignore_ascii_case(n));
    if !taken(base) {
        return base.into();
    }
    (2..)
        .map(|i| format!("{base}_{i}"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.into())
}

impl AddWizard {
    pub fn new(s: &Snapshot, icon: Option<Canvas>) -> AddWizard {
        let mut w = AddWizard {
            id: 0,
            step: Step::Choose,
            icon,
            page: Wizard::new(Header::default(), vec![], true, false),
            local: None,
            network: Network::Browsing,
            devices: Vec::new(),
            device: None,
            pick_left: false,
            typed: false,
            address: String::new(),
            ppds: None,
            asked_ppds: false,
            search: String::new(),
            searched_for: None,
            shown: Vec::new(),
            ppd: None,
            file: None,
            name: String::new(),
            named_for: None,
            location: String::new(),
            make_default: s.printers.is_empty(),
            test_page: false,
            adding: false,
            error: String::new(),
            error_moved: false,
            shield: false,
        };
        w.go(Step::Choose, s);
        w
    }

    fn uri(&self) -> Option<String> {
        if self.typed {
            return cups::address_uri(&self.address);
        }
        Some(self.device.as_ref()?.uri.clone())
    }

    fn chosen_device(&self) -> Option<&Device> {
        if self.typed {
            return None;
        }
        self.device.as_ref()
    }

    /// The found list's row to light: none while an address is typed.
    fn picked_row(&self) -> Option<usize> {
        let picked = self.chosen_device()?;
        self.devices.iter().position(|d| d.uri == picked.uri)
    }

    fn needs_driver(&self) -> bool {
        !self.uri().is_some_and(|u| cups::driverless_uri(&u))
    }

    fn driver(&self) -> Driver {
        if !self.needs_driver() {
            return Driver::Everywhere;
        }
        match (&self.file, &self.ppd) {
            (Some(f), _) => Driver::File(f.clone()),
            (None, Some(p)) => Driver::Ppd(p.clone()),
            (None, None) => Driver::Everywhere,
        }
    }

    fn interior(
        &self,
        title: &str,
        subtitle: &str,
        items: Vec<Item>,
        first: bool,
        last: bool,
    ) -> Wizard {
        Wizard::new(
            Header {
                title: title.into(),
                subtitle: Some(subtitle.into()),
                icon: self.icon.clone(),
            },
            items,
            first,
            last,
        )
    }

    fn go(&mut self, step: Step, s: &Snapshot) {
        self.step = step;
        self.page = match step {
            Step::Choose => self.choose_page(),
            Step::Driver => self.driver_page(),
            Step::Name => self.name_page(s),
            Step::Denied => self.denied_page(),
        };
        self.sync_next();
    }

    fn status(&self) -> String {
        let (n, network_only) = (self.devices.len(), self.local_pending());
        if network_only && self.shield && self.network == Network::Off {
            return tr!("wizard-search-asks");
        }
        let searching = match &self.local {
            None => true,
            Some(Err(e)) if !network_only => return e.text(),
            Some(_) => self.network == Network::Browsing,
        };
        let found = match n {
            _ if searching => return tr!("wizard-searching"),
            0 => tr!("wizard-none-found"),
            n => tr!("wizard-found", count = n),
        };
        if network_only && self.network != Network::Off {
            tr!("wizard-found-network", found = found)
        } else {
            tr!("wizard-found-local", found = found)
        }
    }

    /// cupsd's search has not run with the password prompt yet.
    fn local_pending(&self) -> bool {
        matches!(self.local, Some(Err(cups::Error::Denied)))
    }

    fn choose_page(&self) -> Wizard {
        let labels: Vec<String> = self.devices.iter().map(Device::label).collect();
        let status = self.status();
        let list_h = 104;
        let y_status = B.y + 20 + list_h + 6;
        let y_typed = y_status + BUTTON_H + 8;
        let items = vec![
            Item::radio(FOUND, B.x, B.y, &tr!("wizard-found-radio"), "how").checked(!self.typed),
            Item::new(
                DEVICES,
                Rect::new(B.x + 18, B.y + 20, B.width - 18, list_h),
                Control::ListBox {
                    list: ListBox::new(labels, self.picked_row()),
                    icons: Vec::new(),
                },
            )
            .named(tr!("wizard-found-list")),
            Item::label_at(STATUS, B.x + 18, y_status + 4, B.width - 18 - 100, &status),
            Item::button_at(
                AGAIN,
                B.right() - 96,
                y_status,
                96,
                &tr!("wizard-search-again"),
                self.local.is_some(),
            ),
            Item::radio(TYPED, B.x, y_typed, &tr!("wizard-typed-radio"), "how").checked(self.typed),
            Item::edit(
                ADDRESS,
                Rect::new(B.x + 18, y_typed + 18, B.width - 18, 21),
                &self.address,
                true,
            )
            .named(tr!("wizard-address")),
            Item::label_at(
                "hint",
                B.x + 18,
                y_typed + 44,
                B.width - 18,
                &tr!("wizard-address-hint"),
            )
            .enabled(false),
        ];
        let mut w = self.interior(
            &tr!("wizard-choose-title"),
            &tr!("wizard-choose-subtitle"),
            items,
            true,
            false,
        );
        if self.typed {
            w.form.focus_id(ADDRESS);
        } else {
            w.form.focus_id(DEVICES);
        }
        w
    }

    fn filter(&mut self) {
        let words: Vec<String> = self
            .search
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.shown = match &self.ppds {
            Some(Ok(p)) => p
                .iter()
                .enumerate()
                .filter(|(_, d)| {
                    let mm = d.make_model.to_lowercase();
                    words.iter().all(|w| mm.contains(w.as_str()))
                })
                .map(|(i, _)| i)
                .take(MAX_DRIVERS)
                .collect(),
            _ => Vec::new(),
        };
        if self.driver_rows().1.is_none() {
            self.ppd = None;
        }
    }

    fn driver_rows(&self) -> (Vec<String>, Option<usize>) {
        let Some(Ok(p)) = &self.ppds else {
            return (Vec::new(), None);
        };
        let rows = self
            .shown
            .iter()
            .map(|&i| p[i].make_model.clone())
            .collect();
        let at = self
            .ppd
            .as_ref()
            .and_then(|n| self.shown.iter().position(|&i| p[i].name == *n));
        (rows, at)
    }

    fn driver_list(&self) -> ListBox {
        let (rows, at) = self.driver_rows();
        let mut list = ListBox::new(rows, at);
        if let Some(i) = at {
            list.reveal(i, DRIVER_ROWS);
        }
        list
    }

    fn driver_status(&self) -> String {
        if let Some(f) = &self.file {
            return tr!(
                "wizard-driver-file",
                file = escape_mnemonic(&f.to_string_lossy())
            );
        }
        match &self.ppds {
            None => tr!("wizard-reading-drivers"),
            Some(Err(why)) => why.clone(),
            Some(Ok(_)) if self.shown.is_empty() => tr!("wizard-no-driver"),
            Some(Ok(_)) => String::new(),
        }
    }

    fn driver_page(&mut self) -> Wizard {
        let uri = self.uri();
        if self.searched_for != uri {
            self.search = self.chosen_device().map(Device::maker).unwrap_or_default();
            self.searched_for = uri;
            self.ppd = None;
            self.file = None;
        }
        self.filter();
        if self.ppd.is_none()
            && self.file.is_none()
            && let (Some(d), Some(Ok(p))) = (self.chosen_device(), &self.ppds)
        {
            self.ppd = best_driver(d, p, &self.shown).map(|i| p[i].name.clone());
        }
        let list = self.driver_list();
        let file = self.driver_status();
        let items = vec![
            Item::label_at("search_label", B.x, B.y + 4, 50, &tr!("wizard-search")),
            Item::edit(
                SEARCH,
                Rect::new(B.x + 52, B.y, B.width - 52, 21),
                &self.search,
                true,
            ),
            Item::new(
                DRIVERS,
                Rect::new(B.x, B.y + 28, B.width, 150),
                Control::ListBox {
                    list,
                    icons: Vec::new(),
                },
            )
            .named(tr!("wizard-driver-list")),
            Item::label_at(STATUS, B.x, B.y + 188, B.width - 106, &file),
            Item::button_at(
                DISK,
                B.right() - 96,
                B.y + 184,
                96,
                &tr!("wizard-have-disk"),
                true,
            ),
        ];
        let mut w = self.interior(
            &tr!("wizard-driver-title"),
            &tr!("wizard-driver-subtitle"),
            items,
            false,
            false,
        );
        w.form.focus_id(SEARCH);
        w
    }

    fn name_page(&mut self, s: &Snapshot) -> Wizard {
        let uri = self.uri();
        if self.name.trim().is_empty() || self.named_for != uri {
            let from = match self.chosen_device() {
                Some(d) if !d.info.is_empty() => d.info.clone(),
                Some(d) => d.make_model.clone(),
                None => address_name(uri.as_deref().unwrap_or_default()),
            };
            self.name = free_name(&suggest_name(&from), s);
            self.named_for = uri;
        }
        let items = vec![
            Item::label_at("name_label", B.x, B.y + 4, 90, &tr!("wizard-name")),
            Item::edit(
                NAME,
                Rect::new(B.x + 92, B.y, B.width - 92, 21),
                &self.name,
                true,
            ),
            Item::label_at("location_label", B.x, B.y + 34, 90, &tr!("wizard-location")),
            Item::edit(
                LOCATION,
                Rect::new(B.x + 92, B.y + 30, B.width - 92, 21),
                &self.location,
                true,
            ),
            para("hint", B.y + 58, &tr!("wizard-name-hint")).enabled(false),
            Item::check(DEFAULT, B.x, B.y + 90, &tr!("wizard-default")).checked(self.make_default),
            Item::check(TEST, B.x, B.y + 114, &tr!("wizard-test-page")).checked(self.test_page),
            Item::lines(
                ERROR,
                Rect::new(B.x, B.y + 146, B.width, B.bottom() - (B.y + 146)),
                &[&self.error],
            ),
        ];
        let mut w = self.interior(
            &tr!("wizard-name-title"),
            &tr!("wizard-name-subtitle"),
            items,
            false,
            true,
        );
        w.form.focus_id(NAME);
        w
    }

    fn denied_page(&self) -> Wizard {
        let why = cups::Error::NeedsHelper.text();
        let items = vec![Item::lines(
            ERROR,
            Rect::new(B.x, B.y, B.width, LINE_H * 6),
            &[&why],
        )];
        let mut w = self.interior(
            &tr!("wizard-denied-title"),
            &tr!("wizard-denied-subtitle"),
            items,
            true,
            false,
        );
        w.form.focus_id(wizard::CANCEL);
        w
    }

    fn can_next(&self) -> bool {
        match self.step {
            Step::Denied => false,
            Step::Choose => self.uri().is_some(),
            Step::Driver => self.file.is_some() || self.ppd.is_some(),
            Step::Name => !self.name.trim().is_empty() && !self.adding,
        }
    }

    pub fn shield_admin(&mut self, on: bool) {
        self.shield = on;
        self.sync_next();
    }

    fn sync_next(&mut self) {
        let (ok, idle) = (self.can_next(), !self.adding);
        self.page.set_next_enabled(ok);
        let shield = self.shield && self.page.last;
        self.page.form.set_shield(wizard::NEXT, shield);
        self.page.form.set_shield(AGAIN, self.shield);
        self.page
            .set_back_enabled(!matches!(self.step, Step::Choose | Step::Denied) && idle);
        self.page.set_cancel_enabled(idle);
    }

    /// What cupsd's backends found. A dismissed password prompt leaves the network list, or
    /// with no avahi-daemon an empty one: asking again would bring the prompt straight back.
    /// An account that can never add a printer gets the Denied page in place of the others.
    pub fn devices_in(&mut self, r: cups::Result<Vec<Device>>) -> Outcome {
        if matches!(r, Err(cups::Error::NeedsHelper)) {
            self.step = Step::Denied;
            self.page = self.denied_page();
            self.sync_next();
            return Outcome::Redraw;
        }
        self.local = Some(match r {
            Err(cups::Error::Dismissed) if self.network != Network::Off => Err(cups::Error::Denied),
            r => r,
        });
        self.found_changed()
    }

    /// `None` when avahi-daemon is not there.
    pub fn network_in(&mut self, found: Option<Vec<Device>>) -> Outcome {
        self.network = found.map_or(Network::Off, Network::Found);
        self.found_changed()
    }

    /// With no avahi-daemon an account cupsd refused gets the search through the helper right away,
    /// unless that asks for a password: then only the shielded Search Again asks.
    fn found_changed(&mut self) -> Outcome {
        let network = match &self.network {
            Network::Found(d) => d.as_slice(),
            _ => &[],
        };
        self.devices = match &self.local {
            Some(Ok(d)) => cups::merge(d, network),
            _ => cups::merge(&[], network),
        };
        if self.step == Step::Choose {
            self.follow_pick();
        }
        let fallback = self.local_pending() && self.network == Network::Off && !self.shield;
        if fallback {
            self.local = None;
        }
        self.show_found();
        if fallback {
            Outcome::Search { prompt: true }
        } else {
            Outcome::Redraw
        }
    }

    /// The pick stays on its printer in the list as it is, but never moves from an encrypted
    /// address to an unencrypted one. Only for the first page: the later ones show what was picked.
    fn follow_pick(&mut self) {
        let mut found = self.devices.iter();
        let now = match &self.device {
            Some(d) => found
                .clone()
                .find(|x| x.uri == d.uri)
                .or_else(|| found.find(|x| (x.encrypted() || !d.encrypted()) && cups::same(x, d))),
            None if !self.typed && !self.pick_left => found.next(),
            None => None,
        };
        self.pick_left |= self.device.is_some() && now.is_none();
        self.device = now.cloned();
    }

    /// In place, so a printer coming or going leaves the focus and a typed address alone.
    fn show_found(&mut self) {
        if self.step != Step::Choose {
            return;
        }
        let labels: Vec<String> = self.devices.iter().map(Device::label).collect();
        let selected = self.picked_row();
        if let Some(Control::ListBox { list, .. }) =
            self.page.form.item_mut(DEVICES).map(|i| &mut i.control)
        {
            list.top = list.top.min(labels.len().saturating_sub(1));
            list.items = labels;
            list.selected = selected;
        }
        let status = self.status();
        self.page.form.set_text(STATUS, &status);
        let again = self.local.is_some();
        self.page.form.set_enabled(AGAIN, again);
        self.sync_next();
    }

    /// A list that did not come is asked for again on the way back to the driver page.
    pub fn ppds_in(&mut self, r: cups::Result<Vec<Ppd>>, s: &Snapshot) {
        self.asked_ppds = r.is_ok();
        self.ppds = Some(r.map_err(|e| e.text()));
        if self.step == Step::Driver {
            self.go(Step::Driver, s);
        }
    }

    pub fn file_in(&mut self, path: PathBuf, s: &Snapshot) {
        self.file = Some(path);
        self.ppd = None;
        self.go(Step::Driver, s);
    }

    pub fn add_failed(&mut self, why: &str, s: &Snapshot) {
        self.adding = false;
        self.error = why.into();
        self.go(Step::Name, s);
    }

    /// Shown once the page is fitted again.
    pub fn say(&mut self, why: String) {
        self.error = why;
        self.page.form.set_text(ERROR, &self.error);
        self.error_moved = true;
    }

    /// Scrolls the body to the Name page's error from cupsd while it shows one.
    pub fn show_error(&mut self) -> bool {
        let form = &self.page.form;
        let shown = self.step == Step::Name && !self.error.is_empty();
        let Some(r) = form.item(ERROR).filter(|_| shown).map(|it| form.flowed(it)) else {
            return false;
        };
        let r = form.units().rect(r);
        self.page.fit.show(&mut self.page.form, r)
    }

    /// The found list shows its highlight only while its radio is the active choice.
    fn set_typed(&mut self, typed: bool) {
        self.typed = typed;
        self.page.form.set_check(FOUND, !typed);
        self.page.form.set_check(TYPED, typed);
        let row = self.picked_row();
        if let Some(Control::ListBox { list, .. }) =
            self.page.form.item_mut(DEVICES).map(|i| &mut i.control)
        {
            list.selected = row;
        }
    }

    fn read(&mut self, id: &str) -> Outcome {
        let f = &self.page.form;
        match id {
            FOUND => {
                if self.device.is_none() && !self.pick_left {
                    self.device = self.devices.first().cloned();
                }
                self.set_typed(false);
            }
            TYPED => self.set_typed(true),
            DEVICES => {
                let row = list_selected(f, DEVICES);
                self.device = row.and_then(|i| self.devices.get(i)).cloned();
                self.set_typed(false);
            }
            ADDRESS => {
                self.address = f.edit_text(ADDRESS).to_string();
                let typed = !self.address.trim().is_empty() || self.typed;
                self.set_typed(typed);
            }
            SEARCH => {
                self.search = f.edit_text(SEARCH).to_string();
                self.filter();
                let rows = self.driver_list();
                if let Some(Control::ListBox { list, .. }) =
                    self.page.form.item_mut(DRIVERS).map(|i| &mut i.control)
                {
                    *list = rows;
                }
                let status = self.driver_status();
                self.page.form.set_text(STATUS, &status);
            }
            DRIVERS => {
                let at = list_selected(f, DRIVERS);
                if let (Some(Ok(p)), Some(i)) = (&self.ppds, at.and_then(|i| self.shown.get(i))) {
                    self.ppd = Some(p[*i].name.clone());
                    self.file = None;
                    self.page.form.set_text(STATUS, "");
                }
            }
            NAME => self.name = f.edit_text(NAME).to_string(),
            LOCATION => self.location = f.edit_text(LOCATION).to_string(),
            DEFAULT => self.make_default = f.checked(DEFAULT).unwrap_or(false),
            TEST => self.test_page = f.checked(TEST).unwrap_or(false),
            _ => {}
        }
        self.sync_next();
        Outcome::Redraw
    }

    fn finish(&mut self, s: &Snapshot) -> Outcome {
        let Some(uri) = self.uri() else {
            return Outcome::None;
        };
        let name = match check_name("", &self.name, s) {
            Ok(Some(n)) => n,
            Ok(None) => return Outcome::None,
            Err(why) => {
                self.say(why);
                return Outcome::Redraw;
            }
        };
        self.adding = true;
        self.say(tr!("wizard-adding"));
        self.sync_next();
        let info = match self.chosen_device() {
            Some(d) if !d.info.is_empty() => d.info.clone(),
            Some(d) => d.make_model.clone(),
            None => String::new(),
        };
        Outcome::Add {
            wizard: self.id,
            printer: NewPrinter {
                name,
                device_uri: uri,
                driver: self.driver(),
                info,
                location: self.location.trim().to_string(),
            },
            default: self.make_default,
            test_page: self.test_page,
        }
    }

    pub fn event(&mut self, ev: form::Event, s: &Snapshot) -> Outcome {
        if self.adding && !matches!(ev, form::Event::Redraw) {
            return Outcome::None;
        }
        match self.page.event(ev) {
            wizard::Event::None => Outcome::None,
            wizard::Event::Redraw => Outcome::Redraw,
            wizard::Event::Cancel => Outcome::Close,
            wizard::Event::Back => {
                let to = match self.step {
                    Step::Name if self.needs_driver() => Step::Driver,
                    _ => Step::Choose,
                };
                self.error.clear();
                if to == Step::Choose {
                    self.follow_pick();
                }
                self.go(to, s);
                Outcome::Redraw
            }
            wizard::Event::Next | wizard::Event::Finish if !self.can_next() => Outcome::None,
            wizard::Event::Next => match self.step {
                Step::Choose if self.needs_driver() => {
                    let ask = !std::mem::replace(&mut self.asked_ppds, true);
                    if ask {
                        self.ppds = None;
                    }
                    self.go(Step::Driver, s);
                    if ask {
                        Outcome::Drivers
                    } else {
                        Outcome::Redraw
                    }
                }
                Step::Choose | Step::Driver => {
                    self.go(Step::Name, s);
                    Outcome::Redraw
                }
                Step::Name | Step::Denied => Outcome::None,
            },
            wizard::Event::Finish => self.finish(s),
            wizard::Event::Page(form::Event::Pressed(AGAIN)) => {
                self.local = None;
                self.show_found();
                Outcome::Search { prompt: true }
            }
            wizard::Event::Page(form::Event::Pressed(DISK)) => Outcome::HaveDisk,
            wizard::Event::Page(form::Event::Changed(id)) => self.read(id),
            wizard::Event::Page(_) => Outcome::Redraw,
        }
    }

    pub fn draw(&self, c: &mut Canvas, p: &Paint, text: &reprisekit::text::TextRenderer, px: u32) {
        wizard::draw(c, text, p, &self.page, true, px);
    }

    pub fn access(&self, tree: &mut Tree, text: &reprisekit::text::TextRenderer, px: u32) {
        if let Some(f) = self.page.access(tree, ROOT, text, px) {
            tree.set_focus(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::textedit::TextEdit;

    #[test]
    fn a_cupsd_error_on_a_name_page_cut_short_scrolls_into_view() {
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::Theme;
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.add_failed("The printer refused the queue.", &s);
        let forms = Theme::default().with_form_text(200);
        let u = forms.text;
        w.page.form.drawn_with(&Paint {
            s: 1,
            ..forms.paint()
        });
        let text = TextRenderer::load(&forms.fonts);
        let client = (u.len(wizard::CLIENT.0), 464);
        w.page
            .fit
            .fit(&mut w.page.form, client, &text, forms.fonts.size_px);
        let shown = |w: &AddWizard| {
            let r = u.rect(w.page.form.item(ERROR).unwrap().rect);
            w.page.fit.clip(&w.page.form).intersect(&r) == r
        };
        assert!(!shown(&w), "the fit shows the name field first");
        assert!(w.show_error());
        assert!(shown(&w));
    }

    fn type_into(w: &mut AddWizard, id: &'static str, s: &str, snap: &Snapshot) -> Outcome {
        if let Some(Control::Edit { edit, .. }) = w.page.form.item_mut(id).map(|i| &mut i.control) {
            *edit = TextEdit::new(s, false);
        }
        w.event(form::Event::Changed(id), snap)
    }
    use crate::cups::Printer;

    fn snap() -> Snapshot {
        Snapshot {
            running: true,
            printers: vec![Printer {
                name: "Office_Jet".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn found() -> Vec<Device> {
        vec![
            Device {
                uri: "dnssd://Office%20Jet._ipp._tcp.local/?uuid=1".into(),
                info: "Office Jet".into(),
                make_model: "HP OfficeJet 5200".into(),
                class: "network".into(),
                device_id: String::new(),
                ..Default::default()
            },
            Device {
                uri: "usb://Brother/HL-1110?serial=9".into(),
                info: "Brother HL-1110".into(),
                make_model: "Generic HL-1110 series".into(),
                class: "direct".into(),
                device_id: "MFG:Brother;MDL:HL-1110 series;".into(),
                ..Default::default()
            },
        ]
    }

    fn ppds() -> Vec<Ppd> {
        vec![
            Ppd {
                name: "drv:///brlaser.drv/br1110.ppd".into(),
                make: "Brother".into(),
                make_model: "Brother HL-1110 series, using brlaser".into(),
            },
            Ppd {
                name: "lsb/usr/hp/hp-laserjet.ppd".into(),
                make: "HP".into(),
                make_model: "HP LaserJet".into(),
            },
        ]
    }

    fn pick_device(w: &mut AddWizard, i: usize, s: &Snapshot) {
        if let Some(Control::ListBox { list, .. }) =
            w.page.form.item_mut(DEVICES).map(|it| &mut it.control)
        {
            list.selected = Some(i);
        }
        w.event(form::Event::Changed(DEVICES), s);
    }

    #[test]
    fn every_page_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let s = snap();
            let mut pages = Vec::new();
            let mut w = AddWizard::new(&s, None);
            pages.push(("searching".to_string(), w.page.form.clone()));
            w.devices_in(Err(cups::Error::NotRunning));
            pages.push(("no search".into(), w.page.form.clone()));
            w.devices_in(Ok(found()));
            w.network_in(None);
            pages.push(("found".into(), w.page.form.clone()));
            pick_device(&mut w, 1, &s);
            w.event(form::Event::Pressed(wizard::NEXT), &s);
            pages.push(("reading drivers".into(), w.page.form.clone()));
            w.ppds_in(Ok(ppds()), &s);
            pages.push(("drivers".into(), w.page.form.clone()));
            let mut w = AddWizard::new(&s, None);
            w.devices_in(Err(cups::Error::Denied));
            w.network_in(Some(vec![network("Lab"), network("Office")]));
            pages.push(("found on the network".into(), w.page.form.clone()));
            let mut w = AddWizard::new(&s, None);
            w.shield_admin(true);
            w.devices_in(Ok(found()));
            w.network_in(None);
            pages.push(("found, shielded".into(), w.page.form.clone()));
            w.event(form::Event::Pressed(wizard::NEXT), &s);
            pages.push(("name".into(), w.page.form.clone()));
            w.add_failed(&cups::Error::NeedsHelper.text(), &s);
            pages.push(("name error".into(), w.page.form.clone()));
            let mut w = AddWizard::new(&s, None);
            w.devices_in(Err(cups::Error::NeedsHelper));
            pages.push(("denied".into(), w.page.form.clone()));
            pages
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn every_control_on_every_page_has_a_name() {
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::Theme;
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let mut unnamed = Vec::new();
        let mut check = |page: &str, w: &AddWizard| {
            w.page.form.drawn_with(&theme.paint());
            let mut tree = Tree::window("Add Printer", wizard::CLIENT);
            w.access(&mut tree, &text, theme.fonts.size_px);
            unnamed.extend(tree.unnamed().into_iter().map(|n| format!("{page}: {n}")));
        };
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        check("searching", &w);
        w.devices_in(Ok(found()));
        w.network_in(Some(vec![network("Lab")]));
        check("found", &w);
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        pick_device(&mut w, 1, &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.step, Step::Driver, "the USB printer needs a driver");
        check("reading drivers", &w);
        w.ppds_in(Ok(ppds()), &s);
        check("drivers", &w);
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        w.network_in(None);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        w.add_failed(&cups::Error::NeedsHelper.text(), &s);
        check("name error", &w);
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Err(cups::Error::NeedsHelper));
        check("denied", &w);
        assert_eq!(unnamed, Vec::<String>::new());
    }

    #[test]
    fn finish_and_search_again_wear_the_shield_when_adding_asks_for_an_administrator() {
        let s = snap();
        let shielded = |w: &AddWizard| w.page.form.item(wizard::NEXT).expect("Next").shield;
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        assert!(!w.page.form.item(AGAIN).expect("Search Again").shield);
        w.shield_admin(true);
        assert!(w.page.form.item(AGAIN).expect("Search Again").shield);
        assert!(!shielded(&w), "Next on the first page");
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.step, Step::Name);
        assert!(shielded(&w), "Finish");
        w.shield_admin(false);
        assert!(!shielded(&w), "Finish without a prompt");
    }

    #[test]
    fn a_driverless_printer_skips_the_driver_page() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        assert_eq!(w.step, Step::Choose);
        w.devices_in(Ok(found()));
        assert_eq!(w.picked_row(), Some(0), "the first found printer is picked");
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &s),
            Outcome::Redraw
        );
        assert_eq!(w.step, Step::Name);
        assert_eq!(w.name, "Office_Jet_2");
        match w.event(form::Event::Pressed(wizard::NEXT), &s) {
            Outcome::Add {
                printer,
                default,
                test_page,
                ..
            } => {
                assert_eq!(printer.driver, Driver::Everywhere);
                assert_eq!(printer.device_uri, found()[0].uri);
                assert_eq!(printer.info, "Office Jet");
                assert!(!default, "there is a printer already");
                assert!(!test_page);
            }
            other => panic!("{other:?}"),
        }
        assert!(w.adding);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::BACK), &s),
            Outcome::None
        );
        w.add_failed("Bad driver.", &s);
        assert!(!w.adding);
        assert_eq!(w.error, "Bad driver.");
    }

    #[test]
    fn a_usb_printer_picks_a_driver_from_the_search() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        pick_device(&mut w, 1, &s);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &s),
            Outcome::Drivers,
            "the first visit reads the drivers"
        );
        assert_eq!(w.step, Step::Driver);
        assert_eq!(w.search, "Brother", "the search starts on the make");
        w.ppds_in(Err(cups::Error::NoAnswer("No answer.".into())), &s);
        w.event(form::Event::Pressed(wizard::BACK), &s);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &s),
            Outcome::Drivers,
            "a list that did not come is asked for again"
        );
        w.ppds_in(Ok(ppds()), &s);
        assert_eq!(w.shown, [0]);
        assert_eq!(
            w.ppd.as_deref(),
            Some("drv:///brlaser.drv/br1110.ppd"),
            "the found printer's driver is picked"
        );
        assert!(w.can_next());
        if let Some(Control::ListBox { list, .. }) =
            w.page.form.item_mut(DRIVERS).map(|it| &mut it.control)
        {
            list.selected = Some(0);
        }
        w.event(form::Event::Changed(DRIVERS), &s);
        assert_eq!(w.ppd.as_deref(), Some("drv:///brlaser.drv/br1110.ppd"));
        type_into(&mut w, SEARCH, "laserjet", &s);
        assert_eq!(w.shown, [1]);
        if let Some(Control::ListBox { list, .. }) =
            w.page.form.item_mut(DRIVERS).map(|it| &mut it.control)
        {
            list.selected = Some(0);
        }
        w.event(form::Event::Changed(DRIVERS), &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.step, Step::Name);
        assert_eq!(w.driver(), Driver::Ppd("lsb/usr/hp/hp-laserjet.ppd".into()));
        w.event(form::Event::Pressed(wizard::BACK), &s);
        assert_eq!(w.step, Step::Driver);
        assert_eq!(w.event(form::Event::Pressed(DISK), &s), Outcome::HaveDisk);
        w.file_in("/tmp/x.ppd".into(), &s);
        assert_eq!(w.driver(), Driver::File("/tmp/x.ppd".into()));
    }

    #[test]
    fn a_typed_address_is_a_uri_and_names_the_printer_but_never_by_its_login() {
        for (typed, uri, name) in [
            ("10.0.0.7", "ipp://10.0.0.7/ipp/print", "10.0.0.7"),
            ("fd00::12", "ipp://[fd00::12]/ipp/print", "fd00_12"),
            ("fd00::12/ipp/lab", "ipp://[fd00::12]/ipp/lab", "fd00_12"),
            ("10.0.0.7/ipp/print", "ipp://10.0.0.7/ipp/print", "10.0.0.7"),
            (" socket://lab:9100 ", "socket://lab:9100", "lab"),
            ("hp:/net/X?ip=10.0.0.5", "hp:/net/X?ip=10.0.0.5", "X"),
            ("parallel:/dev/lp0", "parallel:/dev/lp0", "lp0"),
            (
                "smb://alice:secret@server/office%20jet",
                "smb://alice:secret@server/office%20jet",
                "office_jet",
            ),
            ("ipp://alice@server/", "ipp://alice@server/", "server"),
        ] {
            assert_eq!(cups::address_uri(typed).as_deref(), Some(uri));
            assert_eq!(suggest_name(&address_name(uri)), name, "{typed}");
        }
        assert_eq!(cups::address_uri(""), None);
        assert_eq!(cups::address_uri("a b"), None);
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(Vec::new()));
        type_into(&mut w, ADDRESS, "printer.lan", &s);
        assert!(w.typed);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.step, Step::Name);
        assert_eq!(w.name, "printer.lan");
        type_into(&mut w, NAME, "a/b", &s);
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &s),
            Outcome::Redraw
        );
        assert!(!w.adding);
        assert!(w.error.contains("cannot contain"));
    }

    #[test]
    fn the_address_radio_clears_the_found_highlight() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        pick_device(&mut w, 1, &s);
        type_into(&mut w, ADDRESS, "10.0.0.7", &s);
        w.event(form::Event::Changed(TYPED), &s);
        assert!(w.typed);
        assert_eq!(list_selected(&w.page.form, DEVICES), None);
        assert_eq!(w.page.form.checked(FOUND), Some(false));
        assert_eq!(w.uri().as_deref(), Some("ipp://10.0.0.7/ipp/print"));

        w.event(form::Event::Changed(FOUND), &s);
        assert!(!w.typed);
        assert_eq!(list_selected(&w.page.form, DEVICES), Some(1));
        assert_eq!(w.uri(), Some(found()[1].uri.clone()));

        w.event(form::Event::Changed(TYPED), &s);
        pick_device(&mut w, 0, &s);
        assert!(!w.typed);
        assert_eq!(w.page.form.checked(FOUND), Some(true));
        assert_eq!(w.page.form.checked(TYPED), Some(false));
        assert_eq!(list_selected(&w.page.form, DEVICES), Some(0));
        assert_eq!(w.uri(), Some(found()[0].uri.clone()));
    }

    #[test]
    fn the_suggested_name_follows_the_pick_and_a_typed_name_stays_with_it() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.name, "Office_Jet_2");

        w.event(form::Event::Pressed(wizard::BACK), &s);
        type_into(&mut w, ADDRESS, "printer.lan", &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.step, Step::Name);
        assert_eq!(w.name, "printer.lan", "another pick gets its own name");

        type_into(&mut w, NAME, "Hall", &s);
        w.event(form::Event::Pressed(wizard::BACK), &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(
            w.name, "Hall",
            "a typed name stays while the pick is the same"
        );
        assert_eq!(w.page.form.edit_text(NAME), "Hall");

        w.event(form::Event::Pressed(wizard::BACK), &s);
        type_into(&mut w, ADDRESS, "attic.lan", &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.name, "attic.lan", "a new address replaces the typed name");
    }

    #[test]
    fn the_driver_naming_the_found_printer_is_picked_else_the_first() {
        let ppd = |name: &str, make_model: &str| Ppd {
            name: name.into(),
            make: "Generic".into(),
            make_model: make_model.into(),
        };
        let ppds = [
            ppd(
                "drv:///sample.drv/generic.ppd",
                "Generic PostScript Printer",
            ),
            ppd(
                "drv:///sample.drv/generpcl.ppd",
                "Generic PCL Laser Printer",
            ),
            ppd(
                "lsb/usr/cups-pdf/CUPS-PDF_noopt.ppd",
                "Generic CUPS-PDF Printer (no options)",
            ),
            ppd(
                "lsb/usr/cups-pdf/CUPS-PDF_opt.ppd",
                "Generic CUPS-PDF Printer (w/ options)",
            ),
        ];
        let pdf = Device {
            uri: "cups-pdf:/".into(),
            info: "CUPS-PDF".into(),
            make_model: "Generic CUPS-PDF Printer".into(),
            class: "file".into(),
            device_id: "MFG:Generic;MDL:CUPS-PDF Printer;DES:Generic CUPS-PDF Printer;".into(),
            ..Default::default()
        };
        assert_eq!(best_driver(&pdf, &ppds, &[0, 1, 2, 3]), Some(2));
        assert_eq!(
            best_driver(&pdf, &ppds, &[1, 3]),
            Some(3),
            "an index into the drivers"
        );
        let other = Device {
            make_model: "Acme Jet 9".into(),
            device_id: String::new(),
            ..pdf
        };
        assert_eq!(
            best_driver(&other, &ppds, &[1, 0]),
            Some(1),
            "no word in common: the first row"
        );
        assert_eq!(best_driver(&other, &ppds, &[]), None);

        let brother = Device {
            uri: "usb://Brother/HL-L2350DW%20series?serial=7".into(),
            info: "Brother HL-L2350DW series".into(),
            make_model: "Brother HL-L2350DW series".into(),
            class: "direct".into(),
            device_id: "MFG:Brother;MDL:HL-L2350DW series;".into(),
            ..Default::default()
        };
        let ppds = [
            ppd(
                "drv:///brlaser.drv/brl2300d.ppd",
                "Brother HL-L2300D series, using brlaser v6",
            ),
            ppd(
                "gutenprint.5.3://brother-hl-l2350dw/expert",
                "Brother HL-L2350DW - CUPS+Gutenprint v5.3.4",
            ),
        ];
        assert_eq!(
            best_driver(&brother, &ppds, &[0, 1]),
            Some(1),
            "the model outweighs the filler"
        );
        let ppds = [
            ppd("a.ppd", "Brother HL-L2350DW, using brlaser"),
            ppd("b.ppd", "Brother HL-L2350DW series, using brlaser"),
        ];
        assert_eq!(
            best_driver(&brother, &ppds, &[0, 1]),
            Some(1),
            "a tie goes to the whole MDL"
        );
    }

    #[test]
    fn the_driver_search_follows_the_pick_and_a_typed_search_stays_with_it() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        let mut devices = found();
        devices.push(Device {
            uri: "usb://Epson/L3150?serial=4".into(),
            info: "Epson L3150".into(),
            make_model: "Epson L3150 Series".into(),
            class: "direct".into(),
            device_id: "MFG:EPSON;MDL:L3150 Series;".into(),
            ..Default::default()
        });
        w.devices_in(Ok(devices));
        pick_device(&mut w, 1, &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        w.ppds_in(Ok(ppds()), &s);
        assert_eq!(w.search, "Brother");

        w.event(form::Event::Pressed(wizard::BACK), &s);
        pick_device(&mut w, 2, &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.search, "EPSON", "another pick searches its own maker");

        type_into(&mut w, SEARCH, "laserjet", &s);
        w.event(form::Event::Pressed(wizard::BACK), &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(
            w.search, "laserjet",
            "a typed search stays while the pick is the same"
        );
        assert_eq!(w.page.form.edit_text(SEARCH), "laserjet");

        w.event(form::Event::Pressed(wizard::BACK), &s);
        pick_device(&mut w, 1, &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.search, "Brother", "a new pick replaces the typed search");
    }

    #[test]
    fn a_driver_is_dropped_when_the_pick_changes_or_the_search_hides_it() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        pick_device(&mut w, 1, &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        w.ppds_in(Ok(ppds()), &s);
        if let Some(Control::ListBox { list, .. }) =
            w.page.form.item_mut(DRIVERS).map(|it| &mut it.control)
        {
            list.selected = Some(0);
        }
        w.event(form::Event::Changed(DRIVERS), &s);
        assert_eq!(w.ppd.as_deref(), Some("drv:///brlaser.drv/br1110.ppd"));

        type_into(&mut w, SEARCH, "laserjet", &s);
        assert_eq!(w.ppd, None, "a driver the search hides is not picked");
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &s),
            Outcome::None
        );

        type_into(&mut w, SEARCH, "brother", &s);
        w.event(form::Event::Pressed(wizard::BACK), &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(
            w.ppd.as_deref(),
            Some("drv:///brlaser.drv/br1110.ppd"),
            "the page opens on the found printer's driver again"
        );
        w.file_in("/tmp/brother.ppd".into(), &s);
        w.event(form::Event::Pressed(wizard::BACK), &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(
            w.driver(),
            Driver::File("/tmp/brother.ppd".into()),
            "the driver stays while the pick is the same"
        );

        w.event(form::Event::Pressed(wizard::BACK), &s);
        type_into(&mut w, ADDRESS, "socket://10.0.0.7:9100", &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        assert_eq!(w.step, Step::Driver);
        assert_eq!(
            (w.ppd.as_ref(), w.file.as_ref()),
            (None, None),
            "another pick starts with no driver"
        );
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &s),
            Outcome::None
        );
    }

    fn network(name: &str) -> Device {
        crate::avahi::device(&crate::avahi::announced(name, "_ipp._tcp", &[], 0))
            .expect("a network printer")
    }

    fn status(w: &AddWizard) -> String {
        match w.page.form.item(STATUS).map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn outside_the_admin_group_a_network_printer_is_added_with_no_prompt_before_finish() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        assert_eq!(status(&w), "Searching for printers...");
        assert_eq!(w.devices_in(Err(cups::Error::Denied)), Outcome::Redraw);
        assert_eq!(status(&w), "Searching for printers...");
        assert_eq!(w.network_in(Some(vec![network("Lab")])), Outcome::Redraw);
        assert_eq!(status(&w), "1 printer was found on the network.");
        assert_eq!(w.picked_row(), Some(0));
        assert_eq!(
            w.event(form::Event::Pressed(wizard::NEXT), &s),
            Outcome::Redraw
        );
        assert_eq!(w.step, Step::Name);
        match w.event(form::Event::Pressed(wizard::NEXT), &s) {
            Outcome::Add { printer, .. } => {
                assert_eq!(printer.device_uri, "dnssd://Lab._ipp._tcp.local/");
                assert_eq!(printer.driver, Driver::Everywhere);
                assert_eq!(printer.info, "Lab");
            }
            other => panic!("{other:?}"),
        }

        let mut w = AddWizard::new(&s, None);
        assert_eq!(w.network_in(Some(Vec::new())), Outcome::Redraw);
        assert_eq!(w.devices_in(Err(cups::Error::Denied)), Outcome::Redraw);
        assert_eq!(status(&w), "No printers were found on the network.");
    }

    #[test]
    fn an_account_that_cannot_add_printers_is_told_before_the_first_page_is_filled_in() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.network_in(Some(vec![network("Lab")]));
        assert_eq!(w.devices_in(Err(cups::Error::NeedsHelper)), Outcome::Redraw);
        assert_eq!(w.step, Step::Denied);
        match w.page.form.item(ERROR).map(|i| &i.control) {
            Some(Control::Lines(l)) => assert_eq!(l, &[cups::Error::NeedsHelper.text()]),
            other => panic!("{other:?}"),
        }
        let enabled = |w: &AddWizard, id| {
            matches!(
                w.page.form.item(id).map(|i| &i.control),
                Some(Control::Button { enabled: true, .. })
            )
        };
        assert!(!enabled(&w, wizard::NEXT) && !enabled(&w, wizard::BACK));
        assert!(enabled(&w, wizard::CANCEL));
        assert_eq!(w.page.form.focus(), w.page.form.index_of(wizard::CANCEL));
        let enter = w.page.form.key(form::Key::Enter);
        assert_eq!(w.event(enter, &s), Outcome::Close, "Enter presses Cancel");
    }

    #[test]
    fn without_avahi_a_shielded_wizard_asks_for_the_password_only_from_search_again() {
        let s = snap();
        for devices_first in [true, false] {
            let mut w = AddWizard::new(&s, None);
            w.shield_admin(true);
            let outcomes = if devices_first {
                [w.devices_in(Err(cups::Error::Denied)), w.network_in(None)]
            } else {
                [w.network_in(None), w.devices_in(Err(cups::Error::Denied))]
            };
            assert_eq!(
                outcomes,
                [Outcome::Redraw, Outcome::Redraw],
                "no search on open"
            );
            assert_eq!(status(&w), "Press Search Again to look for printers.");
            assert!(w.page.form.item(AGAIN).expect("Search Again").shield);
            assert_eq!(
                w.event(form::Event::Pressed(AGAIN), &s),
                Outcome::Search { prompt: true }
            );
        }
    }

    #[test]
    fn without_avahi_a_refused_search_asks_with_the_prompt_at_once() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        assert_eq!(w.devices_in(Err(cups::Error::Denied)), Outcome::Redraw);
        assert_eq!(w.network_in(None), Outcome::Search { prompt: true });
        assert_eq!(status(&w), "Searching for printers...");
        assert_eq!(w.devices_in(Ok(found())), Outcome::Redraw);
        assert_eq!(status(&w), "2 printers were found.");

        let mut w = AddWizard::new(&s, None);
        assert_eq!(w.network_in(None), Outcome::Redraw);
        assert_eq!(
            w.devices_in(Err(cups::Error::Denied)),
            Outcome::Search { prompt: true }
        );

        let mut w = AddWizard::new(&s, None);
        assert_eq!(w.network_in(None), Outcome::Redraw);
        assert_eq!(
            w.devices_in(Ok(found())),
            Outcome::Redraw,
            "an admin needs no prompt"
        );

        let mut w = AddWizard::new(&s, None);
        w.network_in(None);
        w.devices_in(Err(cups::Error::Denied));
        assert_eq!(
            w.devices_in(Err(cups::Error::Dismissed)),
            Outcome::Redraw,
            "a dismissed prompt is not asked again"
        );
        assert_eq!(
            w.event(form::Event::Pressed(AGAIN), &s),
            Outcome::Search { prompt: true }
        );
    }

    #[test]
    fn search_again_asks_with_the_prompt_and_a_dismissed_prompt_keeps_the_network_list() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.network_in(Some(vec![network("Lab")]));
        w.devices_in(Err(cups::Error::Denied));
        assert_eq!(
            w.event(form::Event::Pressed(AGAIN), &s),
            Outcome::Search { prompt: true }
        );
        assert_eq!(status(&w), "Searching for printers...");
        assert_eq!(
            w.devices.len(),
            1,
            "the network list stays while cupsd searches"
        );
        assert_eq!(w.devices_in(Err(cups::Error::Dismissed)), Outcome::Redraw);
        assert_eq!(status(&w), "1 printer was found on the network.");

        w.event(form::Event::Pressed(AGAIN), &s);
        w.devices_in(Ok(found()));
        let uris: Vec<&str> = w.devices.iter().map(|d| d.uri.as_str()).collect();
        assert_eq!(
            uris,
            [
                "dnssd://Lab._ipp._tcp.local/",
                found()[0].uri.as_str(),
                found()[1].uri.as_str()
            ]
        );
        assert_eq!(status(&w), "3 printers were found.");
    }

    #[test]
    fn the_pick_follows_its_printer_as_the_network_list_changes() {
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        w.network_in(Some(vec![network("Office Jet")]));
        assert_eq!(
            w.devices.len(),
            2,
            "cupsd's own entry for a network printer stays"
        );
        pick_device(&mut w, 1, &s);
        w.network_in(Some(vec![network("Attic"), network("Office Jet")]));
        assert_eq!(w.devices[0].info, "Attic");
        assert_eq!(w.picked_row(), Some(2));
        assert_eq!(list_selected(&w.page.form, DEVICES), Some(2));
        assert_eq!(w.uri(), Some(found()[1].uri.clone()));

        pick_device(&mut w, 0, &s);
        w.network_in(Some(Vec::new()));
        assert_eq!(w.device, None, "a printer that went is not picked");
        assert!(!w.can_next());

        let mut w = AddWizard::new(&s, None);
        w.network_in(Some(vec![network("Attic"), network("Lab")]));
        pick_device(&mut w, 1, &s);
        let lab = Device {
            uri: "ipps://Lab._ipps._tcp.local/".into(),
            info: "Example Laser (driverless)".into(),
            class: "network".into(),
            ..Default::default()
        };
        w.devices_in(Ok(vec![lab.clone()]));
        assert_eq!(w.devices.len(), 2);
        assert_eq!(
            w.uri(),
            Some(lab.uri),
            "the pick moves to cupsd's entry for the same printer"
        );
    }

    #[test]
    fn the_printer_picked_is_the_one_added_when_it_leaves_the_network_meanwhile() {
        let s = snap();
        let raw = crate::avahi::device(&crate::avahi::announced(
            "Lab",
            "_pdl-datastream._tcp",
            &[],
            0,
        ))
        .expect("a network printer");
        for (lab, driver) in [
            (network("Lab"), Driver::Everywhere),
            (raw, Driver::Ppd(ppds()[1].name.clone())),
        ] {
            let mut w = AddWizard::new(&s, None);
            w.network_in(Some(vec![network("Attic"), lab.clone()]));
            let row = w.devices.iter().position(|d| d.uri == lab.uri).unwrap();
            pick_device(&mut w, row, &s);
            w.event(form::Event::Pressed(wizard::NEXT), &s);
            if w.step == Step::Driver {
                w.ppds_in(Ok(ppds()), &s);
                w.ppd = Some(ppds()[1].name.clone());
                w.event(form::Event::Pressed(wizard::NEXT), &s);
            }
            assert_eq!(w.step, Step::Name);
            for left in [
                vec![network("Attic")],
                vec![network("Attic"), network("Hall")],
            ] {
                w.network_in(Some(left));
            }

            match w.event(form::Event::Pressed(wizard::NEXT), &s) {
                Outcome::Add { printer, .. } => {
                    assert_eq!((printer.device_uri, printer.driver), (lab.uri, driver));
                }
                other => panic!("{other:?}"),
            }

            w.add_failed("Refused.", &s);
            while w.step != Step::Choose {
                w.event(form::Event::Pressed(wizard::BACK), &s);
            }
            assert_eq!(w.uri(), None, "the first page lists what there is");
        }
    }

    #[test]
    fn a_pick_never_moves_from_an_encrypted_address_to_an_unencrypted_one() {
        let s = snap();
        let lab = |kind: &str| {
            crate::avahi::device(&crate::avahi::announced("Lab", kind, &[], 0))
                .expect("a network printer")
        };
        let mut w = AddWizard::new(&s, None);
        w.network_in(Some(vec![lab("_ipps._tcp"), lab("_ipp._tcp")]));
        pick_device(&mut w, 0, &s);
        w.network_in(Some(vec![lab("_ipp._tcp")]));
        assert_eq!(w.devices.len(), 1);
        assert_eq!(w.uri(), None, "the plain address waits to be picked");
        w.network_in(Some(vec![lab("_ipp._tcp"), network("Hall")]));
        w.event(form::Event::Changed(FOUND), &s);
        assert_eq!(w.uri(), None, "still, as the list goes on changing");
        let plain = lab("_ipp._tcp").uri;
        let row = w.devices.iter().position(|d| d.uri == plain).unwrap();
        pick_device(&mut w, row, &s);
        w.network_in(Some(vec![lab("_ipps._tcp"), lab("_ipp._tcp")]));
        assert_eq!(w.uri(), Some(lab("_ipps._tcp").uri));
    }

    #[test]
    fn names_come_from_what_the_printer_calls_itself() {
        assert_eq!(
            suggest_name("HP LaserJet 400 (M401)"),
            "HP_LaserJet_400_M401"
        );
        assert_eq!(suggest_name("  "), "Printer");
        let s = snap();
        assert_eq!(free_name("office_jet", &s), "office_jet_2");
        assert_eq!(free_name("Laser", &s), "Laser");
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_wizard() {
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let paint = Paint {
            s: 1,
            ..theme.paint()
        };
        let s = snap();
        let mut w = AddWizard::new(&s, None);
        w.devices_in(Ok(found()));
        w.network_in(Some(Vec::new()));
        pick_device(&mut w, 1, &s);
        let mut shots = Vec::new();
        let mut shot = |w: &AddWizard| {
            let (cw, ch) = wizard::CLIENT;
            let mut c = Canvas::new(cw as u32, ch as u32);
            w.draw(&mut c, &paint, &text, theme.fonts.size_px);
            shots.push(c);
        };
        shot(&w);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        w.ppds_in(Ok(ppds()), &s);
        shot(&w);
        w.file_in("/tmp/brother.ppd".into(), &s);
        w.event(form::Event::Pressed(wizard::NEXT), &s);
        shot(&w);
        for (i, c) in shots.iter().enumerate() {
            reprisekit::raster::write_preview(c, &format!("printers-wizard-{i}.png"));
        }
    }
}
