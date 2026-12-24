//! Apply sends what changed; a new name goes last, as a rename.

use reprisekit::classic::widgets::LINE_H;
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::printprefs::{COLOR, Kind, MEDIA, QUALITY, SIDES};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::escape_mnemonic;
use reprisekit::textedit::TextEdit;
use reprisekit::tr;

use crate::cups::{self, Change, Options, Printer, Setting, Snapshot};
use crate::folder::check_name;
use crate::ipp::Value;

pub const CLIENT: (i32, i32) = (380, 440);
fn tabs() -> [String; 4] {
    [
        tr!("props-tab-general"),
        tr!("props-tab-sharing"),
        tr!("props-tab-ports"),
        tr!("props-tab-device"),
    ]
}
pub const GENERAL: usize = 0;
pub const SHARING: usize = 1;
pub const PORTS: usize = 2;
const DEVICE: usize = 3;

const NAME: &str = "name";
const LOCATION: &str = "location";
const COMMENT: &str = "comment";
const MODEL: &str = "model";
const FEATURES: &str = "features";
const TEST: &str = "test";
const NOSHARE: &str = "noshare";
const SHARE: &str = "share";
const URI: &str = "uri";
const CONNECTION: &str = "connection";
const READING: &str = "reading";

const LABEL_X: i32 = 18;
const VALUE_X: i32 = 100;
const VALUE_W: i32 = CLIENT.0 - VALUE_X - 26;
const FULL_W: i32 = CLIENT.0 - 2 * LABEL_X - 8;

#[derive(Clone, Debug, Default, PartialEq)]
struct Fields {
    name: String,
    location: String,
    comment: String,
    shared: bool,
    uri: String,
    /// `None` until the printer's choices are read, or when it offers none.
    media: Option<String>,
    sides: Option<String>,
    color: Option<String>,
    quality: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    Redraw,
    Close,
    TestPage,
    Apply {
        change: Change,
        rename: Option<String>,
        close: bool,
    },
    /// The typed name or address is refused, so nothing was applied.
    Refused(Refusal),
}

/// The box that says why nothing was applied.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub title: String,
    pub why: String,
}

pub struct PropsSheet {
    pub printer: String,
    pub sheet: PropSheet,
    applied: Fields,
    pending: Fields,
    options: Option<Options>,
    /// The changes sent and not answered yet, oldest first.
    sent: Vec<Sent>,
}

/// A change sent to cupsd, with the applied fields before and after it.
struct Sent {
    change: Change,
    before: Fields,
    after: Fields,
}

/// A field cupsd refused goes back to `before`, unless a newer value took its place.
fn undo<T: Clone + PartialEq>(now: &mut T, before: &T, after: &T) {
    if now == after {
        *now = before.clone();
    }
}

/// [`undo`] for each field but the name, which only a rename moves.
fn undo_fields(now: &mut Fields, before: &Fields, after: &Fields) {
    undo(&mut now.location, &before.location, &after.location);
    undo(&mut now.comment, &before.comment, &after.comment);
    undo(&mut now.shared, &before.shared, &after.shared);
    undo(&mut now.uri, &before.uri, &after.uri);
    undo(&mut now.media, &before.media, &after.media);
    undo(&mut now.sides, &before.sides, &after.sides);
    undo(&mut now.color, &before.color, &after.color);
    undo(&mut now.quality, &before.quality, &after.quality);
}

fn set_edit(form: &mut Form, id: &str, s: &str) {
    if let Some(Control::Edit { edit, .. }) = form.item_mut(id).map(|i| &mut i.control) {
        *edit = TextEdit::new(s, false);
    }
}

fn features(p: &Printer, o: Option<&Options>) -> Vec<String> {
    let Some(o) = o else {
        return vec![tr!("props-reading-features")];
    };
    let yes = |b: bool| {
        if b { tr!("props-yes") } else { tr!("props-no") }
    };
    let color = o.color.choices.iter().any(|c| c == "color");
    let duplex = o.sides.choices.iter().any(|c| c.starts_with("two-sided"));
    let mut l = vec![
        tr!("props-feature-color", value = yes(color)),
        tr!("props-feature-duplex", value = yes(duplex)),
    ];
    if let Some(m) = &o.media.default {
        l.push(tr!("props-feature-paper", size = cups::media_label(m)));
    }
    if !p.accepting {
        l.push(tr!("props-not-accepting"));
    }
    l
}

pub fn connection(uri: &str) -> String {
    let scheme = uri.split(':').next().unwrap_or_default();
    match scheme {
        "ipp" | "ipps" | "http" | "https" => tr!("props-conn-ipp"),
        "dnssd" | "mdns" => tr!("props-conn-dnssd"),
        "socket" => tr!("props-conn-socket"),
        "lpd" => tr!("props-conn-lpd"),
        "smb" => tr!("props-conn-smb"),
        "usb" => tr!("props-conn-usb"),
        "parallel" => tr!("props-conn-parallel"),
        "serial" => tr!("props-conn-serial"),
        "cups-pdf" => tr!("props-conn-pdf"),
        "file" => tr!("props-conn-file"),
        "implicitclass" => tr!("props-conn-implicit"),
        _ => tr!("props-conn-other"),
    }
}

fn general(icon: Option<Canvas>) -> Form {
    let mut items = vec![
        Item::picture("icon", Rect::new(LABEL_X, 44, 32, 32), icon),
        Item::edit(NAME, Rect::new(70, 50, CLIENT.0 - 70 - 26, 21), "", true)
            .named(tr!("props-name")),
        Item::new(
            "sep1",
            Rect::new(LABEL_X, 90, FULL_W, 2),
            Control::Separator,
        ),
        Item::label_at("location_label", LABEL_X, 106, 80, &tr!("props-location")),
        Item::edit(LOCATION, Rect::new(VALUE_X, 102, VALUE_W, 21), "", true),
        Item::label_at("comment_label", LABEL_X, 134, 80, &tr!("props-comment")),
        Item::edit(COMMENT, Rect::new(VALUE_X, 130, VALUE_W, 21), "", true),
        Item::label_at("model_label", LABEL_X, 164, 80, &tr!("props-model")),
        Item::label_at(MODEL, VALUE_X, 164, VALUE_W, ""),
        Item::group(
            "features_group",
            Rect::new(LABEL_X, 190, FULL_W, 100),
            &tr!("props-features"),
        ),
    ];
    items.push(Item::new(
        FEATURES,
        Rect::new(LABEL_X + 12, 210, FULL_W - 24, LINE_H * 4),
        Control::Lines(Vec::new()),
    ));
    items.push(Item::button_at(
        TEST,
        CLIENT.0 - 26 - 110,
        304,
        110,
        &tr!("props-test-page"),
        true,
    ));
    Form::new(items)
}

fn paragraph(id: &'static str, x: i32, y: i32, w: i32, text: &str) -> Item {
    Item::lines(id, Rect::new(x, y, w, 2 * LINE_H), &[text])
}

fn sharing(icon: Option<Canvas>) -> Form {
    Form::new(vec![
        Item::picture("icon", Rect::new(LABEL_X, 44, 32, 32), icon),
        paragraph("about", 62, 46, FULL_W - 44, &tr!("props-sharing-about")),
        Item::radio(NOSHARE, LABEL_X, 100, &tr!("props-no-share"), "share"),
        Item::radio(SHARE, LABEL_X, 124, &tr!("props-share"), "share"),
        paragraph("note", LABEL_X, 156, FULL_W, &tr!("props-sharing-note")),
    ])
}

fn ports() -> Form {
    Form::new(vec![
        Item::lines_at("about", LABEL_X, 44, FULL_W, &[&tr!("props-ports-about")]),
        Item::label_at("uri_label", LABEL_X, 76, FULL_W, &tr!("props-uri")),
        Item::edit(URI, Rect::new(LABEL_X, 94, FULL_W, 21), "", true),
        Item::label_at("conn_label", LABEL_X, 130, 80, &tr!("props-connection")),
        Item::label_at(CONNECTION, VALUE_X, 130, VALUE_W, ""),
        Item::lines_at(
            "examples",
            LABEL_X,
            164,
            FULL_W,
            &[
                &tr!("props-examples-title"),
                "  ipp://printer.local/ipp/print",
                "  socket://192.168.1.20:9100",
                "  lpd://server/queue",
            ],
        ),
    ])
}

fn device(o: Option<&Options>) -> Form {
    let Some(o) = o else {
        return Form::new(vec![Item::label_at(
            READING,
            LABEL_X,
            48,
            FULL_W,
            &tr!("props-reading-settings"),
        )]);
    };
    let mut items = vec![paragraph(
        "about",
        LABEL_X,
        44,
        FULL_W,
        &tr!("props-device-about"),
    )];
    let label_ids = ["media_label", "sides_label", "color_label", "quality_label"];
    for (i, (k, lid)) in Kind::ALL.into_iter().zip(label_ids).enumerate() {
        let (y, id) = (92 + i as i32 * 34, k.id());
        items.push(Item::label_at(lid, LABEL_X, y + 4, 80, &k.caption()));
        let (labels, at) = k.choices(o.get(k));
        if labels.is_empty() {
            items.push(
                Item::label_at(id, VALUE_X, y + 4, VALUE_W, &tr!("props-not-offered"))
                    .enabled(false),
            );
            continue;
        }
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut combo = Item::combo(id, VALUE_X, y, VALUE_W, &refs, 8);
        if let Control::Combo(c) = &mut combo.control {
            c.selected = at;
        }
        items.push(combo);
    }
    Form::new(items)
}

/// One edit field after a new reading: it takes the new value unless an
/// edit of its own is pending (or always, on the sheet's first reading).
fn sync(first: bool, was: &str, now: &str, pending: &mut String, page: &mut Form, id: &str) {
    if first || (pending == was && was != now) {
        *pending = now.to_string();
        set_edit(page, id, now);
    }
}

fn picked(form: &Form, id: &str, s: &Setting) -> Option<String> {
    let i = form.combo_selected(id)?;
    s.choices.get(i).cloned()
}

fn default_of(s: &Setting) -> Option<String> {
    s.default.clone().or_else(|| s.choices.first().cloned())
}

impl PropsSheet {
    pub fn new(p: &Printer, icon: Option<Canvas>) -> PropsSheet {
        let pages = vec![general(icon.clone()), sharing(icon), ports(), device(None)];
        let mut sheet = PropsSheet {
            printer: p.name.clone(),
            sheet: PropSheet::new(&tabs().each_ref().map(String::as_str), pages, CLIENT),
            applied: Fields::default(),
            pending: Fields::default(),
            options: None,
            sent: Vec::new(),
        };
        sheet.refresh(p, true);
        sheet
    }

    pub fn window_title(&self) -> String {
        tr!("properties-title", name = self.printer.as_str())
    }

    pub fn open_tab(&mut self, i: usize) {
        self.sheet.open_tab(i);
    }

    pub fn shield_apply(&mut self, on: bool) {
        for page in &mut self.sheet.pages {
            page.set_shield(propsheet::APPLY, on);
        }
    }

    /// A field with an edit pending keeps it; the others take the new value.
    pub fn refresh(&mut self, p: &Printer, first: bool) {
        let now = Fields {
            name: p.name.clone(),
            location: p.location.clone(),
            comment: p.info.clone(),
            shared: p.shared,
            uri: p.device_uri.clone(),
            ..self.applied.clone()
        };
        let was = std::mem::replace(&mut self.applied, now);
        let now = &self.applied;
        let pend = &mut self.pending;
        let pages = &mut self.sheet.pages;
        sync(
            first,
            &was.name,
            &now.name,
            &mut pend.name,
            &mut pages[GENERAL],
            NAME,
        );
        sync(
            first,
            &was.location,
            &now.location,
            &mut pend.location,
            &mut pages[GENERAL],
            LOCATION,
        );
        sync(
            first,
            &was.comment,
            &now.comment,
            &mut pend.comment,
            &mut pages[GENERAL],
            COMMENT,
        );
        sync(
            first,
            &was.uri,
            &now.uri,
            &mut pend.uri,
            &mut pages[PORTS],
            URI,
        );
        if first || self.pending.shared == was.shared {
            self.pending.shared = p.shared;
        }
        let page = &mut self.sheet.pages[SHARING];
        page.set_check(SHARE, self.pending.shared);
        page.set_check(NOSHARE, !self.pending.shared);
        self.sheet.pages[GENERAL].set_text(MODEL, &escape_mnemonic(&p.make_model));
        let f = features(p, self.options.as_ref());
        self.sheet.pages[GENERAL].set_lines(FEATURES, &f);
        self.sheet.pages[PORTS].set_text(CONNECTION, &escape_mnemonic(&connection(&p.device_uri)));
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty);
    }

    /// A setting with an edit pending keeps it, while the printer offers that choice. An Apply not
    /// answered yet gets a reading of its own, so this one changes nothing.
    pub fn set_options(&mut self, o: Options, p: &Printer) {
        if self.sent.iter().any(|s| !s.change.defaults.is_empty()) {
            return;
        }
        let offers_the_same =
            |was: &Options| (Kind::ALL.into_iter()).all(|k| was.get(k).choices == o.get(k).choices);
        // A new page closes an open list and drops the focus.
        if !self.options.as_ref().is_some_and(offers_the_same) {
            self.sheet.set_page(DEVICE, device(Some(&o)));
        }
        let page = &mut self.sheet.pages[DEVICE];
        let (applied, pending) = (&mut self.applied, &mut self.pending);
        for (k, applied, pending) in [
            (Kind::Media, &mut applied.media, &mut pending.media),
            (Kind::Sides, &mut applied.sides, &mut pending.sides),
            (Kind::Color, &mut applied.color, &mut pending.color),
            (Kind::Quality, &mut applied.quality, &mut pending.quality),
        ] {
            let s = o.get(k);
            let was = std::mem::replace(applied, default_of(s));
            let row = |v: &Option<String>| s.choices.iter().position(|c| Some(c) == v.as_ref());
            if *pending == was || row(pending).is_none() {
                pending.clone_from(applied);
            }
            page.set_combo(k.id(), row(pending).unwrap_or(0));
        }
        self.options = Some(o);
        let f = features(p, self.options.as_ref());
        self.sheet.pages[GENERAL].set_lines(FEATURES, &f);
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty);
    }

    pub fn options_failed(&mut self, why: &str) {
        let mut form = device(None);
        form.set_text(
            READING,
            &escape_mnemonic(&tr!("props-settings-unreadable", why = why)),
        );
        self.sheet.set_page(DEVICE, form);
    }

    fn dirty(&self) -> bool {
        let mut a = self.applied.clone();
        let mut b = self.pending.clone();
        a.name = a.name.trim().into();
        b.name = b.name.trim().replace(' ', "_");
        a != b
    }

    fn change(&self, s: &Snapshot) -> Result<(Change, Option<String>), Refusal> {
        let (a, p) = (&self.applied, &self.pending);
        let differs = |x: &String, y: &String| (x != y).then(|| y.clone());
        let mut defaults = Vec::new();
        // Colour and quality go together: a PPD's presets are picked by both.
        let settings: [(&str, &Option<String>, &Option<String>, bool); 4] = [
            ("media-default", &a.media, &p.media, false),
            ("sides-default", &a.sides, &p.sides, false),
            ("print-color-mode-default", &a.color, &p.color, false),
            ("print-quality-default", &a.quality, &p.quality, true),
        ];
        let preset_moved = a.color != p.color || a.quality != p.quality;
        for (name, was, now, is_enum) in settings {
            let preset = name.starts_with("print-");
            if (was != now || preset && preset_moved)
                && let Some(v) = now
            {
                let value = if is_enum {
                    Value::Enum(v.parse().unwrap_or(4))
                } else {
                    Value::keyword(v)
                };
                defaults.push((name.to_string(), value));
            }
        }
        let change = Change {
            info: differs(&a.comment, &p.comment),
            location: differs(&a.location, &p.location),
            device_uri: differs(&a.uri, &p.uri),
            shared: (a.shared != p.shared).then_some(p.shared),
            defaults,
        };
        let rename = check_name(&a.name, &p.name, s).map_err(|why| Refusal {
            title: tr!("balloon-rename-title"),
            why,
        })?;
        Ok((change, rename))
    }

    /// The typed address as [`cups::address_uri`] completes it, in the field too.
    fn complete_address(&mut self) -> Result<(), Refusal> {
        if self.pending.uri == self.applied.uri {
            return Ok(());
        }
        let uri = cups::address_uri(&self.pending.uri).ok_or_else(|| Refusal {
            title: tr!("fail-modify"),
            why: tr!("props-uri-needed"),
        })?;
        set_edit(&mut self.sheet.pages[PORTS], URI, &uri);
        self.pending.uri = uri;
        Ok(())
    }

    fn commit(&mut self, s: &Snapshot) -> Result<(Change, Option<String>), Refusal> {
        self.complete_address()?;
        let c = self.change(s)?;
        let before = self.applied.clone();
        self.applied = self.pending.clone();
        // A rename shows once cupsd has the new queue.
        self.applied.name = before.name.clone();
        if !c.0.is_empty() {
            self.sent.push(Sent {
                change: c.0.clone(),
                before,
                after: self.applied.clone(),
            });
        }
        Ok(c)
    }

    /// cupsd answered the Apply that sent `change`: when it was refused, the fields it carried go
    /// back to what cupsd has, the controls keep what was typed, and Apply lights again.
    pub fn modified(&mut self, change: &Change, ok: bool) {
        let Some(i) = self.sent.iter().position(|s| s.change == *change) else {
            return;
        };
        let Sent { before, after, .. } = self.sent.remove(i);
        if ok {
            return;
        }
        undo_fields(&mut self.applied, &before, &after);
        // A later change sent on top of this one did not start from it.
        for later in &mut self.sent[i..] {
            undo_fields(&mut later.before, &before, &after);
        }
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty);
    }

    /// The rename to `new` failed: the name field goes back to the printer's name, unless
    /// something else was typed since.
    pub fn rename_failed(&mut self, new: &str) {
        if self.pending.name.trim().replace(' ', "_") != new {
            return;
        }
        self.pending.name = self.applied.name.clone();
        set_edit(&mut self.sheet.pages[GENERAL], NAME, &self.applied.name);
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty);
    }

    fn read(&mut self, id: &str) {
        let pages = &self.sheet.pages;
        let o = self.options.clone().unwrap_or_default();
        match id {
            NAME => self.pending.name = pages[GENERAL].edit_text(NAME).to_string(),
            LOCATION => self.pending.location = pages[GENERAL].edit_text(LOCATION).to_string(),
            COMMENT => self.pending.comment = pages[GENERAL].edit_text(COMMENT).to_string(),
            URI => self.pending.uri = pages[PORTS].edit_text(URI).to_string(),
            SHARE | NOSHARE => self.pending.shared = pages[SHARING].checked(SHARE).unwrap_or(false),
            MEDIA => self.pending.media = picked(&pages[DEVICE], MEDIA, &o.media),
            SIDES => self.pending.sides = picked(&pages[DEVICE], SIDES, &o.sides),
            COLOR => self.pending.color = picked(&pages[DEVICE], COLOR, &o.color),
            QUALITY => self.pending.quality = picked(&pages[DEVICE], QUALITY, &o.quality),
            _ => {}
        }
        let dirty = self.dirty();
        self.sheet.set_apply_enabled(dirty);
    }

    /// `s` is the latest snapshot, which a new name is checked against.
    pub fn event(&mut self, ev: propsheet::Event, s: &Snapshot) -> Outcome {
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
            propsheet::Event::Page(_, form::Event::Pressed(TEST)) => Outcome::TestPage,
            propsheet::Event::Page(..) => Outcome::Redraw,
            propsheet::Event::Apply if self.dirty() => match self.commit(s) {
                Ok((change, rename)) => {
                    self.sheet.set_apply_enabled(false);
                    Outcome::Apply {
                        change,
                        rename,
                        close: false,
                    }
                }
                Err(why) => Outcome::Refused(why),
            },
            propsheet::Event::Apply => Outcome::Redraw,
            propsheet::Event::Ok if self.dirty() => match self.commit(s) {
                Ok((change, rename)) => Outcome::Apply {
                    change,
                    rename,
                    close: true,
                },
                Err(why) => Outcome::Refused(why),
            },
            propsheet::Event::Ok | propsheet::Event::Cancel => Outcome::Close,
        }
    }

    pub fn paste(&mut self, text: String, s: &Snapshot) -> Outcome {
        let ev = self.sheet.paste(text);
        self.event(ev, s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn laser() -> Printer {
        Printer {
            name: "Laser".into(),
            info: "Hall".into(),
            location: "2nd floor".into(),
            make_model: "Generic PCL Laser".into(),
            device_uri: "socket://10.0.0.9:9100".into(),
            accepting: true,
            ..Default::default()
        }
    }

    fn snap() -> Snapshot {
        let inkjet = Printer {
            name: "Inkjet".into(),
            ..Default::default()
        };
        Snapshot {
            running: true,
            printers: vec![laser(), inkjet],
            ..Default::default()
        }
    }

    fn options() -> Options {
        Options {
            media: Setting {
                choices: vec!["iso_a4_210x297mm".into(), "na_letter_8.5x11in".into()],
                default: Some("iso_a4_210x297mm".into()),
            },
            sides: Setting {
                choices: vec!["one-sided".into(), "two-sided-long-edge".into()],
                default: Some("one-sided".into()),
            },
            color: Setting::default(),
            quality: Setting {
                choices: vec!["3".into(), "4".into(), "5".into()],
                default: Some("4".into()),
            },
        }
    }

    fn type_into(p: &mut PropsSheet, page: usize, id: &'static str, s: &str) {
        set_edit(&mut p.sheet.pages[page], id, s);
        p.read(id);
    }

    #[test]
    fn every_page_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut p = PropsSheet::new(&laser(), None);
            p.shield_apply(true);
            let reading = p.sheet.pages[DEVICE].clone();
            let mut o = options();
            o.color = Setting {
                choices: vec!["monochrome".into(), "color".into()],
                default: Some("color".into()),
            };
            p.set_options(o, &laser());
            let mut failed = PropsSheet::new(&laser(), None);
            failed.options_failed("The printer did not answer.");
            let mut pages: Vec<(String, Form)> = tabs().into_iter().zip(p.sheet.pages).collect();
            pages.push(("reading".into(), reading));
            pages.push(("failed".into(), failed.sheet.pages.swap_remove(DEVICE)));
            pages
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn the_paragraphs_are_one_line_each_the_tab_wraps() {
        let mut p = PropsSheet::new(&laser(), None);
        p.set_options(options(), &laser());
        for (page, id) in [(SHARING, "about"), (SHARING, "note"), (DEVICE, "about")] {
            let Some(Control::Lines(lines)) = p.sheet.pages[page].item(id).map(|i| &i.control)
            else {
                panic!("page {page} has a note {id}");
            };
            assert_eq!(lines.len(), 1, "page {page} {id}: {lines:?}");
            assert!(!lines[0].contains('\n'), "page {page} {id}: {lines:?}");
        }
    }

    #[test]
    fn every_control_on_every_page_has_a_name_read_filled_and_failed() {
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::Theme;
        let theme = Theme::default();
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let mut reading = PropsSheet::new(&laser(), None);
        let mut filled = PropsSheet::new(&laser(), None);
        filled.set_options(options(), &laser());
        let mut failed = PropsSheet::new(&laser(), None);
        failed.options_failed("The printer did not answer.");
        let mut found = Vec::new();
        for (state, p) in [
            ("reading", &mut reading),
            ("filled", &mut filled),
            ("failed", &mut failed),
        ] {
            for page in &p.sheet.pages {
                page.drawn_with(&theme.paint());
            }
            found.extend(
                p.sheet
                    .unnamed(&text, px)
                    .into_iter()
                    .map(|n| format!("{state} {n}")),
            );
        }
        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn the_fields_open_on_the_printer_and_apply_starts_greyed() {
        let p = PropsSheet::new(&laser(), None);
        assert_eq!(p.sheet.pages[GENERAL].edit_text(NAME), "Laser");
        assert_eq!(p.sheet.pages[GENERAL].edit_text(COMMENT), "Hall");
        assert_eq!(
            p.sheet.pages[PORTS].edit_text(URI),
            "socket://10.0.0.9:9100"
        );
        assert_eq!(p.sheet.pages[SHARING].checked(NOSHARE), Some(true));
        assert!(!p.dirty());
        assert_eq!(p.window_title(), "Laser Properties");
        assert_eq!(connection("socket://x"), "Network printer (raw TCP/IP)");
    }

    #[test]
    fn apply_sends_only_what_changed_and_the_rename_last() {
        let mut p = PropsSheet::new(&laser(), None);
        type_into(&mut p, GENERAL, COMMENT, "Front hall");
        p.sheet.pages[SHARING].set_check(SHARE, true);
        p.read(SHARE);
        type_into(&mut p, GENERAL, NAME, "Hall Laser");
        assert!(p.dirty());
        match p.event(propsheet::Event::Apply, &snap()) {
            Outcome::Apply {
                change,
                rename,
                close,
            } => {
                assert_eq!(change.info.as_deref(), Some("Front hall"));
                assert_eq!(change.location, None);
                assert_eq!(change.shared, Some(true));
                assert_eq!(change.device_uri, None);
                assert!(change.defaults.is_empty());
                assert_eq!(rename.as_deref(), Some("Hall_Laser"));
                assert!(!close);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_address_and_a_name_typed_together_go_out_in_one_apply() {
        let mut p = PropsSheet::new(&laser(), None);
        type_into(&mut p, PORTS, URI, "smb://u:p@server/q");
        type_into(&mut p, GENERAL, NAME, "Office");
        match p.event(propsheet::Event::Ok, &snap()) {
            Outcome::Apply { change, rename, .. } => {
                assert_eq!(change.device_uri.as_deref(), Some("smb://u:p@server/q"));
                assert_eq!(rename.as_deref(), Some("Office"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_typed_address_goes_out_completed_and_an_emptied_one_applies_nothing() {
        for (typed, sent) in [
            ("192.168.1.20", "ipp://192.168.1.20/ipp/print"),
            ("lpd://server/queue ", "lpd://server/queue"),
        ] {
            let mut p = PropsSheet::new(&laser(), None);
            type_into(&mut p, PORTS, URI, typed);
            assert_eq!(applied(&mut p).device_uri.as_deref(), Some(sent));
            assert_eq!(p.sheet.pages[PORTS].edit_text(URI), sent);
            assert!(!p.dirty());
        }
        let mut p = PropsSheet::new(&laser(), None);
        type_into(&mut p, PORTS, URI, " ");
        type_into(&mut p, GENERAL, COMMENT, "Front hall");
        match p.event(propsheet::Event::Ok, &snap()) {
            Outcome::Refused(r) => assert_eq!(r.title, "Could not change the printer"),
            other => panic!("{other:?}"),
        }
        assert_eq!(p.applied.comment, "Hall");
        assert!(p.dirty());
    }

    #[test]
    fn a_name_another_printer_has_in_any_case_applies_nothing() {
        for typed in ["INKJET", "LASER"] {
            let mut p = PropsSheet::new(&laser(), None);
            type_into(&mut p, GENERAL, COMMENT, "Front hall");
            type_into(&mut p, GENERAL, NAME, typed);
            assert!(
                matches!(p.event(propsheet::Event::Ok, &snap()), Outcome::Refused(_)),
                "{typed} is refused"
            );
            assert_eq!(p.applied.comment, "Hall", "{typed}: nothing applied");
        }
    }

    #[test]
    fn device_settings_fill_in_and_send_their_defaults() {
        let mut p = PropsSheet::new(&laser(), None);
        p.set_options(options(), &laser());
        let page = &p.sheet.pages[DEVICE];
        assert_eq!(page.combo_selected(MEDIA), Some(0));
        assert_eq!(page.combo_selected(QUALITY), Some(1));
        assert!(
            matches!(
                page.item(COLOR).map(|i| &i.control),
                Some(Control::Label { .. })
            ),
            "no colour choices: a greyed line"
        );
        assert!(!p.dirty());
        p.sheet.pages[DEVICE].set_combo(SIDES, 1);
        p.read(SIDES);
        p.sheet.pages[DEVICE].set_combo(QUALITY, 2);
        p.read(QUALITY);
        match p.event(propsheet::Event::Ok, &snap()) {
            Outcome::Apply { change, close, .. } => {
                assert!(close);
                assert_eq!(
                    change.defaults,
                    [
                        (
                            "sides-default".to_string(),
                            Value::keyword("two-sided-long-edge")
                        ),
                        ("print-quality-default".to_string(), Value::Enum(5)),
                    ]
                );
            }
            other => panic!("{other:?}"),
        }
        let f = features(&laser(), Some(&options()));
        assert_eq!(f[0], "Color: No");
        assert_eq!(f[1], "Double-sided: Yes");
        assert_eq!(f[2], "Paper: A4 (210 x 297 mm)");
    }

    #[test]
    fn colour_goes_with_the_quality_it_picks_a_preset_with() {
        let mut o = options();
        o.color = Setting {
            choices: vec!["monochrome".into(), "color".into()],
            default: Some("color".into()),
        };
        let mut p = PropsSheet::new(&laser(), None);
        p.set_options(o, &laser());
        p.sheet.pages[DEVICE].set_combo(COLOR, 0);
        p.read(COLOR);
        match p.event(propsheet::Event::Ok, &snap()) {
            Outcome::Apply { change, .. } => assert_eq!(
                change.defaults,
                [
                    (
                        "print-color-mode-default".to_string(),
                        Value::keyword("monochrome")
                    ),
                    ("print-quality-default".to_string(), Value::Enum(4)),
                ]
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn after_apply_the_sheet_shows_the_defaults_the_printer_took_and_keeps_a_newer_edit() {
        let mut p = PropsSheet::new(&laser(), None);
        p.set_options(options(), &laser());
        let pick = |p: &mut PropsSheet, id, row| {
            p.sheet.pages[DEVICE].set_combo(id, row);
            p.read(id);
        };
        let reading = |media: &str, quality: &str| {
            let mut o = options();
            o.media.default = Some(media.into());
            o.quality.default = Some(quality.into());
            o
        };
        let shown = |p: &PropsSheet, id| p.sheet.pages[DEVICE].combo_selected(id);
        pick(&mut p, MEDIA, 1);
        pick(&mut p, QUALITY, 2);
        let change = applied(&mut p);
        p.modified(&change, true);
        pick(&mut p, SIDES, 1);
        p.set_options(reading("na_letter_8.5x11in", "4"), &laser());
        let Some(Control::Lines(lines)) = p.sheet.pages[GENERAL].item(FEATURES).map(|i| &i.control)
        else {
            panic!("General lists the features");
        };
        assert!(
            lines.iter().any(|l| l.starts_with("Paper: Letter")),
            "{lines:?}"
        );
        assert_eq!(shown(&p, MEDIA), Some(1));
        assert_eq!(shown(&p, QUALITY), Some(1), "Normal, which it settled on");
        assert_eq!(shown(&p, SIDES), Some(1), "picked since");
        let sides = applied(&mut p);
        assert_eq!(
            sides.defaults,
            [(
                "sides-default".to_string(),
                Value::keyword("two-sided-long-edge")
            )]
        );
        p.modified(&sides, true);

        pick(&mut p, SIDES, 0);
        let mut one_sided = reading("na_letter_8.5x11in", "4");
        one_sided.sides = Setting {
            choices: vec!["two-sided-long-edge".into()],
            default: Some("two-sided-long-edge".into()),
        };
        p.set_options(one_sided, &laser());
        assert!(!p.dirty(), "an edit the printer no longer offers goes");
    }

    #[test]
    fn the_reading_after_an_apply_leaves_what_a_newer_apply_sent() {
        let mut p = PropsSheet::new(&laser(), None);
        p.set_options(options(), &laser());
        let apply = |p: &mut PropsSheet, row| {
            p.sheet.pages[DEVICE].set_combo(MEDIA, row);
            p.read(MEDIA);
            applied(p)
        };
        let shown = |p: &PropsSheet| (p.sheet.pages[DEVICE].combo_selected(MEDIA), p.dirty());
        let mut letter = options();
        letter.media.default = Some("na_letter_8.5x11in".into());

        let (first, second) = (apply(&mut p, 1), apply(&mut p, 0));
        p.modified(&first, true);
        p.set_options(letter.clone(), &laser());
        assert_eq!(shown(&p), (Some(0), false));
        p.modified(&second, false);
        p.set_options(letter, &laser());
        assert_eq!(shown(&p), (Some(0), true), "the printer has Letter");
    }

    #[test]
    fn a_refresh_keeps_an_edit_and_takes_the_rest() {
        let mut p = PropsSheet::new(&laser(), None);
        type_into(&mut p, GENERAL, COMMENT, "Mine");
        let mut moved = laser();
        moved.info = "Theirs".into();
        moved.location = "Basement".into();
        p.refresh(&moved, false);
        assert_eq!(p.sheet.pages[GENERAL].edit_text(COMMENT), "Mine");
        assert_eq!(p.sheet.pages[GENERAL].edit_text(LOCATION), "Basement");
    }

    #[test]
    fn a_failed_rename_puts_the_name_back_and_keeps_another_edit() {
        let mut p = PropsSheet::new(&laser(), None);
        type_into(&mut p, GENERAL, NAME, "Hall Laser");
        assert!(matches!(
            p.event(propsheet::Event::Apply, &snap()),
            Outcome::Apply { .. }
        ));
        p.rename_failed("Hall_Laser");
        assert_eq!(p.sheet.pages[GENERAL].edit_text(NAME), "Laser");
        assert!(!p.dirty(), "Apply greys again");

        type_into(&mut p, GENERAL, NAME, "Office");
        p.rename_failed("Hall_Laser");
        assert_eq!(p.sheet.pages[GENERAL].edit_text(NAME), "Office");
    }

    fn applied(p: &mut PropsSheet) -> Change {
        match p.event(propsheet::Event::Apply, &snap()) {
            Outcome::Apply { change, .. } => change,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_failed_apply_enables_apply_again() {
        let mut p = PropsSheet::new(&laser(), None);
        p.set_options(options(), &laser());
        p.sheet.pages[DEVICE].set_combo(MEDIA, 1);
        p.read(MEDIA);
        type_into(&mut p, GENERAL, COMMENT, "Front hall");
        let first = applied(&mut p);
        assert!(!p.sheet.apply_lit(), "Apply greys while cupsd answers");

        p.modified(&first, false);
        assert!(p.sheet.apply_lit(), "Apply lights again");
        assert_eq!(p.applied.comment, "Hall");
        assert_eq!(p.applied.media.as_deref(), Some("iso_a4_210x297mm"));
        assert_eq!(p.sheet.pages[GENERAL].edit_text(COMMENT), "Front hall");
        assert_eq!(p.sheet.pages[DEVICE].combo_selected(MEDIA), Some(1));

        let again = applied(&mut p);
        assert_eq!(again, first, "a second Apply sends the same change");
        assert_eq!(
            again.defaults,
            [(
                "media-default".to_string(),
                Value::keyword("na_letter_8.5x11in")
            )]
        );
        p.modified(&again, true);
        assert!(!p.sheet.apply_lit(), "Apply stays grey once cupsd took it");
        assert_eq!(p.applied.comment, "Front hall");
    }

    #[test]
    fn a_refused_or_dismissed_apply_lights_apply_again_in_the_open_sheet() {
        use crate::worker::Msg;
        for refused in [true, false] {
            let mut app = crate::tests::two_printers();
            app.snapshot = snap();
            let win = app.open_props("Laser", GENERAL).unwrap().id();
            let p = app.props.get_mut(win).unwrap();
            p.set_options(options(), &laser());
            p.sheet.pages[DEVICE].set_combo(SIDES, 1);
            p.read(SIDES);
            let change = applied(p);

            let (tx, rx) = std::sync::mpsc::channel();
            let modified = Msg::Modified {
                printer: "Laser".into(),
                change: change.clone(),
                ok: false,
            };
            tx.send(modified).unwrap();
            if refused {
                tx.send(Msg::Failed {
                    title: "Could not change the printer".into(),
                    body: "The password was not accepted.".into(),
                    printer: Some("Laser".into()),
                })
                .unwrap();
            }
            app.rx = Some(rx);
            app.wake();

            let p = app.props.get_mut(win).unwrap();
            assert!(p.sheet.apply_lit(), "refused {refused}: Apply lights");
            assert_eq!(p.sheet.pages[DEVICE].combo_selected(SIDES), Some(1));
            assert_eq!(applied(p), change, "refused {refused}: Apply resends it");
        }
    }

    #[test]
    fn a_failed_apply_keeps_a_later_apply_of_the_same_field() {
        let mut p = PropsSheet::new(&laser(), None);
        type_into(&mut p, GENERAL, COMMENT, "Front hall");
        let first = applied(&mut p);
        type_into(&mut p, GENERAL, COMMENT, "Back hall");
        let second = applied(&mut p);
        p.modified(&first, false);
        assert_eq!(p.applied.comment, "Back hall");
        assert!(!p.sheet.apply_lit());
        p.modified(&second, false);
        assert_eq!(p.applied.comment, "Hall");
        assert!(p.sheet.apply_lit());
    }

    #[test]
    fn the_test_page_button_says_so() {
        let mut p = PropsSheet::new(&laser(), None);
        assert_eq!(
            p.event(
                propsheet::Event::Page(GENERAL, form::Event::Pressed(TEST)),
                &snap()
            ),
            Outcome::TestPage
        );
        assert_eq!(p.event(propsheet::Event::Cancel, &snap()), Outcome::Close);
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_props() {
        use reprisekit::look::Paint;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let mut p = PropsSheet::new(&laser(), None);
        p.set_options(options(), &laser());
        for tab in 0..tabs().len() {
            p.open_tab(tab);
            let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            let paint = Paint {
                s: 1,
                ..theme.paint()
            };
            propsheet::draw(&mut c, &text, &paint, &p.sheet, true, theme.fonts.size_px);
            reprisekit::raster::write_preview(&c, &format!("printers-props-{tab}.png"));
        }
    }
}
