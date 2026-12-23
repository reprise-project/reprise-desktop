//! The General page: its rows, its form and what a host reads back from it.

use super::{
    ADVANCED, ALLOW_GROUP, ALLOW_INSIDE, ALLOW_OTHERS, APP_ICON_PX, APP_ICON_X, APP_NAME_X, CHANGE,
    CHECK_DY, CHECK_PITCH, CHECK_X, CHOICE_NOTES, COUNT, Choice, ChoiceFacts, EXECUTABLE,
    Executable, FIELD, FIELD_TO_SEP, FILE_ADVANCED_RIGHT, FILE_HIDDEN_X, Facts, HIDDEN,
    HIDDEN_NOTE, HOME_ROWS, ICON_PX, ICON_Y, LABEL_X, NAME, PAGE_BOTTOM, READ_ONLY, RIGHTS,
    ROW_BUTTON_DY, ROW_BUTTON_RIGHT, ROW_BUTTON_W, ROW_PITCH, RightsFacts, Row, SEP_IDS, SEP_RIGHT,
    SEP_TO_ROW, SET_SHEET_H, SetFacts, Subject, TAIL_INLINE, TAIL_STACKED, button, check_enabled,
    name_edit, sep, tick,
};
use crate::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W, CheckState, LINE_H};
use crate::controls::form::{Control, Form, Item};
use crate::raster::{Canvas, Rect};
use crate::text::escape_mnemonic;

pub fn rows(facts: &Facts) -> Vec<Row> {
    let pair = |ids, label: String, value: String| Row::Pair {
        ids,
        label,
        value,
        wraps: false,
    };
    let date = |ids, label: String, value: String| Row::Pair {
        ids,
        label,
        value,
        wraps: true,
    };
    let mut rows = vec![
        Row::Header,
        Row::Separator,
        pair(
            ("l_type", "v_type"),
            if facts.is_dir {
                tr!("filesheet-general-type")
            } else {
                tr!("filesheet-general-type-of-file")
            },
            facts.type_name.clone(),
        ),
    ];
    if let Some(app) = &facts.opens_with {
        rows.push(Row::OpensWith { name: app.clone() });
    } else if let Some(d) = &facts.description {
        rows.push(pair(
            ("l_desc", "v_desc"),
            tr!("filesheet-general-description"),
            d.clone(),
        ));
    }
    if !facts.is_dir {
        rows.push(Row::Separator);
    }
    rows.push(pair(
        ("l_loc", "v_loc"),
        tr!("filesheet-general-location"),
        facts.location.clone(),
    ));
    rows.push(pair(
        ("l_size", "v_size"),
        tr!("filesheet-general-size"),
        facts.size.clone(),
    ));
    rows.push(pair(
        ("l_disk", "v_disk"),
        tr!("filesheet-general-size-on-disk"),
        facts.on_disk.clone(),
    ));
    if let Some(has) = &facts.contains {
        rows.push(pair(
            ("l_has", "v_has"),
            tr!("filesheet-general-contains"),
            has.clone(),
        ));
    }
    let mut dates = Vec::new();
    if let Some(created) = &facts.created {
        dates.push(date(
            ("l_made", "v_made"),
            tr!("filesheet-general-created"),
            created.clone(),
        ));
    }
    if !facts.is_dir {
        dates.push(date(
            ("l_mod", "v_mod"),
            tr!("filesheet-general-modified"),
            facts.modified.clone(),
        ));
        dates.push(date(
            ("l_acc", "v_acc"),
            tr!("filesheet-general-accessed"),
            facts.accessed.clone(),
        ));
    }
    if !dates.is_empty() {
        rows.push(Row::Separator);
        rows.extend(dates);
    }
    rows.extend(facts.rights.iter().cloned().flat_map(rights_rows));
    rows.push(Row::Separator);
    rows.push(Row::Attributes {
        read_only: if facts.is_dir {
            CheckState::Mixed
        } else {
            tick(facts.read_only)
        },
        hidden: tick(facts.hidden),
        fixed: facts.fixed,
        executable: Some(Executable {
            on: facts.executable && !facts.is_dir,
            enabled: facts.can_set_executable && !facts.is_dir,
        }),
        subject: if facts.is_dir {
            Subject::Folder
        } else {
            Subject::File
        },
    });
    rows
}

pub fn set_rows(facts: &SetFacts) -> Vec<Row> {
    let pair = |ids, label: String, value: &String| Row::Pair {
        ids,
        label,
        value: value.clone(),
        wraps: false,
    };
    let mut rows = vec![
        Row::Count {
            text: facts.count.clone(),
        },
        Row::Separator,
        pair(
            ("l_type", "v_type"),
            tr!("filesheet-general-type"),
            &facts.type_text,
        ),
        pair(
            ("l_loc", "v_loc"),
            tr!("filesheet-general-location"),
            &facts.location,
        ),
        pair(
            ("l_size", "v_size"),
            tr!("filesheet-general-size"),
            &facts.size,
        ),
        pair(
            ("l_disk", "v_disk"),
            tr!("filesheet-general-size-on-disk"),
            &facts.on_disk,
        ),
    ];
    rows.extend(facts.rights.iter().cloned().flat_map(rights_rows));
    rows.extend([
        Row::Separator,
        Row::Attributes {
            read_only: facts.read_only,
            hidden: facts.hidden,
            fixed: facts.fixed,
            executable: None,
            subject: Subject::Set {
                has_dir: facts.has_dir,
            },
        },
    ]);
    rows
}

fn rights_rows(facts: RightsFacts) -> [Row; 2] {
    [Row::Separator, Row::Rights(facts)]
}

/// The permissions' lines stand this far right of the label over them.
const RIGHTS_INDENT: i32 = 12;
/// The choices' fields, wide enough for the longest of their rows; the labels take the rest.
const CHOICE_X: i32 = 166;
const CHOICE_PITCH: i32 = 25;
/// A choice's label stands this far under the top of its field.
const CHOICE_DY: i32 = 4;
const CHOICE_IDS: [&str; 2] = [ALLOW_GROUP, ALLOW_OTHERS];
const V_HOME: &str = "v_home";
const V_NOTES: [&str; CHOICE_NOTES] = ["v_note0", "v_note1"];
const V_OWNER: &str = "v_owner";
pub(super) const V_RIGHTS: [&str; RIGHTS] = [
    "v_right0", "v_right1", "v_right2", "v_right3", "v_right4", "v_right5", "v_right6",
];

/// Puts `facts`, with names read since, into the rows of the General `page` built with as many
/// lines.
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

/// Puts `choice` into the combo `id` of the General `page`, [`ALLOW_GROUP`] or [`ALLOW_OTHERS`].
pub fn set_choice(page: &mut Form, id: &str, choice: &Choice) {
    page.set_combo_rows(id, &choice.rows, choice.selected, choice.rows.len());
}

/// Whether the box that takes the choices of the General `page` to everything inside is `live`: one
/// that is not stands for nothing, so it is empty.
pub fn set_inside(page: &mut Form, live: bool) {
    page.set_enabled(ALLOW_INSIDE, live);
    if !live {
        page.set_check_state(ALLOW_INSIDE, CheckState::Off);
    }
}

/// Puts `lines`, what the General `page` says of the home folder's hidden items, in their place.
pub fn set_home(page: &mut Form, lines: &[String]) {
    page.set_lines(V_HOME, lines);
}

/// The choices' fields beside their labels, whose first stands at `y`; where the next line goes.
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
        let mut combo = Item::combo(field, CHOICE_X, y - CHOICE_DY, w, &rows, rows.len());
        if let Control::Combo(c) = &mut combo.control {
            c.selected = choice.selected;
            c.enabled = choice.enabled;
        }
        items.push(combo.named(label.clone()));
        y += CHOICE_PITCH;
    }
    y - LINE_H
}

/// A set's 32 px picture at `s` device px a px; [`SET_ICON`] names its small icon.
pub fn set_picture(s: i32) -> Canvas {
    let s = s.max(1);
    let mut c = Canvas::new((ICON_PX * s) as u32, (ICON_PX * s) as u32);
    crate::art::icons::SET.paint(&mut c, 0, 0, s);
    c
}

pub fn general_page(
    rows: &[Row],
    name: &str,
    icon: Option<Canvas>,
    app: Option<Canvas>,
) -> (Form, i32) {
    let subject = rows
        .iter()
        .find_map(|r| match r {
            Row::Attributes { subject, .. } => Some(*subject),
            _ => None,
        })
        .unwrap_or(Subject::File);
    let value_x = subject.value_x();
    let mut items = Vec::new();
    let mut y = 0;
    let mut seps = 0;
    let mut height = 0;
    for row in rows {
        match row {
            Row::Header | Row::Count { .. } => {
                items.push(
                    Item::picture(
                        "icon",
                        Rect::new(LABEL_X, ICON_Y, ICON_PX, ICON_PX),
                        icon.clone(),
                    )
                    .grows(),
                );
                items.push(match row {
                    Row::Count { text } => Item::label_at(
                        COUNT,
                        FIELD.x,
                        FIELD.y,
                        SEP_RIGHT - FIELD.x,
                        &escape_mnemonic(text),
                    ),
                    _ => name_edit(FIELD, name),
                });
                y = FIELD.bottom() + FIELD_TO_SEP;
            }
            Row::Separator => {
                let id = SEP_IDS[seps.min(SEP_IDS.len() - 1)];
                seps += 1;
                items.push(sep(id, y, SEP_RIGHT));
                y += SEP_TO_ROW;
            }
            Row::Pair {
                ids,
                label: l,
                value,
                wraps,
            } => {
                items.push(Item::label_at(ids.0, LABEL_X, y, value_x - LABEL_X, l));
                let w = SEP_RIGHT - value_x;
                items.push(if *wraps {
                    Item::lines(ids.1, Rect::new(value_x, y, w, ROW_PITCH), &[value])
                } else {
                    Item::label_at(ids.1, value_x, y, w, &escape_mnemonic(value))
                });
                y += ROW_PITCH;
            }
            Row::Rights(facts) => {
                let (label, w) = (tr!("filesheet-general-owner"), value_x - LABEL_X);
                let (owner, keep) = &facts.owner;
                if !owner.is_empty() {
                    items.push(Item::label_at("l_owner", LABEL_X, y, w, &label));
                    let w = SEP_RIGHT - value_x;
                    let owner = Item::label_at(V_OWNER, value_x, y, w, &escape_mnemonic(owner));
                    items.push(owner.keeps(*keep));
                    y += ROW_PITCH;
                }
                if facts.lines.is_empty() {
                    continue;
                }
                let (label, w) = (tr!("filesheet-general-permissions"), SEP_RIGHT - LABEL_X);
                items.push(Item::label_at("l_rights", LABEL_X, y, w, &label));
                let (x, w) = (LABEL_X + RIGHTS_INDENT, w - RIGHTS_INDENT);
                for (i, (id, (line, keep))) in V_RIGHTS.into_iter().zip(&facts.lines).enumerate() {
                    if let Some(choices) = &facts.choices
                        && (1..3).contains(&i)
                    {
                        if i == 1 {
                            let top = y + LINE_H + 2 * CHOICE_DY;
                            y = choice_rows(&mut items, choices, &facts.lines[1..], top);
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
                    if let Some(lines) = &choices.home {
                        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
                        let rect = Rect::new(x, y + LINE_H, w, HOME_ROWS * LINE_H);
                        items.push(Item::lines(V_HOME, rect, &lines));
                        y += rect.height;
                    }
                    for (id, (note, keep)) in V_NOTES.into_iter().zip(&choices.notes) {
                        y += LINE_H;
                        let note = Item::label_at(id, x, y, w, &escape_mnemonic(note));
                        items.push(note.keeps(*keep));
                    }
                }
                y += ROW_PITCH;
            }
            Row::OpensWith { name } => {
                items.push(Item::label_at(
                    "l_opens",
                    LABEL_X,
                    y,
                    value_x - LABEL_X,
                    &tr!("filesheet-general-opens-with"),
                ));
                items.push(
                    Item::picture(
                        "opens_icon",
                        Rect::new(APP_ICON_X, y, APP_ICON_PX, APP_ICON_PX),
                        app.clone(),
                    )
                    .grows(),
                );
                let change_x = ROW_BUTTON_RIGHT - ROW_BUTTON_W;
                // Change... holds its place: a longer name runs onto a second line beside it.
                items.push(Item::lines(
                    "v_opens",
                    Rect::new(APP_NAME_X, y, change_x - BUTTON_GAP - APP_NAME_X, ROW_PITCH),
                    &[name],
                ));
                items.push(button(
                    CHANGE,
                    Rect::new(change_x, y - ROW_BUTTON_DY, ROW_BUTTON_W, BUTTON_H),
                    &tr!("filesheet-general-change"),
                    true,
                ));
                y += ROW_PITCH;
            }
            Row::Attributes {
                read_only,
                hidden,
                fixed,
                executable,
                subject,
            } => {
                let label = tr!("filesheet-general-attributes");
                items.push(Item::label_at(
                    "l_attr",
                    LABEL_X,
                    y,
                    value_x - LABEL_X,
                    &label,
                ));
                let by = y + CHECK_DY;
                items.push(check_enabled(
                    READ_ONLY,
                    CHECK_X,
                    by,
                    &tr!("filesheet-general-read-only"),
                    *read_only,
                    !fixed.read_only,
                ));
                // Hidden stands for the dot in front of the name: a host
                // renames the file to set or clear it.
                let (hx, hy) = match subject {
                    Subject::File => (FILE_HIDDEN_X, by),
                    _ => (CHECK_X, by + CHECK_PITCH),
                };
                items.push(check_enabled(
                    HIDDEN,
                    hx,
                    hy,
                    &tr!("filesheet-general-hidden"),
                    *hidden,
                    !fixed.hidden,
                ));
                let mut last = hy;
                if let Some(x) = executable {
                    last += CHECK_PITCH;
                    items.push(check_enabled(
                        EXECUTABLE,
                        CHECK_X,
                        last,
                        &tr!("filesheet-general-executable"),
                        tick(x.on),
                        x.enabled,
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
                height = match subject {
                    Subject::File => y + TAIL_INLINE + PAGE_BOTTOM,
                    Subject::Folder => y + TAIL_STACKED + PAGE_BOTTOM,
                    Subject::Set { .. } => (y + TAIL_STACKED + PAGE_BOTTOM).max(SET_SHEET_H),
                };
            }
        }
    }
    (Form::new(items).set_in(subject.font()), height)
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

/// The Executable box's tick; None on a page without one.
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

pub fn set_moves(page: &Form, opened: (CheckState, CheckState)) -> (Option<bool>, Option<bool>) {
    let moved = |now: CheckState, was: CheckState| match now {
        CheckState::Mixed => None,
        now if now == was => None,
        now => Some(now.is_on()),
    };
    (
        moved(read_only(page), opened.0),
        moved(hidden_state(page), opened.1),
    )
}

pub fn shown_name(file_name: &str, ext: &str, hidden: bool) -> String {
    let name = file_name.strip_suffix(ext).unwrap_or(file_name);
    let name = if hidden {
        name.strip_prefix('.').unwrap_or(name)
    } else {
        name
    };
    name.to_string()
}

pub fn wanted_name(typed: &str, hidden: bool, ext: &str) -> String {
    let dot = if hidden { "." } else { "" };
    format!("{dot}{typed}{ext}")
}
