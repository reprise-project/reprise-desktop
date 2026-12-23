//! Unlock Drive: the passphrase box for a locked drive, raised when it is
//! plugged in and when it is opened from Computer. Explorer raises it with its own [`Words`]
//! for an encrypted zip's password, and with a [`Confirm`] field for a password it sets.

use std::cell::Cell;

use reprisefs::udisks::{Error, ErrorKind};
use reprisekit::access::Tree;
use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::textedit::TextEdit;
use reprisekit::theme::Theme;
use zeroize::Zeroizing;

use crate::iconjobs::IconWaits;
use crate::keys::form_input;
use crate::{Ctx, Event};

pub const CLIENT: (i32, i32) = (378, 158);

const ICON: Rect = Rect::new(10, 12, 32, 32);
const MSG_X: i32 = 52;
const MSG_Y: i32 = 10;
pub const MSG_W: i32 = CLIENT.0 - MSG_X - 16;
const MSG_LINES: usize = 3;
const LABEL_X: i32 = 29;
const FIELD_X: i32 = 134;
const FIELD_Y: i32 = 60;
const FIELD_W: i32 = 207;
const FIELD_H: i32 = 20;
const LABEL_DY: i32 = 3;
/// The status line, halfway between the field and the button band; with the Caps Lock line over it
/// the two are centred there ([`status_tops`]).
const STATUS_Y: i32 = 90;
const BTN_Y: i32 = CLIENT.1 - 12 - BUTTON_H;
/// How far the confirm field sits below the first, and how much it grows the box.
const CONFIRM_DY: i32 = 28;
/// The client size of a box with a [`Confirm`] field.
pub const CONFIRM_CLIENT: (i32, i32) = (CLIENT.0, CLIENT.1 + CONFIRM_DY);
const CANCEL_X: i32 = CLIENT.0 - 12 - BUTTON_W;
const OK_X: i32 = CANCEL_X - 6 - BUTTON_W;

/// Unlock Drive's caption.
pub fn title() -> String {
    reprisekit::tr!("unlock-title")
}

/// What Unlock Drive says of a refused passphrase.
pub fn wrong() -> String {
    reprisekit::tr!("unlock-wrong")
}
const ICON_NAME: &str = "drive-removable-media";

/// What a passphrase box says: its caption, its message and its field's label.
#[derive(Clone, Debug)]
pub struct Words {
    pub title: String,
    pub message: String,
    pub label: String,
    /// A second field for a box setting a passphrase, which OK takes only when both match.
    pub confirm: Option<Confirm>,
}

/// The words of a passphrase box's second field.
#[derive(Clone, Debug)]
pub struct Confirm {
    pub label: String,
    /// The status line when the two fields differ.
    pub mismatch: String,
}

impl Words {
    /// Unlock Drive's, for the drive `name`.
    pub fn drive(name: &str) -> Words {
        Words {
            title: title(),
            message: message(name),
            label: reprisekit::tr!("unlock-label"),
            confirm: None,
        }
    }
}

pub enum Outcome {
    None,
    Redraw,
    Submit(Zeroizing<String>),
    Cancel,
}

/// The dialog's model: the form and the container it unlocks. Dropping it wipes the field.
pub struct Unlock {
    /// What it unlocks: a drive's UDisks2 object, or an archive's path.
    pub volume: String,
    /// Its words; the message is wrapped again at each text size.
    words: Words,
    /// The theme icons it wears, the first the theme has.
    icons: &'static [&'static str],
    pub form: Form,
    busy: bool,
    caps_lock: bool,
    /// The icon, while it decodes off the loop ([`Unlock::land_icon`]).
    waits: IconWaits,
}

pub fn message(name: &str) -> String {
    reprisekit::tr!("unlock-message", name = name)
}

fn message_rect(lines: usize) -> Rect {
    Rect::new(MSG_X, MSG_Y, MSG_W, LINE_H * lines.min(MSG_LINES) as i32)
}

/// The Caps Lock line's top and the status line's in a box grown by `dy`.
fn status_tops(dy: i32, caps_lock: bool) -> [i32; 2] {
    let caps_y = STATUS_Y + dy - LINE_H / 2;
    match caps_lock {
        true => [caps_y, caps_y + LINE_H],
        false => [caps_y, STATUS_Y + dy],
    }
}

/// `message` wrapped to its rect at `forms`' text size, its last line cut with "..." past
/// the rect's lines.
pub fn wrapped(message: &str, text: &TextRenderer, forms: &Theme) -> Vec<String> {
    let width = forms.text.len(MSG_W);
    let px = forms.fonts.size_px;
    let lines = reprisekit::text::wrap_capped(text, message, width, px, false, MSG_LINES);
    lines.into_iter().map(String::from).collect()
}

/// The first of `names` the theme has, grown with the text size as the box is; a blank
/// stand-in noted in `waits` while it decodes.
fn icon(ctx: &mut Ctx, names: &[&str], waits: &mut IconWaits) -> Option<Canvas> {
    let px = ctx.forms().text.len(ICON.width);
    waits.first(&mut ctx.icons, names, px)
}

/// The status line for an unlock that failed with `e`.
pub fn failure(e: &Error) -> String {
    // Wrong-passphrase wording varies by cryptsetup version.
    let m = e.message.to_lowercase();
    let wrong = e.kind == ErrorKind::Other
        && ["passphrase", "not permitted", "no key"]
            .iter()
            .any(|w| m.contains(w));
    match wrong {
        true => self::wrong(),
        false => e.message.clone(),
    }
}

impl Unlock {
    /// The box for container `volume`, named `name` in its message.
    pub fn open(volume: String, name: &str, ctx: &mut Ctx) -> Unlock {
        Unlock::open_with(volume, Words::drive(name), &[ICON_NAME], ctx)
    }

    /// The box for `volume` saying `words`, wearing the first of the theme icons `icons`.
    pub fn open_with(
        volume: String,
        words: Words,
        icons: &'static [&'static str],
        ctx: &mut Ctx,
    ) -> Unlock {
        let lines = wrapped(&words.message, &ctx.text, &ctx.forms());
        let mut waits = IconWaits::default();
        let icon = icon(ctx, icons, &mut waits);
        let mut u = Unlock::new(volume, words, &lines, icon);
        u.icons = icons;
        u.waits = waits;
        u
    }

    /// Its caption.
    pub fn title(&self) -> &str {
        &self.words.title
    }

    /// The drive icon landed: the box wears it, or none where it decodes at no size. True when
    /// it changed.
    pub fn land_icon(&mut self, ctx: &mut Ctx) -> bool {
        if !self.waits.landed(&mut ctx.icons) {
            return false;
        }
        self.wear_icon(ctx);
        true
    }

    fn wear_icon(&mut self, ctx: &mut Ctx) {
        self.waits = IconWaits::default();
        let worn = icon(ctx, self.icons, &mut self.waits);
        if let Some(it) = self.form.item_mut("icon")
            && let Control::Picture { canvas, .. } = &mut it.control
        {
            *canvas = worn;
        }
    }

    pub fn new(volume: String, words: Words, lines: &[String], icon: Option<Canvas>) -> Unlock {
        let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
        let dy = if words.confirm.is_some() {
            CONFIRM_DY
        } else {
            0
        };
        let secret = || Control::Edit {
            edit: TextEdit::secret(),
            first: Cell::new(0),
            enabled: true,
        };
        let mut items = vec![
            Item::picture("icon", ICON, icon),
            Item::lines("message", message_rect(refs.len()), &refs),
            Item::label(
                "passphrase_l",
                Rect::new(LABEL_X, FIELD_Y + LABEL_DY, 100, LINE_H),
                &words.label,
            ),
            Item::new(
                "passphrase",
                Rect::new(FIELD_X, FIELD_Y, FIELD_W, FIELD_H),
                secret(),
            ),
        ];
        if let Some(confirm) = &words.confirm {
            items.extend([
                Item::label(
                    "confirm_l",
                    Rect::new(LABEL_X, FIELD_Y + dy + LABEL_DY, 100, LINE_H),
                    &confirm.label,
                ),
                Item::new(
                    "confirm",
                    Rect::new(FIELD_X, FIELD_Y + dy, FIELD_W, FIELD_H),
                    secret(),
                ),
            ]);
        }
        let status_w = CLIENT.0 - LABEL_X - 16;
        let [caps_y, status_y] = status_tops(dy, false);
        items.extend([
            Item::label_at("caps_lock", LABEL_X, caps_y, status_w, "").live(),
            Item::label_at("status", LABEL_X, status_y, status_w, "").live(),
            Item::button(
                "ok",
                Rect::new(OK_X, BTN_Y + dy, BUTTON_W, BUTTON_H),
                &reprisekit::kit_tr!("ok"),
                false,
                true,
            ),
            Item::button(
                "cancel",
                Rect::new(CANCEL_X, BTN_Y + dy, BUTTON_W, BUTTON_H),
                &reprisekit::kit_tr!("cancel"),
                true,
                false,
            ),
        ]);
        let mut form = Form::new(items);
        form.focus_id("passphrase");
        let band_y = BTN_Y + dy - form::BAND_ABOVE;
        form.band = Some(Rect::new(0, band_y, CLIENT.0, CLIENT.1 + dy - band_y));
        Unlock {
            volume,
            words,
            icons: &[ICON_NAME],
            form,
            busy: false,
            caps_lock: false,
            waits: IconWaits::default(),
        }
    }

    /// Hold keys and presses back for [`form::CONSENT_ARM`] from now and each time the box gets
    /// the keyboard, except the click that gives it the keyboard once the box has been up for
    /// that long ([`Form::set_armed`]): for a box no act of the user opened, such as a drive's
    /// as it is plugged in, which takes the keyboard from whatever the user is typing in.
    pub fn armed(mut self) -> Unlock {
        self.form.set_armed();
        self.form.consent_focused(std::time::Instant::now());
        self
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        if self.form.take_retype() {
            self.wipe();
            self.fail(&reprisekit::tr!("unlock-retype"));
            return Outcome::Redraw;
        }
        match ev {
            form::Event::Changed(_) => {
                self.sync_ok();
                Outcome::Redraw
            }
            form::Event::Pressed("ok") | form::Event::Default => {
                if !self.can_submit() {
                    return Outcome::None;
                }
                if let Some(confirm) = &self.words.confirm
                    && self.form.edit_text("confirm") != self.passphrase()
                {
                    let mismatch = confirm.mismatch.clone();
                    self.wipe();
                    self.fail(&mismatch);
                    return Outcome::Redraw;
                }
                let pass = self.take();
                self.busy = true;
                self.form.set_text("status", "");
                self.sync_ok();
                Outcome::Submit(pass)
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => {
                self.wipe();
                Outcome::Cancel
            }
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }

    /// An event on the box's window; the close box is Cancel.
    pub fn input(&mut self, ev: Event, ctx: &mut Ctx) -> Outcome {
        match ev {
            Event::CloseRequest => {
                self.wipe();
                Outcome::Cancel
            }
            // The window hears a text size change as a resize.
            Event::Resized => {
                let lines = wrapped(&self.words.message, &ctx.text, &ctx.forms());
                self.form.set_lines("message", &lines);
                if let Some(it) = self.form.item_mut("message") {
                    it.rect = message_rect(lines.len());
                }
                self.wear_icon(ctx);
                Outcome::Redraw
            }
            Event::Pasted(text) | Event::PastedPrimary(text)
                if self.form.arm_open(std::time::Instant::now()) =>
            {
                let ev = self.form.paste(text);
                self.event(ev)
            }
            Event::Pasted(text) | Event::PastedPrimary(text) => {
                drop(zeroize::Zeroizing::new(text));
                Outcome::None
            }
            ev => match form_input(&mut self.form, &ev, ctx) {
                Some(ev) => self.event(ev),
                None => Outcome::None,
            },
        }
    }

    pub fn draw(&self, c: &mut Canvas, ctx: &Ctx) {
        let forms = ctx.forms();
        c.fill_rect(c.bounds(), forms.colors.button_face);
        let paint = Paint {
            s: 1,
            ..forms.paint()
        };
        form::draw(c, &ctx.text, &paint, &self.form, true, forms.fonts.size_px);
    }

    pub fn access(&self, tree: &mut Tree, ctx: &Ctx) {
        let px = self.form.units().px(ctx.base_px());
        crate::oneshot::access_form(&self.form, tree, &ctx.text, px);
    }

    /// The box's client size at the text size.
    pub fn client(ctx: &Ctx) -> (i32, i32) {
        ctx.forms().text.size(CLIENT)
    }

    /// The box's client size in design units: [`CONFIRM_CLIENT`] with a confirm field.
    pub fn design_size(&self) -> (i32, i32) {
        match self.words.confirm {
            Some(_) => CONFIRM_CLIENT,
            None => CLIENT,
        }
    }

    pub fn fail(&mut self, why: &str) {
        self.busy = false;
        self.form.set_text("status", why);
        self.form.focus_id("passphrase");
        self.sync_ok();
    }

    /// Caps Lock's state, which the host reads as it draws the box ([`crate::caps_lock`]).
    pub fn set_caps_lock(&mut self, on: bool) {
        if self.caps_lock == on {
            return;
        }
        self.caps_lock = on;
        let said = match on {
            true => reprisekit::tr!("unlock-caps-lock"),
            false => String::new(),
        };
        self.form.set_text("caps_lock", &said);
        let [_, status_y] = status_tops(self.design_size().1 - CLIENT.1, on);
        if let Some(it) = self.form.item_mut("status") {
            it.rect.y = status_y;
        }
    }

    #[cfg(test)]
    pub fn status(&self) -> &str {
        self.said("status")
    }

    #[cfg(test)]
    fn said(&self, id: &str) -> &str {
        match self.form.item(id).map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text,
            _ => "",
        }
    }

    fn passphrase(&self) -> &str {
        self.form.edit_text("passphrase")
    }

    fn can_submit(&self) -> bool {
        let confirmed = self.words.confirm.is_none() || !self.form.edit_text("confirm").is_empty();
        !self.busy && !self.passphrase().is_empty() && confirmed
    }

    fn take(&mut self) -> Zeroizing<String> {
        let out = Zeroizing::new(self.passphrase().to_string());
        self.wipe();
        out
    }

    /// Wipes both fields.
    fn wipe(&mut self) {
        for id in ["passphrase", "confirm"] {
            if let Some(Control::Edit { edit, .. }) = self.form.item_mut(id).map(|i| &mut i.control)
            {
                edit.wipe();
            }
        }
    }

    fn sync_ok(&mut self) {
        let on = self.can_submit();
        let focused = self.form.focus() == self.form.index_of("ok");
        self.form.set_enabled("ok", on);
        if focused && !on {
            self.form.focus_id("passphrase");
        }
    }
}

impl Drop for Unlock {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn typed(d: &mut Unlock, s: &str) {
        for ch in s.chars() {
            let ev = d.form.key(form::Key::Char(ch));
            d.event(ev);
        }
    }

    /// The box fits its text, its message wrapped as `open` wraps it and with a failure shown,
    /// under every interface and text size.
    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, forms, text| {
            let mut forms_of = Vec::new();
            for (tag, name) in [("", "Kingston DataTraveler"), (" long", LONG_NAME)] {
                let mut d = Unlock::new(
                    "sdc".into(),
                    Words::drive(name),
                    &wrapped(&message(name), text, forms),
                    None,
                );
                forms_of.push((format!("unlock{tag}"), d.form.clone()));
                d.fail(&wrong());
                forms_of.push((format!("wrong{tag}"), d.form.clone()));
                for late in reprisefs::udisks::unlock_late() {
                    d.fail(&late);
                    forms_of.push((format!("late{tag}"), d.form.clone()));
                }
                d.fail(&reprisekit::tr!("unlock-retype"));
                forms_of.push((format!("retype{tag}"), d.form.clone()));
                d.set_caps_lock(true);
                forms_of.push((format!("caps{tag}"), d.form.clone()));
            }
            forms_of
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    /// A drive name that wraps the message past its lines at every text size.
    const LONG_NAME: &str = "Kingston DataTraveler Elite holding the family photo archive, \
        the scanned letters, the tax returns of every year and the backups of three laptops";

    /// Caps Lock's line and a failure's, however long, are one line each between the last field
    /// and the rule over the buttons, in every look and at every text size.
    #[test]
    fn caps_lock_and_a_failure_take_a_line_each_between_field_and_buttons() {
        const LONG: &str = "The password prompt was open too long, so nothing was changed. \
            Try again in a moment, or ask whoever set the drive up for its passphrase.";
        let over = reprisekit::interfaces::overflows(|_, theme, text| {
            let mut over = Vec::new();
            for (field, again) in [("passphrase", None), ("confirm", Some("Again:"))] {
                let words = Words {
                    confirm: again.map(|label| Confirm {
                        label: label.into(),
                        mismatch: "They differ.".into(),
                    }),
                    ..Words::drive("VAULT")
                };
                let mut d = Unlock::new("sdc".into(), words, &["".into()], None);
                d.fail(LONG);
                d.set_caps_lock(true);
                assert_eq!(d.said("caps_lock"), "Caps Lock is on.");
                assert_eq!(d.status(), LONG, "the failure stays");
                let (w, h) = theme.text.size(d.design_size());
                let mut c = Canvas::new(w as u32, h as u32);
                let paint = theme.paint();
                form::draw(&mut c, text, &paint, &d.form, true, theme.fonts.size_px);
                let rule = d.form.band.expect("a button band").y;
                let ends = [field, "caps_lock", "status"].map(|id| d.form.rect(id).unwrap());
                let mut past = |what: &'static str, by: i32| {
                    if by > 0 {
                        over.push((format!("{field} box"), what, by));
                    }
                };
                past("caps lock over the field", ends[0].bottom() - ends[1].y);
                past("status over caps lock", ends[1].bottom() - ends[2].y);
                past(
                    "status over the rule",
                    ends[2].bottom() - theme.text.len(rule),
                );
                d.set_caps_lock(false);
                assert_eq!((d.said("caps_lock"), d.status()), ("", LONG));
            }
            over
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn a_long_name_wraps_the_message_to_three_lines_ending_in_an_ellipsis() {
        let nowhere = Path::new("/nonexistent");
        for pct in [100, 125, 150, 175, 200] {
            let ctx = ctx_on(nowhere, "none", pct);
            let lines = wrapped(&message(LONG_NAME), &ctx.text, &ctx.forms());
            assert_eq!(lines.len(), 3, "{pct}%: {lines:?}");
            assert!(lines[2].ends_with("..."), "{pct}%: {lines:?} ends in ...");
            let short = wrapped(&message("VAULT"), &ctx.text, &ctx.forms());
            assert!(!short.concat().contains("..."), "{pct}%: {short:?}");
        }
    }

    /// The box with a long drive name draws its message in three lines above the passphrase.
    #[test]
    fn a_box_with_a_long_name_draws_three_message_lines() {
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::theme_for;
        let nowhere = Path::new("/nonexistent");
        let mut got = Vec::new();
        for (name, theme) in [
            ("classic", theme_for(Interface::Classic)),
            ("blue", theme_for(Interface::Blue)),
            ("glass", theme_for(Interface::Glass)),
        ] {
            for pct in [100, 200] {
                let mut ctx = ctx_on(nowhere, "none", pct);
                ctx.text = std::rc::Rc::new(TextRenderer::load(&theme.fonts));
                ctx.theme = theme.clone();
                let lines = wrapped(&message(LONG_NAME), &ctx.text, &ctx.forms());
                let d = Unlock::new("sdc".into(), Words::drive(LONG_NAME), &lines, None);
                let u = ctx.form_units();
                let (w, h) = (u.len(CLIENT.0), u.len(CLIENT.1));
                for s in [1, 2] {
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    ctx.at_scale(s, |ctx| d.draw(&mut c, ctx));
                    got.push((format!("{name} {pct}% {s}"), reprisekit::pins::hash(&c)));
                }
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/unlock_long.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// A context at `text_size` whose icon theme has the drive icon at 32 and 64 px.
    fn ctx_with_drive_icon(themes: &std::path::Path, text_size: u32) -> Ctx {
        let theme = themes.join("flat");
        let mut index =
            "[Icon Theme]\nName=Flat\nDirectories=32x32/devices,64x64/devices\n".to_string();
        for px in [32, 64] {
            let dir = format!("{px}x{px}/devices");
            index += &format!("\n[{dir}]\nSize={px}\nType=Fixed\n");
            std::fs::create_dir_all(theme.join(&dir)).expect("mkdir");
            let mut c = Canvas::new(px, px);
            c.pixels.fill(0xff00_00ff);
            let png = reprisekit::raster::to_png(&c);
            std::fs::write(theme.join(&dir).join(format!("{ICON_NAME}.png")), png).expect("png");
        }
        std::fs::write(theme.join("index.theme"), index).expect("index");
        ctx_on(themes, "flat", text_size)
    }

    /// A context at `text_size` on icon theme `name` in `themes`.
    fn ctx_on(themes: &std::path::Path, name: &str, text_size: u32) -> Ctx {
        use reprisekit::icontheme::{IconCache, IconTheme};
        let fonts = Theme::default().fonts;
        Ctx::new(
            Theme::default(),
            std::rc::Rc::new(TextRenderer::load(&fonts)),
            IconCache::new(IconTheme::load(name, &[themes.to_path_buf()])),
            crate::Waker::noop(),
        )
        .with_size(CLIENT)
        .with_text_size(text_size)
    }

    fn icon_size(d: &Unlock) -> Option<(u32, u32)> {
        match d.form.item("icon").map(|i| &i.control) {
            Some(Control::Picture {
                canvas: Some(c), ..
            }) => Some((c.width, c.height)),
            _ => None,
        }
    }

    #[test]
    fn the_drive_icon_grows_with_the_text_size() {
        let themes = tempfile::tempdir().expect("tempdir");
        let mut ctx = ctx_with_drive_icon(themes.path(), 100);
        let mut d = Unlock::open("sdc".into(), "VAULT", &mut ctx);
        assert_eq!(icon_size(&d), Some((32, 32)), "32 px at 100%");

        ctx.text_size = 200;
        d.input(Event::Resized, &mut ctx);
        assert_eq!(icon_size(&d), Some((64, 64)), "64 px once the text doubles");

        let fresh = Unlock::open("sdc".into(), "VAULT", &mut ctx);
        assert_eq!(
            icon_size(&fresh),
            Some((64, 64)),
            "64 px when opened at 200%"
        );
    }

    #[test]
    fn a_text_size_change_sizes_the_message_rect_to_its_new_lines() {
        let nowhere = Path::new("/nonexistent");
        let mut ctx = ctx_on(nowhere, "none", 100);
        let mut d = Unlock::new("sdc".into(), Words::drive(LONG_NAME), &["".into()], None);
        let height = |d: &Unlock| d.form.item("message").map(|i| i.rect.height);
        assert_eq!(height(&d), Some(LINE_H), "one line before the rewrap");

        d.input(Event::Resized, &mut ctx);
        assert_eq!(height(&d), Some(3 * LINE_H), "three lines after it");
    }

    /// A context whose icon theme's drive icon is the scalable `svg`.
    fn ctx_with_svg_drive(themes: &std::path::Path, svg: &str) -> Ctx {
        let dir = themes.join("svg/scalable/devices");
        std::fs::create_dir_all(&dir).expect("mkdir");
        let index = "[Icon Theme]\nName=svg\nDirectories=scalable/devices\n\n[scalable/devices]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n";
        std::fs::write(themes.join("svg/index.theme"), index).expect("index");
        std::fs::write(dir.join(format!("{ICON_NAME}.svg")), svg).expect("svg");
        ctx_on(themes, "svg", 100)
    }

    fn icon_mid(d: &Unlock) -> Option<u32> {
        match d.form.item("icon").map(|i| &i.control) {
            Some(Control::Picture {
                canvas: Some(c), ..
            }) => Some(c.get(c.width as i32 / 2, c.height as i32 / 2)),
            _ => None,
        }
    }

    /// A cold SVG drive icon wears a blank stand-in, then the icon once it lands off the loop; one
    /// that decodes at no size leaves the box without an icon.
    #[test]
    fn a_cold_drive_icon_lands_and_a_broken_one_leaves_none() {
        let themes = tempfile::tempdir().expect("tempdir");
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"#2040c0\"/></svg>";
        let mut ctx = ctx_with_svg_drive(themes.path(), svg);
        let mut d = Unlock::open("sdc".into(), "VAULT", &mut ctx);
        assert_eq!(icon_mid(&d), Some(0), "a blank stand-in");
        assert!(!d.land_icon(&mut ctx), "nothing landed before a decode");
        crate::iconjobs::decode_now(&mut ctx.icons);
        assert!(d.land_icon(&mut ctx));
        assert_eq!(icon_mid(&d), Some(0xff20_40c0));

        let broken = tempfile::tempdir().expect("tempdir");
        let mut ctx = ctx_with_svg_drive(broken.path(), "<svg");
        let mut d = Unlock::open("sdc".into(), "VAULT", &mut ctx);
        assert_eq!(icon_mid(&d), Some(0), "a blank stand-in");
        crate::iconjobs::decode_now(&mut ctx.icons);
        assert!(d.land_icon(&mut ctx));
        assert_eq!(icon_mid(&d), None, "no icon");
    }

    /// Under Glass the box, drawn as its window draws it, holds OK and Cancel on a band under a
    /// rule, its fields and status line on the window colour above, at 100% and 200% text;
    /// Classic and Blue keep one face. The confirm box's band moves down with it.
    #[test]
    fn under_glass_the_buttons_sit_on_a_band() {
        use reprisekit::glass::{Mode, Settings};
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::{theme_for, theme_with};
        let dark = Settings {
            mode: Mode::Dark,
            ..Settings::default()
        };
        let themes = [
            ("glass", theme_for(Interface::Glass)),
            (
                "glass dark",
                theme_with(Interface::Glass, Default::default(), false, &dark),
            ),
            ("classic", theme_for(Interface::Classic)),
            ("blue", theme_for(Interface::Blue)),
        ];
        let confirm = Words {
            confirm: Some(Confirm {
                label: "Confirm:".into(),
                mismatch: String::new(),
            }),
            ..Words::drive("VAULT")
        };
        let nowhere = Path::new("/nonexistent");
        let mut got = Vec::new();
        for (name, theme) in themes {
            for (what, words) in [
                ("drive", Words::drive("VAULT")),
                ("confirm", confirm.clone()),
            ] {
                let dy = if words.confirm.is_some() {
                    CONFIRM_DY
                } else {
                    0
                };
                let mut d = Unlock::new("sdc".into(), words, &[message("VAULT")], None);
                d.fail("The passphrase is not correct.");
                for pct in [100, 200] {
                    let mut ctx = ctx_on(nowhere, "none", pct);
                    ctx.text = std::rc::Rc::new(TextRenderer::load(&theme.fonts));
                    ctx.theme = theme.clone();
                    let u = ctx.form_units();
                    let (w, h) = (u.len(CLIENT.0), u.len(CLIENT.1 + dy));
                    let rule = u.len(BTN_Y + dy - form::BAND_ABOVE);
                    let status = u.rect(Rect::new(LABEL_X, STATUS_Y + dy, MSG_W, LINE_H));
                    assert!(
                        status.bottom() <= rule,
                        "{name} {what} {pct}%: status over the rule"
                    );
                    assert!(
                        rule < u.len(BTN_Y + dy),
                        "{name} {what} {pct}%: rule over OK"
                    );
                    for s in [1, 2] {
                        let tag = format!("{name} {what} {pct}% {s}");
                        let mut c = Canvas::with_scale(w as u32, h as u32, s);
                        ctx.at_scale(s, |ctx| d.draw(&mut c, ctx));
                        got.push((tag.clone(), reprisekit::pins::hash(&c)));
                        let cs = &theme.colors;
                        let at = |y: i32| c.pixels[(y * w * s + 2 * s) as usize];
                        let rule = rule * s;
                        assert_eq!(at(rule + s), cs.button_face.argb(), "{tag}: the band");
                        assert_eq!(at(h * s - 1), cs.button_face.argb(), "{tag}: its foot");
                        match theme.look.style().and_then(|st| st.dialog_band) {
                            Some(ink) => {
                                assert_eq!(at(rule - 1), cs.window.argb(), "{tag}: the content");
                                assert_eq!(at(0), cs.window.argb(), "{tag}: from the top");
                                assert_eq!(at(rule), ink.argb(), "{tag}: the rule");
                            }
                            None => {
                                assert!(!name.starts_with("glass"), "{tag} has a band");
                                for y in [0, rule - 1, rule] {
                                    assert_eq!(at(y), cs.button_face.argb(), "{tag}: one face");
                                }
                            }
                        }
                    }
                }
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/unlock_band.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    /// An armed box with a passphrase typed draws its field and OK greyed until its wait passes,
    /// then as any box does.
    #[test]
    fn an_armed_box_greys_its_field_and_ok_until_its_wait_passes() {
        use reprisekit::interface::Interface;
        use reprisekit::interfaces::theme_for;
        let nowhere = Path::new("/nonexistent");
        let mut got = Vec::new();
        for (name, theme) in [
            ("classic", theme_for(Interface::Classic)),
            ("blue", theme_for(Interface::Blue)),
            ("glass", theme_for(Interface::Glass)),
        ] {
            let words = Words::drive("VAULT");
            let mut d = Unlock::new("sdc".into(), words, &[message("VAULT")], None).armed();
            typed(&mut d, "hunter2");
            let mut ctx = ctx_on(nowhere, "none", 100);
            ctx.text = std::rc::Rc::new(TextRenderer::load(&theme.fonts));
            ctx.theme = theme.clone();
            let u = ctx.form_units();
            let (w, h) = (u.len(CLIENT.0), u.len(CLIENT.1));
            let field = u.rect(Rect::new(FIELD_X, FIELD_Y, FIELD_W, FIELD_H));
            let ok = u.rect(Rect::new(OK_X, BTN_Y, BUTTON_W, BUTTON_H));
            let mut seen = Vec::new();
            for state in ["waiting", "ready"] {
                if state == "ready" {
                    let passed = std::time::Instant::now() + form::CONSENT_ARM;
                    assert!(d.form.consent_settle(passed), "{name}: the box draws again");
                }
                for s in [1, 2] {
                    let mut c = Canvas::with_scale(w as u32, h as u32, s);
                    ctx.at_scale(s, |ctx| d.draw(&mut c, ctx));
                    got.push((format!("{name} {state} {s}"), reprisekit::pins::hash(&c)));
                    let crop = |r: Rect| -> Vec<u32> {
                        (r.y * s..r.bottom() * s)
                            .flat_map(|y| (r.x * s..r.right() * s).map(move |x| (x, y)))
                            .map(|(x, y)| c.pixels[(y * w * s + x) as usize])
                            .collect()
                    };
                    seen.push((crop(field), crop(ok)));
                }
            }
            for i in [0, 1] {
                let (waiting, ready) = (&seen[i], &seen[i + 2]);
                assert_ne!(
                    waiting.0, ready.0,
                    "{name} {i}: the field greys while it waits"
                );
                assert_ne!(waiting.1, ready.1, "{name} {i}: OK greys while it waits");
            }
        }
        let file = reprisekit::crate_dir!().join("tests/pins/unlock_armed.txt");
        reprisekit::pins::check_file(&file, &got);
    }

    #[test]
    fn ok_waits_for_a_passphrase_and_hands_it_over_once() {
        let mut d = Unlock::new(
            "sdc".into(),
            Words::drive("VAULT"),
            &[message("VAULT")],
            None,
        );
        assert!(matches!(d.event(form::Event::Default), Outcome::None));
        typed(&mut d, "hunter2");
        match d.event(form::Event::Default) {
            Outcome::Submit(p) => assert_eq!(p.as_str(), "hunter2"),
            _ => panic!("OK with a passphrase submits it"),
        }
        assert_eq!(d.passphrase(), "", "the field is wiped on submit");
        typed(&mut d, "again");
        assert!(
            matches!(d.event(form::Event::Default), Outcome::None),
            "no second try while the first is out"
        );
    }

    #[test]
    fn an_armed_box_takes_no_key_or_press_until_it_has_been_open_for_its_wait() {
        let mut d = Unlock::new(
            "sdc".into(),
            Words::drive("VAULT"),
            &[message("VAULT")],
            None,
        )
        .armed();
        let now = std::time::Instant::now();
        assert!(!d.form.consent_press(now));
        assert!(!d.form.consent_key(0x61, now));
        assert!(d.form.consent_key(0x62, now + form::CONSENT_ARM));
    }

    #[test]
    fn a_wrong_passphrase_says_so_and_takes_another() {
        let mut d = Unlock::new(
            "sdc".into(),
            Words::drive("VAULT"),
            &[message("VAULT")],
            None,
        );
        typed(&mut d, "nope");
        d.event(form::Event::Default);
        d.fail(&wrong());
        assert_eq!(d.status(), "The passphrase is not correct.");
        typed(&mut d, "right");
        assert!(matches!(d.event(form::Event::Default), Outcome::Submit(_)));
    }

    fn confirming() -> Unlock {
        let words = Words {
            confirm: Some(Confirm {
                label: "Again:".into(),
                mismatch: "They differ.".into(),
            }),
            ..Words::drive("VAULT")
        };
        Unlock::new("a.zip".into(), words, &[message("VAULT")], None)
    }

    fn focus_on(d: &mut Unlock, id: &str) {
        d.form.focus_id(id);
    }

    #[test]
    fn a_confirm_box_waits_for_both_fields_and_refuses_two_that_differ() {
        let mut d = confirming();
        assert_eq!(d.design_size(), CONFIRM_CLIENT);
        typed(&mut d, "hunter2");
        assert!(
            matches!(d.event(form::Event::Default), Outcome::None),
            "OK waits for the confirm field"
        );
        focus_on(&mut d, "confirm");
        typed(&mut d, "hunter3");
        assert!(
            matches!(d.event(form::Event::Default), Outcome::Redraw),
            "two that differ are not handed over"
        );
        assert_eq!(d.status(), "They differ.");
        assert_eq!(
            (d.passphrase(), d.form.edit_text("confirm")),
            ("", ""),
            "both fields are wiped"
        );
        assert_eq!(d.form.focus(), d.form.index_of("passphrase"));
        typed(&mut d, "hunter2");
        focus_on(&mut d, "confirm");
        typed(&mut d, "hunter2");
        match d.event(form::Event::Default) {
            Outcome::Submit(p) => assert_eq!(p.as_str(), "hunter2"),
            _ => panic!("two that match are handed over"),
        }
        assert_eq!((d.passphrase(), d.form.edit_text("confirm")), ("", ""));
    }

    #[test]
    fn cancel_and_the_close_box_wipe_both_fields() {
        for close in [false, true] {
            let mut d = confirming();
            typed(&mut d, "hunter2");
            focus_on(&mut d, "confirm");
            typed(&mut d, "hunter2");
            let out = match close {
                true => d.input(
                    Event::CloseRequest,
                    &mut ctx_on(Path::new("/nowhere"), "x", 100),
                ),
                false => d.event(form::Event::Cancel),
            };
            assert!(matches!(out, Outcome::Cancel));
            assert_eq!(
                (d.passphrase(), d.form.edit_text("confirm")),
                ("", ""),
                "close={close} wipes both fields"
            );
        }
    }

    #[test]
    fn a_refused_passphrase_reads_as_wrong_and_other_failures_as_given() {
        let failed = |message| {
            let name = "org.freedesktop.UDisks2.Error.Failed";
            failure(&reprisefs::udisks::classify(name, message))
        };
        assert_eq!(
            failed("Error unlocking /dev/sdc: Failed to activate device: Operation not permitted"),
            "The passphrase is not correct."
        );
        assert_eq!(failed("Device /dev/sdc is busy"), "Device /dev/sdc is busy");
    }

    #[test]
    fn the_message_names_the_drive() {
        assert_eq!(
            message("VAULT"),
            "'VAULT' is encrypted. Type its passphrase to unlock it."
        );
    }
}
