//! A paired device's Properties sheet. Apply renames the device and sets
//! whether it is trusted.

use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::TextEdit;
use reprisekit::tr;

use crate::bz::{self, Device};

pub const CLIENT: (i32, i32) = (361, 419);

const ICON: &str = "icon";
pub(crate) const NAME: &str = "name";
const TYPE: &str = "type";
const ADDRESS: &str = "address";
const STATUS: &str = "status";
const BATTERY_LABEL: &str = "battery_label";
const BATTERY: &str = "battery";
pub(crate) const AUTO: &str = "auto";
const CONNECT: &str = "connect";

const LABEL_X: i32 = 18;
const VALUE_X: i32 = 110;
const VALUE_W: i32 = 230;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Settings {
    alias: String,
    trusted: bool,
}

/// What Apply changes; None for what stayed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub alias: Option<String>,
    pub trusted: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Close,
    Toggle,
    Apply(Change),
    ApplyAndClose(Change),
}

pub struct PropsSheet {
    pub path: String,
    pub sheet: PropSheet,
    /// The device as BlueZ last reported it; the title follows it.
    device: Settings,
    /// Values sent from the sheet. Until BlueZ answers them and a snapshot read after the answer
    /// follows, a field holding its sent value is unedited and no snapshot rewrites it.
    sent: Change,
    pending: Settings,
    /// The `answer` of the last change BlueZ answered for this device: a snapshot read before
    /// it keeps `sent`.
    answered: u64,
    /// A change sent from the sheet waits on BlueZ: Apply and OK stay greyed.
    busy: bool,
    /// OK, Cancel or the close box came while a change waited: the sheet closes once BlueZ
    /// answers every change, and stays if one fails.
    pub leaving: bool,
}

pub(crate) fn set_edit(form: &mut Form, id: &str, s: &str) {
    if let Some(Control::Edit { edit, .. }) = form.item_mut(id).map(|i| &mut i.control) {
        *edit = TextEdit::new(s, false);
    }
}

fn page(icon: Canvas) -> Form {
    Form::new(vec![
        Item::picture(ICON, Rect::new(18, 44, 32, 32), Some(icon)),
        Item::edit(NAME, Rect::new(70, 50, 272, 21), "", true).named(tr!("props-name")),
        Item::new("sep1", Rect::new(18, 90, 324, 2), Control::Separator),
        Item::label_at("type_label", LABEL_X, 102, 90, &tr!("props-type")),
        Item::label_at(TYPE, VALUE_X, 102, VALUE_W, ""),
        Item::label_at("address_label", LABEL_X, 124, 90, &tr!("props-address")),
        Item::label_at(ADDRESS, VALUE_X, 124, VALUE_W, ""),
        Item::label_at("status_label", LABEL_X, 146, 90, &tr!("props-status")),
        Item::label_at(STATUS, VALUE_X, 146, VALUE_W, ""),
        Item::label_at(BATTERY_LABEL, LABEL_X, 168, 90, &tr!("props-battery")),
        Item::label_at(BATTERY, VALUE_X, 168, VALUE_W, ""),
        Item::new("sep2", Rect::new(18, 194, 324, 2), Control::Separator),
        Item::check(AUTO, 18, 208, &tr!("pair-trust")),
        Item::button_at(CONNECT, 18, 236, 88, &tr!("devices-connect"), true),
    ])
}

impl PropsSheet {
    pub fn new(d: &Device, icon: Canvas) -> PropsSheet {
        let s = Settings {
            alias: d.alias.clone(),
            trusted: d.trusted,
        };
        let mut p = PropsSheet {
            path: d.path.clone(),
            sheet: PropSheet::new(&[&tr!("props-tab-general")], vec![page(icon)], CLIENT),
            device: s.clone(),
            sent: Change::default(),
            pending: s,
            answered: 0,
            busy: false,
            leaving: false,
        };
        set_edit(&mut p.sheet.pages[0], NAME, &d.alias);
        p.refresh(d, 0);
        p
    }

    pub fn window_title(&self) -> String {
        tr!("props-title", name = self.device.alias.as_str())
    }

    /// The name an unedited field holds: the one sent, else the device's.
    fn base_alias(&self) -> &str {
        self.sent.alias.as_deref().unwrap_or(&self.device.alias)
    }

    fn base_trusted(&self) -> bool {
        self.sent.trusted.unwrap_or(self.device.trusted)
    }

    /// Whether the name field holds an unapplied edit (whitespace-only changes do not count).
    fn name_dirty(&self) -> bool {
        self.pending.alias.trim() != self.base_alias()
    }

    fn trusted_dirty(&self) -> bool {
        self.pending.trusted != self.base_trusted()
    }

    fn dirty(&self) -> bool {
        self.name_dirty() || self.trusted_dirty()
    }

    /// Takes a new device snapshot, read once BlueZ had answered `answered` commands. Each field
    /// resyncs on its own: one with an unapplied edit, or a sent value BlueZ has not answered or
    /// answered after this read began, stays. The name field is rewritten only when its name
    /// changed, so its caret and text survive other updates.
    pub fn refresh(&mut self, d: &Device, answered: u64) {
        let name_dirty = self.name_dirty();
        let trusted_dirty = self.trusted_dirty();
        let base = self.base_alias().to_string();
        self.device = Settings {
            alias: d.alias.clone(),
            trusted: d.trusted,
        };
        if !self.busy && answered >= self.answered {
            self.sent = Change::default();
        }
        if self.base_alias() != base && !name_dirty {
            self.pending.alias = self.base_alias().to_string();
            set_edit(&mut self.sheet.pages[0], NAME, &self.pending.alias);
        }
        if !trusted_dirty {
            self.pending.trusted = self.base_trusted();
        }
        let page = &mut self.sheet.pages[0];
        page.set_text(TYPE, &d.kind.name());
        page.set_text(ADDRESS, &d.address);
        page.set_text(
            STATUS,
            &bz::status_line(&Device {
                battery: None,
                ..d.clone()
            }),
        );
        match d.battery {
            Some(b) => {
                page.set_text(BATTERY_LABEL, &tr!("props-battery"));
                page.set_text(
                    BATTERY,
                    &tr!("props-battery-value", percent = b.to_string()),
                );
            }
            None => {
                page.set_text(BATTERY_LABEL, "");
                page.set_text(BATTERY, "");
            }
        }
        page.set_check(AUTO, self.pending.trusted);
        if let Some(Item {
            control: Control::Button { label, .. },
            ..
        }) = page.item_mut(CONNECT)
        {
            *label = if d.connected {
                tr!("devices-disconnect")
            } else {
                tr!("devices-connect")
            };
        }
        self.sync();
    }

    /// BlueZ answered a change for this device as its `answer`th command.
    pub fn answered(&mut self, answer: u64) {
        self.answered = answer;
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        self.sync();
    }

    /// BlueZ refused `cmd`, a change sent from the sheet: its field's value is an edit of the
    /// device's again, so Apply sends it anew.
    pub fn refused(&mut self, cmd: &bz::Cmd) {
        match cmd {
            bz::Cmd::SetAlias { .. } => self.sent.alias = None,
            bz::Cmd::SetTrusted { .. } => self.sent.trusted = None,
            _ => {}
        }
        self.sync();
    }

    fn sync(&mut self) {
        self.sheet.set_apply_enabled(self.dirty() && !self.busy);
        for page in &mut self.sheet.pages {
            page.set_enabled(propsheet::OK, !self.busy);
        }
    }

    fn change(&self) -> Change {
        Change {
            alias: self
                .name_dirty()
                .then(|| self.pending.alias.trim().to_string()),
            trusted: self.trusted_dirty().then_some(self.pending.trusted),
        }
    }

    /// The change to send, recorded as sent (name trimmed, so a trailing space is not pending forever).
    fn commit(&mut self) -> Change {
        let c = self.change();
        self.sent.alias = c.alias.clone().or(self.sent.alias.take());
        self.sent.trusted = c.trusted.or(self.sent.trusted);
        c
    }

    fn read(&mut self, id: &str) {
        let page = &self.sheet.pages[0];
        match id {
            NAME => self.pending.alias = page.edit_text(NAME).to_string(),
            AUTO => self.pending.trusted = page.checked(AUTO).unwrap_or(false),
            _ => {}
        }
        self.sync();
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        match ev {
            propsheet::Event::None
            | propsheet::Event::Link(_)
            | propsheet::Event::Search
            | propsheet::Event::Row => Outcome::None,
            propsheet::Event::Redraw => Outcome::Redraw,
            propsheet::Event::Page(_, form::Event::Changed(id)) => {
                self.read(id);
                Outcome::Redraw
            }
            propsheet::Event::Page(_, form::Event::Pressed(CONNECT)) => Outcome::Toggle,
            propsheet::Event::Page(..) => Outcome::Redraw,
            propsheet::Event::Apply | propsheet::Event::Ok if self.busy => Outcome::None,
            propsheet::Event::Apply if self.dirty() => {
                let c = self.commit();
                self.sheet.set_apply_enabled(false);
                Outcome::Apply(c)
            }
            propsheet::Event::Apply => Outcome::Redraw,
            propsheet::Event::Ok if self.dirty() => {
                let c = self.commit();
                Outcome::ApplyAndClose(c)
            }
            propsheet::Event::Ok | propsheet::Event::Cancel => Outcome::Close,
        }
    }

    pub fn paste(&mut self, text: String) -> Outcome {
        let ev = self.sheet.paste(text);
        self.event(ev)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bz::Kind;
    use reprisekit::controls::form::Control;

    fn cans() -> Device {
        Device {
            path: "/d/1".into(),
            address: "AA:BB:CC:DD:EE:01".into(),
            alias: "Cans".into(),
            kind: Kind::Headphones,
            paired: true,
            trusted: true,
            connected: true,
            battery: Some(80),
            ..Device::default()
        }
    }

    fn label(p: &PropsSheet, id: &str) -> String {
        match p.sheet.pages[0].item(id).map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            Some(Control::Button { label, .. }) => label.clone(),
            _ => String::new(),
        }
    }

    fn sheet() -> PropsSheet {
        PropsSheet::new(&cans(), Canvas::new(32, 32))
    }

    /// The sheet fits its text under every interface and text size.
    #[test]
    fn the_sheet_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let s = sheet().sheet;
            s.tabs.labels.into_iter().zip(s.pages).collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn the_rows_show_type_address_status_and_battery() {
        let p = sheet();
        assert_eq!(label(&p, TYPE), "Headphones");
        assert_eq!(label(&p, ADDRESS), "AA:BB:CC:DD:EE:01");
        assert_eq!(label(&p, STATUS), "Connected");
        assert_eq!(label(&p, BATTERY), "80%");
        assert_eq!(label(&p, CONNECT), "&Disconnect");
        assert_eq!(p.sheet.pages[0].checked(AUTO), Some(true));
        assert_eq!(p.window_title(), "Cans Properties");
    }

    #[test]
    fn a_missing_battery_hides_its_row() {
        let mut p = sheet();
        p.refresh(
            &Device {
                battery: None,
                ..cans()
            },
            0,
        );
        assert_eq!(label(&p, BATTERY_LABEL), "");
        assert_eq!(label(&p, BATTERY), "");
    }

    #[test]
    fn a_new_name_and_the_check_apply_together() {
        let mut p = sheet();
        set_edit(&mut p.sheet.pages[0], NAME, "Buds");
        assert_eq!(
            p.event(propsheet::Event::Page(0, form::Event::Changed(NAME))),
            Outcome::Redraw
        );
        p.sheet.pages[0].set_check(AUTO, false);
        p.event(propsheet::Event::Page(0, form::Event::Changed(AUTO)));
        assert_eq!(
            p.event(propsheet::Event::Ok),
            Outcome::ApplyAndClose(Change {
                alias: Some("Buds".into()),
                trusted: Some(false)
            })
        );
    }

    #[test]
    fn connect_toggles_and_its_label_follows_the_device() {
        let mut p = sheet();
        assert_eq!(
            p.event(propsheet::Event::Page(0, form::Event::Pressed(CONNECT))),
            Outcome::Toggle
        );
        p.refresh(
            &Device {
                connected: false,
                ..cans()
            },
            0,
        );
        assert_eq!(label(&p, CONNECT), "&Connect");
        assert_eq!(label(&p, STATUS), "Not connected");
    }

    #[test]
    fn a_refresh_keeps_a_name_being_typed() {
        let mut p = sheet();
        set_edit(&mut p.sheet.pages[0], NAME, "Bu");
        p.event(propsheet::Event::Page(0, form::Event::Changed(NAME)));
        p.refresh(&cans(), 0);
        assert_eq!(p.sheet.pages[0].edit_text(NAME), "Bu");
    }

    #[test]
    fn a_rename_elsewhere_does_not_undo_an_unticked_auto_connect() {
        let mut p = sheet();
        p.sheet.pages[0].set_check(AUTO, false);
        p.event(propsheet::Event::Page(0, form::Event::Changed(AUTO)));
        p.refresh(
            &Device {
                alias: "Buds".into(),
                ..cans()
            },
            0,
        );
        assert_eq!(
            p.event(propsheet::Event::Ok),
            Outcome::ApplyAndClose(Change {
                alias: None,
                trusted: Some(false)
            })
        );
        assert_eq!(p.sheet.pages[0].edit_text(NAME), "Buds");
    }

    #[test]
    fn a_snapshot_with_the_same_name_keeps_the_field() {
        let mut p = sheet();
        set_edit(&mut p.sheet.pages[0], NAME, "Cans ");
        p.event(propsheet::Event::Page(0, form::Event::Changed(NAME)));
        p.refresh(
            &Device {
                battery: Some(70),
                ..cans()
            },
            0,
        );
        assert_eq!(p.sheet.pages[0].edit_text(NAME), "Cans ");
    }

    #[test]
    fn alt_a_presses_apply_and_leaves_auto_connect_unchecked() {
        let mut p = sheet();
        set_edit(&mut p.sheet.pages[0], NAME, "Buds");
        p.event(propsheet::Event::Page(0, form::Event::Changed(NAME)));
        let before = p.sheet.pages[0].checked(AUTO);
        assert_eq!(
            p.sheet.key(form::Key::Access('a'), None),
            propsheet::Event::Apply
        );
        assert_eq!(p.sheet.pages[0].checked(AUTO), before);
    }

    #[test]
    fn a_whitespace_padded_name_leaves_apply_greyed() {
        let mut p = sheet();
        set_edit(&mut p.sheet.pages[0], NAME, "Cans ");
        p.event(propsheet::Event::Page(0, form::Event::Changed(NAME)));
        match p.sheet.pages[0].item(propsheet::APPLY).map(|i| &i.control) {
            Some(Control::Button { enabled, .. }) => assert!(!enabled),
            _ => panic!("no apply button"),
        }
    }
}
