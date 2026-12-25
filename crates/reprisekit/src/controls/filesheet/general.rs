use super::{
    ADVANCED, ALLOW_GROUP, ALLOW_INSIDE, ALLOW_OTHERS, APP_ICON_PX, APP_ICON_X, APP_NAME_X, CHANGE,
    CHECK_DY, CHECK_PITCH, CHECK_X, CHOICE_NOTES, COUNT, Choice, ChoiceFacts, EXECUTABLE, FIELD,
    FIELD_TO_SEP, FILE_ADVANCED_RIGHT, FILE_HIDDEN_X, Facts, Fixed, HIDDEN, HIDDEN_NOTE, ICON_PX,
    ICON_Y, LABEL_X, NAME, PAGE_BOTTOM, READ_ONLY, RIGHTS, ROW_BUTTON_DY, ROW_BUTTON_RIGHT,
    ROW_BUTTON_W, ROW_PITCH, RightsFacts, SEP_IDS, SEP_RIGHT, SEP_TO_ROW, SET_SHEET_H, SetFacts,
    Subject, TAIL_INLINE, TAIL_STACKED, button, check_enabled, name_edit, sep, tick,
};
use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, CheckState, LINE_H};
use crate::controls::form::{Form, Item};
use crate::raster::{Canvas, Rect};
use crate::text::escape_mnemonic;

const RIGHTS_INDENT: i32 = 12;
/// Leaves room for the choices' longest row; the labels take the rest.
const CHOICE_X: i32 = 166;
const CHOICE_PITCH: i32 = 25;
const CHOICE_DY: i32 = 4;
const CHOICE_IDS: [&str; 2] = [ALLOW_GROUP, ALLOW_OTHERS];
const V_FOLDER: &str = "v_folder";
const V_NOTES: [&str; CHOICE_NOTES] = ["v_note0", "v_note1"];
const V_OWNER: &str = "v_owner";
pub(super) const V_RIGHTS: [&str; RIGHTS] =
    ["v_right0", "v_right1", "v_right2", "v_right3", "v_right4", "v_right5", "v_right6"];

/// Refills the rows with names read since; `facts` has as many lines as `page` was built with.
pub fn fill_rights(page: &mut Form, facts: &RightsFacts) {
    let lines = V_RIGHTS.into_iter().zip(&facts.lines);
    for (id, (line, keep)) in [(V_OWNER, &facts.owner)].into_iter().chain(lines) {
        page.set_text(id, &escape_mnemonic(line));
        if let Some(it) = page.item_mut(id) {
            it.keep = *keep;
        }
    }
    for (id, (label, _)) in CHOICE_IDS.into_iter().zip(facts.lines.iter().skip(1)) {
        if let Some(it) = page.item_mut(id) {
            it.name = Some(label.clone());
        }
    }
}

/// `id` is [`ALLOW_GROUP`] or [`ALLOW_OTHERS`].
pub fn set_choice(page: &mut Form, id: &str, choice: &Choice) {
    page.set_combo_rows(id, &choice.rows, choice.selected, choice.rows.len());
}

/// A box that is not `live` stands for nothing, so it is empty.
pub fn set_inside(page: &mut Form, live: bool) {
    page.set_enabled(ALLOW_INSIDE, live);
    if !live {
        page.set_check_state(ALLOW_INSIDE, CheckState::Off);
    }
}

pub fn set_folder_note(page: &mut Form, lines: &[String]) {
    page.set_lines(V_FOLDER, lines);
}

/// Returns where the next line goes.
fn choice_rows(
    items: &mut Vec<Item>,
    facts: &ChoiceFacts,
    labels: &[(String, usize)],
    y: i32,
) -> i32 {
    let mut y = y;
    let x = LABEL_X + RIGHTS_INDENT;
    let choices = [&facts.group, &facts.others];
    for (((id, field), choice), (label, keep)) in
        (V_RIGHTS[1..].iter().zip(CHOICE_IDS).zip(choices)).zip(labels)
    {
        let line = Item::label_at(id, x, y, CHOICE_X - x, &escape_mnemonic(label));
        items.push(line.keeps(*keep));
        let rows: Vec<&str> = choice.rows.iter().map(String::as_str).collect();
        let w = SEP_RIGHT - CHOICE_X;
        items.push(
            Item::combo(field, CHOICE_X, y - CHOICE_DY, w, &rows, rows.len())
                .picked(choice.selected)
                .enabled(choice.enabled)
                .named(label.clone()),
        );
        y += CHOICE_PITCH;
    }
    y - LINE_H
}

/// A set's 32 px picture at `s` device px a px.
pub fn set_picture(s: i32) -> Canvas {
    let s = s.max(1);
    let mut c = Canvas::new((ICON_PX * s) as u32, (ICON_PX * s) as u32);
    crate::art::icons::SET.paint(&mut c, 0, 0, s);
    c
}

struct Page {
    items: Vec<Item>,
    subject: Subject,
    y: i32,
    seps: usize,
}

impl Page {
    fn new(subject: Subject, icon: Option<Canvas>, title: Item) -> Page {
        let at = Rect::new(LABEL_X, ICON_Y, ICON_PX, ICON_PX);
        let mut page = Page {
            items: vec![Item::picture("icon", at, icon).grows(), title],
            subject,
            y: FIELD.bottom() + FIELD_TO_SEP,
            seps: 0,
        };
        page.sep();
        page
    }

    fn sep(&mut self) {
        let id = SEP_IDS[self.seps.min(SEP_IDS.len() - 1)];
        self.seps += 1;
        self.items.push(sep(id, self.y, SEP_RIGHT));
        self.y += SEP_TO_ROW;
    }

    fn label(&mut self, id: &'static str, label: &str) {
        let w = self.subject.value_x() - LABEL_X;
        self.items.push(Item::label_at(id, LABEL_X, self.y, w, label));
    }

    fn pair(&mut self, ids: (&'static str, &'static str), label: &str, value: &str) {
        self.label(ids.0, label);
        let (x, y) = (self.subject.value_x(), self.y);
        let value = escape_mnemonic(value);
        self.items.push(Item::label_at(ids.1, x, y, SEP_RIGHT - x, &value));
        self.y += ROW_PITCH;
    }

    /// The value may run onto a second line, inside its row's pitch.
    fn date(&mut self, ids: (&'static str, &'static str), label: &str, value: &str) {
        self.label(ids.0, label);
        let x = self.subject.value_x();
        let rect = Rect::new(x, self.y, SEP_RIGHT - x, ROW_PITCH);
        self.items.push(Item::lines(ids.1, rect, &[value]));
        self.y += ROW_PITCH;
    }

    fn rights(&mut self, facts: &RightsFacts) {
        self.sep();
        let (owner, keep) = &facts.owner;
        if !owner.is_empty() {
            self.label("l_owner", &tr!("filesheet-general-owner"));
            let x = self.subject.value_x();
            let owner = escape_mnemonic(owner);
            let owner = Item::label_at(V_OWNER, x, self.y, SEP_RIGHT - x, &owner);
            self.items.push(owner.keeps(*keep));
            self.y += ROW_PITCH;
        }
        if facts.lines.is_empty() {
            return;
        }
        let (items, mut y) = (&mut self.items, self.y);
        let (label, w) = (tr!("filesheet-general-permissions"), SEP_RIGHT - LABEL_X);
        items.push(Item::label_at("l_rights", LABEL_X, y, w, &label));
        let (x, w) = (LABEL_X + RIGHTS_INDENT, w - RIGHTS_INDENT);
        for (i, (id, (line, keep))) in V_RIGHTS.into_iter().zip(&facts.lines).enumerate() {
            if let Some(choices) = &facts.choices
                && (1..3).contains(&i)
            {
                if i == 1 {
                    let top = y + LINE_H + 2 * CHOICE_DY;
                    y = choice_rows(items, choices, &facts.lines[1..], top);
                }
                continue;
            }
            y += LINE_H;
            let line = Item::label_at(id, x, y, w, &escape_mnemonic(line));
            items.push(line.keeps(*keep));
        }
        if let Some(choices) = &facts.choices {
            if let Some(live) = choices.inside {
                y += CHECK_PITCH;
                let label = tr!("filesheet-general-allow-inside");
                let off = CheckState::Off;
                items.push(check_enabled(ALLOW_INSIDE, x, y, &label, off, live));
                y += 2 * CHOICE_DY;
            }
            if let Some(note) = &choices.folder {
                let lines: Vec<&str> = note.lines.iter().map(String::as_str).collect();
                let rect = Rect::new(x, y + LINE_H, w, note.rows * LINE_H);
                items.push(Item::lines(V_FOLDER, rect, &lines));
                y += rect.height;
            }
            for (id, (note, keep)) in V_NOTES.into_iter().zip(&choices.notes) {
                y += LINE_H;
                let note = Item::label_at(id, x, y, w, &escape_mnemonic(note));
                items.push(note.keeps(*keep));
            }
        }
        self.y = y + ROW_PITCH;
    }

    fn opens_with(&mut self, name: &str, app: Option<Canvas>) {
        self.label("l_opens", &tr!("filesheet-general-opens-with"));
        let y = self.y;
        let icon = Rect::new(APP_ICON_X, y, APP_ICON_PX, APP_ICON_PX);
        let change_x = ROW_BUTTON_RIGHT - ROW_BUTTON_W;
        // Change... holds its place: a longer name runs onto a second line beside it.
        let text = Rect::new(APP_NAME_X, y, change_x - BUTTON_GAP - APP_NAME_X, ROW_PITCH);
        let change = Rect::new(change_x, y - ROW_BUTTON_DY, ROW_BUTTON_W, BUTTON_H);
        self.items.extend([
            Item::picture("opens_icon", icon, app).grows(),
            Item::lines("v_opens", text, &[name]),
            button(CHANGE, change, &tr!("filesheet-general-change"), true),
        ]);
        self.y += ROW_PITCH;
    }

    /// A box that starts indeterminate has three states. A folder's Read-only does, since the bit
    /// means nothing for the folder itself. `executable` is the box's tick and whether it is live.
    fn attributes(
        mut self,
        (read_only, hidden): (CheckState, CheckState),
        fixed: Fixed,
        executable: Option<(bool, bool)>,
    ) -> (Form, i32) {
        self.sep();
        self.label("l_attr", &tr!("filesheet-general-attributes"));
        let (items, y, subject) = (&mut self.items, self.y, self.subject);
        let by = y + CHECK_DY;
        items.push(check_enabled(
            READ_ONLY,
            CHECK_X,
            by,
            &tr!("filesheet-general-read-only"),
            read_only,
            !fixed.read_only,
        ));
        // Hidden stands for the dot in front of the name: a host renames the file.
        let (hx, hy) = match subject {
            Subject::File => (FILE_HIDDEN_X, by),
            _ => (CHECK_X, by + CHECK_PITCH),
        };
        items.push(check_enabled(
            HIDDEN,
            hx,
            hy,
            &tr!("filesheet-general-hidden"),
            hidden,
            !fixed.hidden,
        ));
        let mut last = hy;
        if let Some((on, enabled)) = executable {
            last += CHECK_PITCH;
            items.push(check_enabled(
                EXECUTABLE,
                CHECK_X,
                last,
                &tr!("filesheet-general-executable"),
                tick(on),
                enabled,
            ));
        }
        items.push(Item::label_at(
            HIDDEN_NOTE,
            LABEL_X,
            last + CHECK_PITCH,
            SEP_RIGHT - LABEL_X,
            &tr!("filesheet-general-hidden-items-show-with-view-hidden"),
        ));
        let (right, w) = match subject {
            Subject::Folder => (ROW_BUTTON_RIGHT, ROW_BUTTON_W),
            _ => (FILE_ADVANCED_RIGHT, BUTTON_W),
        };
        items.push(button(
            ADVANCED,
            Rect::new(right - w, y - ROW_BUTTON_DY, w, BUTTON_H),
            "A&dvanced...",
            true,
        ));
        let height = match subject {
            Subject::File => y + TAIL_INLINE + PAGE_BOTTOM,
            Subject::Folder => y + TAIL_STACKED + PAGE_BOTTOM,
            Subject::Set { .. } => (y + TAIL_STACKED + PAGE_BOTTOM).max(SET_SHEET_H),
        };
        (Form::new(self.items).set_in(subject.font()), height)
    }
}

pub fn general_page(
    facts: &Facts,
    name: &str,
    icon: Option<Canvas>,
    app: Option<Canvas>,
) -> (Form, i32) {
    let dir = facts.is_dir;
    let mut page = Page::new(Subject::single(dir), icon, name_edit(FIELD, name));
    let kind =
        if dir { tr!("filesheet-general-type") } else { tr!("filesheet-general-type-of-file") };
    page.pair(("l_type", "v_type"), &kind, &facts.type_name);
    if let Some(name) = &facts.opens_with {
        page.opens_with(name, app);
    } else if let Some(d) = &facts.description {
        page.pair(("l_desc", "v_desc"), &tr!("filesheet-general-description"), d);
    }
    if !dir {
        page.sep();
    }
    page.pair(("l_loc", "v_loc"), &tr!("filesheet-general-location"), &facts.location);
    page.pair(("l_size", "v_size"), &tr!("filesheet-general-size"), &facts.size);
    page.pair(("l_disk", "v_disk"), &tr!("filesheet-general-size-on-disk"), &facts.on_disk);
    if let Some(has) = &facts.contains {
        page.pair(("l_has", "v_has"), &tr!("filesheet-general-contains"), has);
    }
    if facts.created.is_some() || !dir {
        page.sep();
    }
    if let Some(created) = &facts.created {
        page.date(("l_made", "v_made"), &tr!("filesheet-general-created"), created);
    }
    if !dir {
        page.date(("l_mod", "v_mod"), &tr!("filesheet-general-modified"), &facts.modified);
        page.date(("l_acc", "v_acc"), &tr!("filesheet-general-accessed"), &facts.accessed);
    }
    if let Some(rights) = &facts.rights {
        page.rights(rights);
    }
    let read_only = if dir { CheckState::Mixed } else { tick(facts.read_only) };
    let runs = (facts.executable && !dir, facts.can_set_executable && !dir);
    page.attributes((read_only, tick(facts.hidden)), facts.fixed, Some(runs))
}

pub fn set_page(facts: &SetFacts, icon: Option<Canvas>) -> (Form, i32) {
    let subject = Subject::Set { has_dir: facts.has_dir };
    let (w, count) = (SEP_RIGHT - FIELD.x, escape_mnemonic(&facts.count));
    let count = Item::label_at(COUNT, FIELD.x, FIELD.y, w, &count);
    let mut page = Page::new(subject, icon, count);
    page.pair(("l_type", "v_type"), &tr!("filesheet-general-type"), &facts.type_text);
    page.pair(("l_loc", "v_loc"), &tr!("filesheet-general-location"), &facts.location);
    page.pair(("l_size", "v_size"), &tr!("filesheet-general-size"), &facts.size);
    page.pair(("l_disk", "v_disk"), &tr!("filesheet-general-size-on-disk"), &facts.on_disk);
    if let Some(rights) = &facts.rights {
        page.rights(rights);
    }
    page.attributes((facts.read_only, facts.hidden), facts.fixed, None)
}

pub fn typed_name(page: &Form) -> &str {
    page.edit_text(NAME)
}

pub fn read_only(page: &Form) -> CheckState {
    page.check_state(READ_ONLY).unwrap_or_default()
}

pub fn set_read_only(page: &mut Form, state: CheckState) {
    page.set_check_state(READ_ONLY, state);
}

pub fn hidden(page: &Form) -> bool {
    page.checked(HIDDEN).unwrap_or(false)
}

/// None on a page without the Executable box.
pub fn executable(page: &Form) -> Option<bool> {
    page.checked(EXECUTABLE)
}

pub fn hidden_state(page: &Form) -> CheckState {
    page.check_state(HIDDEN).unwrap_or_default()
}

pub fn shared_state(on: Option<bool>) -> CheckState {
    match on {
        Some(true) => CheckState::On,
        Some(false) => CheckState::Off,
        None => CheckState::Mixed,
    }
}

/// What a box now says that it did not at first; None for one left alone or indeterminate.
pub(super) fn moved(now: CheckState, was: CheckState) -> Option<bool> {
    (now != was && now != CheckState::Mixed).then(|| now.is_on())
}

pub fn set_moves(page: &Form, opened: (CheckState, CheckState)) -> (Option<bool>, Option<bool>) {
    (moved(read_only(page), opened.0), moved(hidden_state(page), opened.1))
}

pub fn shown_name(file_name: &str, ext: &str, hidden: bool) -> String {
    let name = file_name.strip_suffix(ext).unwrap_or(file_name);
    let name = if hidden { name.strip_prefix('.').unwrap_or(name) } else { name };
    name.to_string()
}
