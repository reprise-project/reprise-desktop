//! The Options property sheet, its profile form and its Font box.

use repriseapp::fontdlg::{Outcome as FontOutcome, Sample, outcome};
use repriseapp::oneshot::NoticeBox;
use reprisekit::controls::fontdlg;
use reprisekit::controls::form::{self, Control, Form, Item};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::controls::updown::UpDown;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::trackbar::{self, TrackBar};
use reprisekit::{kit_tr, tr};

use crate::schemes;
use crate::settings::{Change, Cursor, Profile, SCROLLBACK_MAX, Settings, TabPosition};

pub const CLIENT: (i32, i32) = (398, 317);
pub const PROFILE_CLIENT: (i32, i32) = (300, 112);

fn tabs() -> [String; 3] {
    [
        tr!("tab-general"),
        tr!("tab-appearance"),
        tr!("tab-profiles"),
    ]
}
const GENERAL: usize = 0;
const APPEARANCE: usize = 1;
const PROFILES: usize = 2;

const SCROLLBACK: (i32, i32) = (0, SCROLLBACK_MAX as i32);
/// The tab position combo's rows, in [`TabPosition`] order.
const TAB_POSITIONS: [(fn() -> String, TabPosition); 2] = [
    (|| tr!("tabs-below"), TabPosition::Below),
    (|| tr!("tabs-caption"), TabPosition::Caption),
];
/// The trackbar's first position is this opacity, in percent.
const OPACITY_MIN: usize = 10;
const OPACITY_STEPS: usize = 91;

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    Redraw,
    Apply(Change),
    ApplyAndClose(Change),
    Close,
}

pub struct Options {
    pub sheet: PropSheet,
    pub editing: Option<ProfileForm>,
    pub font_box: Option<FontBox>,
    pub told: NoticeBox,
    applied: Settings,
    profiles: Vec<Profile>,
    /// The family as the settings name it; empty for [`Options::default_face`].
    font: String,
    /// Points.
    size: u32,
    default_face: String,
}

pub struct FontBox {
    pub form: Form,
    pub sample: Sample,
}

pub struct ProfileForm {
    pub form: Form,
    /// The profile being edited; none for a new one.
    at: Option<usize>,
}

impl Options {
    /// The sheet or the dialog open over it.
    pub fn front(&self) -> repriseapp::WinId {
        match (&self.font_box, &self.editing) {
            (Some(_), _) => crate::FONT,
            (None, Some(_)) => crate::PROFILE,
            (None, None) => crate::OPTIONS,
        }
    }

    /// The sheet on `s`; an empty family shows as `default_face`.
    pub fn new(s: &Settings, default_face: &str) -> Options {
        let pages = vec![
            general_page(s),
            appearance_page(s),
            profiles_page(&s.profiles),
        ];
        let mut o = Options {
            sheet: PropSheet::new(&tabs().each_ref().map(String::as_str), pages, CLIENT),
            editing: None,
            font_box: None,
            told: NoticeBox::new(crate::OPTIONS.named_in("told")).over(crate::OPTIONS),
            applied: s.clone(),
            profiles: s.profiles.clone(),
            font: s.font.clone(),
            size: s.size,
            default_face: default_face.to_owned(),
        };
        o.show_opacity();
        o.show_font();
        o.show_profiles();
        o.applied = o.settings();
        o.sheet.set_apply_enabled(false);
        o
    }

    pub fn settings(&self) -> Settings {
        let general = &self.sheet.pages[GENERAL];
        let look = &self.sheet.pages[APPEARANCE];
        let cursor = if general.checked("bar") == Some(true) {
            Cursor::Bar
        } else if general.checked("underline") == Some(true) {
            Cursor::Underline
        } else {
            Cursor::Block
        };
        let scheme = look.combo_selected("scheme").unwrap_or(0);
        let tabs = general.combo_selected("tab_position").unwrap_or(0);
        Settings {
            shell: edit_text(general, "shell"),
            tab_position: TAB_POSITIONS[tabs.min(TAB_POSITIONS.len() - 1)].1,
            cursor,
            blink: general.checked("blink").unwrap_or(true),
            scrollback: number(general, "scrollback") as usize,
            confirm_multiline_paste: general.checked("confirm_paste").unwrap_or(true),
            font: self.font.clone(),
            size: self.size,
            scheme: schemes::NAMES[scheme.min(schemes::NAMES.len() - 1)]
                .0
                .into(),
            see_through: look.checked("see_through").unwrap_or(false),
            opacity: (look.track_pos("opacity").unwrap_or(70) + OPACITY_MIN) as u8,
            profiles: self.profiles.clone(),
        }
    }

    pub fn dirty(&self) -> bool {
        self.settings() != self.applied
    }

    pub fn event(&mut self, ev: propsheet::Event) -> Outcome {
        match ev {
            propsheet::Event::None
            | propsheet::Event::Link(_)
            | propsheet::Event::Search
            | propsheet::Event::Row => Outcome::None,
            propsheet::Event::Redraw => Outcome::Redraw,
            propsheet::Event::Page(_, ev) => {
                self.page_event(ev);
                self.sheet.set_apply_enabled(self.dirty());
                Outcome::Redraw
            }
            propsheet::Event::Apply if self.dirty() => Outcome::Apply(self.change()),
            propsheet::Event::Apply => Outcome::Redraw,
            propsheet::Event::Ok if self.dirty() => Outcome::ApplyAndClose(self.change()),
            propsheet::Event::Ok | propsheet::Event::Cancel => Outcome::Close,
        }
    }

    /// Shows the shell field under a box that says why it cannot be saved.
    pub fn refuse_shell(&mut self, why: String, icon: Canvas) {
        self.sheet.open_tab(GENERAL);
        self.sheet.pages[GENERAL].focus_id("shell");
        self.told.show(&tr!("options-title"), why, Some(icon));
    }

    /// The fields now are the saved settings: Apply greys until the next change.
    fn change(&mut self) -> Change {
        let want = self.settings();
        let shown = std::mem::replace(&mut self.applied, want.clone());
        self.sheet.set_apply_enabled(false);
        Change::new(shown, want)
    }

    fn page_event(&mut self, ev: form::Event) {
        match ev {
            form::Event::Changed("see_through" | "opacity") => self.show_opacity(),
            form::Event::Changed("profiles") => self.show_profiles(),
            form::Event::Pressed("font") => self.open_font_box(),
            form::Event::Pressed("add") => {
                self.editing = Some(ProfileForm::new(None, &Profile::default()));
            }
            form::Event::Pressed("edit") => {
                if let Some(i) = self.picked() {
                    self.editing = Some(ProfileForm::new(Some(i), &self.profiles[i]));
                }
            }
            form::Event::Pressed("remove") => {
                if let Some(i) = self.picked() {
                    self.profiles.remove(i);
                    self.show_profiles();
                }
            }
            _ => {}
        }
    }

    /// A finished form closes.
    pub fn profile_event(&mut self, ev: form::Event) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        match ev {
            form::Event::Pressed("ok") | form::Event::Default if editing.valid() => {
                let profile = editing.profile();
                match editing.at {
                    Some(i) => self.profiles[i] = profile,
                    None => self.profiles.push(profile),
                }
                self.editing = None;
                self.show_profiles();
                self.sheet.set_apply_enabled(self.dirty());
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => self.editing = None,
            _ => editing.refresh(),
        }
    }

    fn face(&self) -> &str {
        match self.font.is_empty() {
            true => &self.default_face,
            false => &self.font,
        }
    }

    /// Lists the current face too when it is not flagged fixed-pitch or no longer installed, so
    /// OK on it unchanged still has a row to take.
    fn open_font_box(&mut self) {
        let face = self.face().to_owned();
        let mut families = reprisekit::text::monospace_families();
        if !families.contains(&face) {
            families.push(face.clone());
            families.sort_by_cached_key(|n| (n.to_lowercase(), n.clone()));
        }
        self.font_box = Some(FontBox {
            form: fontdlg::size_form(&families, &face, self.size),
            sample: Sample::new(&face),
        });
    }

    /// A size it cannot read selects the size field again. True when the box changed or closed.
    pub fn font_event(&mut self, ev: form::Event) -> bool {
        let Some(b) = &mut self.font_box else {
            return false;
        };
        match outcome(&mut b.form, &mut b.sample, ev) {
            FontOutcome::None => false,
            FontOutcome::Redraw | FontOutcome::BadSize => true,
            FontOutcome::Cancel => {
                self.font_box = None;
                true
            }
            FontOutcome::Accept => {
                let pick = fontdlg::pick(&b.form);
                if let Some(pick) = pick {
                    // `load_font` may draw an empty family monochrome but a named one always
                    // antialiased, so only an applied empty family stays empty.
                    let keep_empty = self.applied.font.is_empty();
                    self.font = match keep_empty && pick.family == self.default_face {
                        true => String::new(),
                        false => pick.family,
                    };
                    self.size = pick.size.clamp(crate::SIZE_PT.0, crate::SIZE_PT.1);
                }
                self.font_box = None;
                self.show_font();
                self.sheet.set_apply_enabled(self.dirty());
                true
            }
        }
    }

    fn show_font(&mut self) {
        let line = tr!(
            "font-current",
            family = self.face().to_owned(),
            size = i64::from(self.size)
        );
        self.sheet.pages[APPEARANCE].set_text("font_value", &line);
    }

    fn picked(&self) -> Option<usize> {
        match self.sheet.pages[PROFILES]
            .item("profiles")
            .map(|i| &i.control)
        {
            Some(Control::ListBox { list, .. }) => list.selected,
            _ => None,
        }
    }

    fn show_opacity(&mut self) {
        let page = &mut self.sheet.pages[APPEARANCE];
        let on = page.checked("see_through").unwrap_or(false);
        let pct = page.track_pos("opacity").unwrap_or(0) + OPACITY_MIN;
        page.set_text("opacity_pct", &tr!("opacity-percent", percent = pct as i64));
        for id in ["opacity_label", "opacity", "opacity_pct"] {
            page.set_enabled(id, on);
        }
    }

    fn show_profiles(&mut self) {
        let lines: Vec<String> = self.profiles.iter().map(profile_line).collect();
        let page = &mut self.sheet.pages[PROFILES];
        if let Some(Control::ListBox { list, .. }) =
            page.item_mut("profiles").map(|i| &mut i.control)
        {
            list.items = lines;
            list.selected = list.selected.filter(|&i| i < list.items.len());
            list.top = list.top.min(list.items.len().saturating_sub(1));
        }
        let picked = self.picked().is_some();
        let page = &mut self.sheet.pages[PROFILES];
        page.set_enabled("edit", picked);
        page.set_enabled("remove", picked);
    }
}

impl ProfileForm {
    fn new(at: Option<usize>, p: &Profile) -> ProfileForm {
        let mut f = ProfileForm {
            form: Form::new(vec![
                Item::label(
                    "name_label",
                    Rect::new(12, 16, 60, 13),
                    &tr!("profile-name"),
                ),
                Item::edit("name", Rect::new(76, 12, 212, 21), &p.name, true),
                Item::label(
                    "command_label",
                    Rect::new(12, 46, 60, 13),
                    &tr!("profile-command"),
                ),
                Item::edit("command", Rect::new(76, 42, 212, 21), &p.command, true),
                Item::button(
                    "ok",
                    Rect::new(132, 80, 75, 23),
                    &kit_tr!("ok"),
                    false,
                    true,
                ),
                Item::button(
                    "cancel",
                    Rect::new(213, 80, 75, 23),
                    &kit_tr!("cancel"),
                    true,
                    false,
                ),
            ]),
            at,
        };
        f.refresh();
        f
    }

    fn profile(&self) -> Profile {
        Profile {
            name: edit_text(&self.form, "name"),
            command: edit_text(&self.form, "command"),
        }
    }

    fn valid(&self) -> bool {
        let p = self.profile();
        !p.name.is_empty() && !p.command.is_empty()
    }

    /// OK waits for both fields.
    fn refresh(&mut self) {
        let valid = self.valid();
        self.form.set_enabled("ok", valid);
    }
}

fn profile_line(p: &Profile) -> String {
    format!("{}  ({})", p.name, p.command)
}

fn edit_text(page: &Form, id: &str) -> String {
    page.edit_text(id).trim().to_owned()
}

fn number(page: &Form, id: &str) -> i32 {
    match page.item(id).map(|i| &i.control) {
        Some(Control::UpDown(u)) => u.value(),
        _ => 0,
    }
}

fn spin(id: &'static str, rect: Rect, value: i32, (lo, hi): (i32, i32)) -> Item {
    Item::new(
        id,
        rect,
        Control::UpDown(UpDown::new(value.clamp(lo, hi), lo, hi).with_buddy()),
    )
}

fn general_page(s: &Settings) -> Form {
    let positions: Vec<String> = TAB_POSITIONS.iter().map(|p| (p.0)()).collect();
    let positions: Vec<&str> = positions.iter().map(String::as_str).collect();
    let mut tabs = Item::combo("tab_position", 140, 236, 160, &positions, positions.len());
    if let Control::Combo(c) = &mut tabs.control {
        c.selected = TAB_POSITIONS
            .iter()
            .position(|p| p.1 == s.tab_position)
            .unwrap_or(0);
    }
    Form::new(vec![
        Item::label(
            "shell_label",
            Rect::new(16, 40, 366, 13),
            &tr!("shell-label"),
        ),
        Item::edit("shell", Rect::new(16, 56, 366, 21), &s.shell, true),
        Item::group(
            "cursor_group",
            Rect::new(16, 90, 366, 52),
            &tr!("cursor-group"),
        ),
        Item::radio("block", 30, 110, &tr!("cursor-block"), "cursor")
            .checked(s.cursor == Cursor::Block),
        Item::radio("bar", 140, 110, &tr!("cursor-bar"), "cursor").checked(s.cursor == Cursor::Bar),
        Item::radio("underline", 250, 110, &tr!("cursor-underline"), "cursor")
            .checked(s.cursor == Cursor::Underline),
        Item::check("blink", 16, 156, &tr!("blink")).checked(s.blink),
        Item::check("confirm_paste", 200, 156, &tr!("confirm-paste"))
            .checked(s.confirm_multiline_paste),
        Item::label(
            "scrollback_label",
            Rect::new(16, 186, 200, 13),
            &tr!("scrollback"),
        ),
        spin(
            "scrollback",
            Rect::new(16, 202, 90, 21),
            s.scrollback.min(SCROLLBACK.1 as usize) as i32,
            SCROLLBACK,
        ),
        Item::label(
            "tab_position_label",
            Rect::new(16, 240, 120, 13),
            &tr!("tabs-position"),
        ),
        tabs,
    ])
}

fn appearance_page(s: &Settings) -> Form {
    let labels: Vec<String> = schemes::NAMES.iter().map(|n| (n.1)()).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut items = vec![
        Item::label("font_label", Rect::new(16, 40, 250, 13), &tr!("font-label")),
        Item::label("font_value", Rect::new(16, 61, 270, 13), ""),
        Item::button_at("font", 298, 56, 84, &tr!("font-button"), true),
        Item::label(
            "scheme_label",
            Rect::new(16, 92, 250, 13),
            &tr!("scheme-label"),
        ),
        Item::combo("scheme", 16, 108, 200, &labels, labels.len()),
        Item::group(
            "background",
            Rect::new(16, 146, 366, 96),
            &tr!("background-group"),
        ),
        Item::check("see_through", 30, 168, &tr!("see-through")).checked(s.see_through),
        Item::label("opacity_label", Rect::new(30, 200, 56, 13), &tr!("opacity")),
        Item::new(
            "opacity",
            Rect::new(88, 192, 230, trackbar::HEIGHT),
            Control::TrackBar(opacity_bar(s.opacity)),
        )
        .valued_by("opacity_pct"),
        Item::label("opacity_pct", Rect::new(326, 200, 44, 13), ""),
    ];
    if let Some(Item {
        control: Control::Combo(c),
        ..
    }) = items.iter_mut().find(|i| i.id == "scheme")
    {
        c.selected = schemes::NAMES
            .iter()
            .position(|n| n.0 == s.scheme)
            .unwrap_or(0);
    }
    Form::new(items)
}

fn opacity_bar(opacity: u8) -> TrackBar {
    let mut bar = TrackBar::new(
        usize::from(opacity).saturating_sub(OPACITY_MIN),
        OPACITY_STEPS,
    );
    bar.page = 10;
    bar.tick_every = 10;
    bar
}

fn profiles_page(profiles: &[Profile]) -> Form {
    let lines = profiles.iter().map(profile_line).collect();
    Form::new(vec![
        Item::label(
            "profiles_label",
            Rect::new(16, 40, 366, 13),
            &tr!("profiles-intro"),
        ),
        Item::new(
            "profiles",
            Rect::new(16, 62, 270, 180),
            Control::ListBox {
                list: reprisekit::controls::listbox::ListBox::new(lines, None),
                icons: Vec::new(),
            },
        ),
        Item::button_at("add", 298, 62, 84, &tr!("profile-add"), true),
        Item::button_at("edit", 298, 92, 84, &tr!("profile-edit"), false),
        Item::button_at("remove", 298, 122, 84, &tr!("profile-remove"), false),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::textedit::TextEdit;

    const FACE: &str = "Lucida Console";

    fn typed(form: &mut Form, id: &str, text: &str) {
        if let Some(Control::Edit { edit, .. }) = form.item_mut(id).map(|i| &mut i.control) {
            *edit = TextEdit::new(text, false);
        }
    }

    fn changed(o: &mut Options, page: usize, id: &'static str) -> Outcome {
        o.event(propsheet::Event::Page(page, form::Event::Changed(id)))
    }

    fn pressed(o: &mut Options, id: &'static str) {
        o.event(propsheet::Event::Page(PROFILES, form::Event::Pressed(id)));
    }

    #[test]
    fn the_profiles_intro_names_the_new_tab_button() {
        assert!(tr!("profiles-intro").contains(&*tr!("new-tab")));
    }

    #[test]
    fn every_control_on_every_page_has_a_name() {
        let mut o = Options::new(&Settings::default(), FACE);
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        assert_eq!(
            o.sheet.unnamed(&text, theme.fonts.size_px),
            Vec::<String>::new()
        );
    }

    #[test]
    fn every_control_in_the_profile_editor_has_a_name() {
        let mut o = Options::new(&Settings::default(), FACE);
        pressed(&mut o, "add");
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let form = &o.editing.as_ref().expect("the editor").form;
        form.drawn_with(&theme.paint());
        let mut tree = reprisekit::access::Tree::window("Profile", (400, 300));
        form.access(
            &mut tree,
            reprisekit::access::ROOT,
            &text,
            theme.fonts.size_px,
        );
        assert_eq!(tree.unnamed(), Vec::<String>::new());
    }

    fn pick(o: &mut Options, i: usize) {
        if let Some(Control::ListBox { list, .. }) = o.sheet.pages[PROFILES]
            .item_mut("profiles")
            .map(|i| &mut i.control)
        {
            list.selected = Some(i);
        }
        changed(o, PROFILES, "profiles");
    }

    fn other() -> Settings {
        Settings {
            shell: "/bin/zsh".into(),
            tab_position: TabPosition::Caption,
            cursor: Cursor::Underline,
            blink: false,
            scrollback: 2500,
            confirm_multiline_paste: false,
            font: "Iosevka".into(),
            size: 13,
            scheme: "dark".into(),
            see_through: true,
            opacity: 35,
            profiles: vec![Profile {
                name: "Top".into(),
                command: "htop".into(),
            }],
        }
    }

    #[test]
    fn the_fields_read_back_the_settings_they_were_built_from() {
        for s in [Settings::default(), other()] {
            assert_eq!(Options::new(&s, FACE).settings(), s);
        }
    }

    fn font_line(o: &Options) -> String {
        match &o.sheet.pages[APPEARANCE]
            .item("font_value")
            .unwrap()
            .control
        {
            Control::Label { text, .. } => text.clone(),
            _ => String::new(),
        }
    }

    #[test]
    fn the_font_line_names_the_face_an_empty_family_draws_in() {
        let o = Options::new(&Settings::default(), FACE);
        assert_eq!(font_line(&o), "Lucida Console, 10 pt");
        assert_eq!(font_line(&Options::new(&other(), FACE)), "Iosevka, 13 pt");
    }

    #[test]
    fn the_font_box_opens_on_the_settings_and_ok_takes_its_pick() {
        let mut o = Options::new(&Settings::default(), FACE);
        o.event(propsheet::Event::Page(
            APPEARANCE,
            form::Event::Pressed("font"),
        ));
        let b = o.font_box.as_mut().expect("Font... opens the Font box");
        assert!(
            b.form.item(fontdlg::STYLE).is_none(),
            "a terminal sets no style"
        );
        assert_eq!(b.form.edit_text(fontdlg::SIZE), "10", "the size in points");
        assert_eq!(b.form.edit_text(fontdlg::FAMILY), FACE);
        let families = vec!["DejaVu Sans Mono".to_string(), FACE.to_string()];
        b.form = fontdlg::size_form(&families, "DejaVu Sans Mono", 14);
        assert!(o.font_event(form::Event::Pressed(fontdlg::OK)));
        assert!(o.font_box.is_none());
        assert_eq!(font_line(&o), "DejaVu Sans Mono, 14 pt");
        let s = o.settings();
        assert_eq!((s.font.as_str(), s.size), ("DejaVu Sans Mono", 14));
        assert!(o.dirty());

        o.event(propsheet::Event::Page(
            APPEARANCE,
            form::Event::Pressed("font"),
        ));
        o.font_box.as_mut().unwrap().form = fontdlg::size_form(&families, FACE, 10);
        o.font_event(form::Event::Default);
        assert_eq!(
            o.settings().font,
            "",
            "the face an empty family draws in is kept as empty"
        );
        assert!(!o.dirty());

        o.event(propsheet::Event::Page(
            APPEARANCE,
            form::Event::Pressed("font"),
        ));
        o.font_box.as_mut().unwrap().form = fontdlg::size_form(&families, FACE, 300);
        o.font_event(form::Event::Default);
        assert_eq!(
            o.settings().size,
            crate::SIZE_PT.1,
            "a size past the largest is cut to it"
        );

        o.event(propsheet::Event::Page(
            APPEARANCE,
            form::Event::Pressed("font"),
        ));
        assert!(o.font_event(form::Event::Cancel));
        assert!(o.font_box.is_none());
        assert_eq!(
            o.settings().size,
            crate::SIZE_PT.1,
            "Cancel changes nothing"
        );
    }

    fn ok_on_the_font_box_unchanged(o: &mut Options) {
        o.event(propsheet::Event::Page(
            APPEARANCE,
            form::Event::Pressed("font"),
        ));
        assert!(o.font_event(form::Event::Pressed(fontdlg::OK)));
    }

    #[test]
    fn ok_unchanged_takes_a_face_the_fixed_pitch_list_lacks() {
        let face = "Not An Installed Face Mono";
        let mut o = Options::new(
            &Settings {
                font: face.into(),
                ..Settings::default()
            },
            FACE,
        );
        ok_on_the_font_box_unchanged(&mut o);
        assert!(o.font_box.is_none(), "OK closes the box");
        assert_eq!(o.settings().font, face);
        assert!(!o.dirty());
    }

    #[test]
    fn ok_unchanged_keeps_a_named_default_face_named() {
        let mut o = Options::new(
            &Settings {
                font: FACE.into(),
                ..Settings::default()
            },
            FACE,
        );
        ok_on_the_font_box_unchanged(&mut o);
        assert_eq!(o.settings().font, FACE);
        assert!(!o.dirty());
    }

    #[test]
    fn the_pages_and_the_profile_form_fit_their_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let o = Options::new(&other(), FACE);
            let sheet = o.sheet;
            let mut forms: Vec<_> = sheet.tabs.labels.into_iter().zip(sheet.pages).collect();
            forms.push((
                "Profile".into(),
                ProfileForm::new(None, &Profile::default()).form,
            ));
            forms
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn apply_wakes_on_a_change_and_greys_after() {
        let mut o = Options::new(&Settings::default(), FACE);
        assert_eq!(
            o.event(propsheet::Event::Ok),
            Outcome::Close,
            "nothing changed"
        );
        o.sheet.pages[GENERAL].set_check("blink", false);
        changed(&mut o, GENERAL, "blink");
        assert!(o.dirty());
        let want = Settings {
            blink: false,
            ..Settings::default()
        };
        assert_eq!(
            o.event(propsheet::Event::Apply),
            Outcome::Apply(Change::new(Settings::default(), want.clone()))
        );
        assert!(!o.dirty(), "the applied settings are the new baseline");
        o.sheet.pages[APPEARANCE].set_combo("scheme", 1);
        changed(&mut o, APPEARANCE, "scheme");
        assert_eq!(
            o.event(propsheet::Event::Ok),
            Outcome::ApplyAndClose(Change::new(
                want.clone(),
                Settings {
                    scheme: "light".into(),
                    ..want
                }
            ))
        );
        assert_eq!(o.event(propsheet::Event::Cancel), Outcome::Close);
    }

    #[test]
    fn opacity_follows_the_see_through_check_box() {
        let mut o = Options::new(&Settings::default(), FACE);
        let page = &o.sheet.pages[APPEARANCE];
        assert!(
            matches!(&page.item("opacity").unwrap().control, Control::TrackBar(t) if !t.enabled)
        );
        o.sheet.pages[APPEARANCE].set_check("see_through", true);
        changed(&mut o, APPEARANCE, "see_through");
        o.sheet.pages[APPEARANCE].set_track("opacity", 40);
        changed(&mut o, APPEARANCE, "opacity");
        let page = &o.sheet.pages[APPEARANCE];
        assert!(
            matches!(&page.item("opacity").unwrap().control, Control::TrackBar(t) if t.enabled)
        );
        assert!(
            matches!(&page.item("opacity_pct").unwrap().control, Control::Label { text, .. } if text == "50%")
        );
        assert_eq!(o.settings().opacity, 50);
    }

    #[test]
    fn profiles_are_added_edited_and_removed() {
        let mut o = Options::new(&Settings::default(), FACE);
        pressed(&mut o, "add");
        let f = o.editing.as_mut().expect("the form opens");
        typed(&mut f.form, "name", "Top");
        o.profile_event(form::Event::Changed("name"));
        let ok = o.editing.as_ref().unwrap().form.item("ok").unwrap();
        assert!(
            matches!(&ok.control, Control::Button { enabled: false, .. }),
            "OK waits for the command"
        );
        o.profile_event(form::Event::Default);
        assert!(o.editing.is_some(), "an incomplete profile is not taken");
        typed(&mut o.editing.as_mut().unwrap().form, "command", "htop");
        o.profile_event(form::Event::Changed("command"));
        o.profile_event(form::Event::Pressed("ok"));
        assert!(o.editing.is_none());
        assert_eq!(
            o.settings().profiles,
            vec![Profile {
                name: "Top".into(),
                command: "htop".into()
            }]
        );
        assert!(o.dirty());

        pick(&mut o, 0);
        pressed(&mut o, "edit");
        typed(&mut o.editing.as_mut().unwrap().form, "command", "btop");
        o.profile_event(form::Event::Changed("command"));
        o.profile_event(form::Event::Pressed("ok"));
        assert_eq!(o.settings().profiles[0].command, "btop");

        pressed(&mut o, "add");
        o.profile_event(form::Event::Pressed("cancel"));
        assert_eq!(o.settings().profiles.len(), 1, "Cancel adds nothing");

        pressed(&mut o, "remove");
        assert!(o.settings().profiles.is_empty());
        assert!(!o.dirty(), "back to what was applied");
    }

    #[test]
    fn edit_and_remove_need_a_pick() {
        let mut o = Options::new(&other(), FACE);
        let enabled = |o: &Options, id| {
            matches!(
                o.sheet.pages[PROFILES].item(id).unwrap().control,
                Control::Button { enabled: true, .. }
            )
        };
        assert!(!enabled(&o, "edit") && !enabled(&o, "remove"));
        pick(&mut o, 0);
        assert!(enabled(&o, "edit") && enabled(&o, "remove"));
    }

    /// Writes target/terminal-options-preview.png (the three pages side by side) for a visual check.
    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_sheet() {
        use reprisekit::raster::Canvas;
        use reprisekit::text::TextRenderer;
        use reprisekit::theme::{FontConfig, Theme};
        let theme = Theme {
            access_keys: true,
            ..Theme::default()
        };
        let text = TextRenderer::load(&FontConfig::default());
        let mut o = Options::new(&other(), FACE);
        let (w, h) = CLIENT;
        let mut out = Canvas::new(3 * w as u32, h as u32);
        for tab in 0..3 {
            o.sheet.tabs.open = tab;
            let mut c = Canvas::new(w as u32, h as u32);
            c.fill_rect(c.bounds(), theme.colors.button_face);
            propsheet::draw(&mut c, &text, &theme.paint(), &o.sheet, false, 11);
            out.blit_canvas(tab as i32 * w, 0, &c);
        }
        reprisekit::raster::write_preview(&out, "terminal-options-preview.png");
    }

    #[test]
    fn a_fresh_sheet_with_an_out_of_range_value_is_clean() {
        let o = Options::new(
            &Settings {
                size: 500,
                scrollback: 9_999_999,
                ..Settings::default()
            },
            FACE,
        );
        assert!(!o.dirty());
    }
}
