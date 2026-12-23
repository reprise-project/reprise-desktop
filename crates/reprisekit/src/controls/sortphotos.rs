//! Sort into Folders by Date Taken's dialog: a folder per year or per month, the folders the
//! photos go into with how many go to each, and how many stay. The host plans the folders for
//! [`by_month`] and [`along`] and hands them back through [`set_plan`]; until then the dates are
//! being read.

use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{Control, Form, Item};
use crate::controls::listbox::ListBox;
use crate::raster::Rect;

pub const YEAR: &str = "year";
pub const MONTH: &str = "month";
/// The check box that takes the files that belong to a photo along.
pub const ALONG: &str = "along";
pub const FOLDERS: &str = "folders";
/// The lines under the list, filled from the top.
pub const NOTES: [&str; 5] = ["note1", "note2", "note3", "note4", "note5"];
/// The most names a folder's tip lists.
const TIP_NAMES: usize = 10;
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

pub const CLIENT: (i32, i32) = (340, 356);

const MARGIN: i32 = 11;
const ALONG_Y: i32 = 58;
const LIST_Y: i32 = 110;
const LIST_H: i32 = 108;
const NOTES_Y: i32 = 225;
const NOTE_ROW: i32 = 17;
const BUTTONS_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const BUTTON_GAP: i32 = 6;

/// What a sort would do: each folder by name with its photos, the names a file has with the photos
/// that stay for it, how many files go along with a photo, the photos without a date by name, and how
/// many photos and files named after a photo stay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub folders: Vec<(String, usize)>,
    pub blocked: Vec<(String, usize)>,
    /// The names of the photos whose date is the one in their name, by folder.
    pub by_name: Vec<(String, Vec<String>)>,
    pub along: usize,
    pub companions: usize,
    pub undated: Vec<String>,
    pub placed: usize,
}

/// The dialog while the dates are read, by year unless `by_month`, taking the files that belong to
/// a photo `along` or not.
pub fn form(by_month: bool, along: bool) -> Form {
    let width = CLIENT.0 - 2 * MARGIN;
    let right = CLIENT.0 - MARGIN;
    let cancel_x = right - BUTTON_W;
    let ok_x = cancel_x - BUTTON_GAP - BUTTON_W;
    let list = Rect::new(MARGIN, LIST_Y, width, LIST_H);
    let button = |x| Rect::new(x, BUTTONS_Y, BUTTON_W, BUTTON_H);
    let mut items = vec![
        Item::radio(YEAR, MARGIN, 11, &tr!("sortphotos-by-year"), "by").checked(!by_month),
        Item::radio(MONTH, MARGIN, 33, &tr!("sortphotos-by-month"), "by").checked(by_month),
        Item::check(ALONG, MARGIN, ALONG_Y, &tr!("sortphotos-along")).checked(along),
        Item::label_at(
            "folderslabel",
            MARGIN,
            LIST_Y - 18,
            width,
            &tr!("sortphotos-folders"),
        ),
        Item::new(
            FOLDERS,
            list,
            Control::ListBox {
                list: ListBox {
                    detail_right: true,
                    ..ListBox::default()
                },
                icons: Vec::new(),
            },
        ),
    ];
    items.extend((0..).zip(NOTES).map(|(i, id)| {
        let text = match i {
            0 => tr!("sortphotos-reading"),
            _ => String::new(),
        };
        Item::label_at(id, MARGIN, NOTES_Y + i * NOTE_ROW, width, &text)
    }));
    items.extend([
        Item::button(OK, button(ok_x), &tr!("sortphotos-sort"), false, true),
        Item::button(CANCEL, button(cancel_x), &tr!("cancel"), true, false),
    ]);
    Form::new(items)
}

pub fn by_month(form: &Form) -> bool {
    form.checked(MONTH) == Some(true)
}

pub fn along(form: &Form) -> bool {
    form.checked(ALONG) == Some(true)
}

/// Lists `plan`'s folders, those that cannot be made and the photos without a date greyed, and says what stays. Sort is live only while a photo moves.
pub fn set_plan(form: &mut Form, plan: &Plan) {
    if let Some(Control::ListBox { list, .. }) = form.item_mut(FOLDERS).map(|i| &mut i.control) {
        let rows = || plan.folders.iter().chain(&plan.blocked);
        list.items = rows()
            .map(|(name, _)| name)
            .chain(&plan.undated)
            .cloned()
            .collect();
        let goes = (plan.folders.iter()).map(|(_, n)| tr!("sortphotos-photos", count = *n as i64));
        let stays =
            (plan.blocked.iter()).map(|(_, n)| tr!("sortphotos-blocked", count = *n as i64));
        let undated = plan.undated.iter().map(|_| tr!("sortphotos-no-date"));
        list.detail = goes.chain(stays).chain(undated).collect();
        let tips =
            (plan.blocked.iter()).map(|(n, _)| tr!("sortphotos-blocked-tip", name = n.clone()));
        let named = |folder: &String| {
            let (_, names) = plan.by_name.iter().find(|(f, _)| f == folder)?;
            let shown = names[..names.len().min(TIP_NAMES)].join(", ");
            let more = (names.len() - names.len().min(TIP_NAMES)) as i64;
            let line = tr!("sortphotos-by-name-tip", names = shown, more = more);
            Some(format!("{folder}\n{line}"))
        };
        list.tips = (plan
            .folders
            .iter()
            .map(|(f, _)| named(f).unwrap_or_default()))
        .chain(tips)
        .chain(plan.undated.iter().map(|_| String::new()))
        .collect();
        list.greyed = (0..list.items.len())
            .map(|i| i >= plan.folders.len())
            .collect();
        list.selected = None;
        list.top = 0;
    }
    let mut notes = Vec::new();
    if plan.along > 0 {
        notes.push(tr!("sortphotos-go-along", count = plan.along as i64));
    }
    let by_name: usize = plan.by_name.iter().map(|(_, names)| names.len()).sum();
    if by_name > 0 {
        notes.push(tr!("sortphotos-by-name", count = by_name as i64));
    }
    if !plan.undated.is_empty() {
        notes.push(tr!("sortphotos-undated", count = plan.undated.len() as i64));
    }
    if plan.placed > 0 {
        notes.push(tr!("sortphotos-placed", count = plan.placed as i64));
    }
    if plan.companions > 0 {
        notes.push(tr!("sortphotos-companions", count = plan.companions as i64));
    }
    if *plan == Plan::default() {
        notes.push(tr!("sortphotos-none"));
    }
    for (i, id) in NOTES.into_iter().enumerate() {
        form.set_text(id, notes.get(i).map_or("", String::as_str));
    }
    form.set_enabled(OK, !plan.folders.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::raster::Canvas;

    fn plan() -> Plan {
        Plan {
            folders: vec![("2023".into(), 1), ("2024".into(), 128)],
            blocked: vec![("2022".into(), 12)],
            by_name: vec![(
                "2024".into(),
                (1..=12)
                    .map(|n| format!("IMG-20240101-WA{n:04}.jpg"))
                    .collect(),
            )],
            along: 256,
            companions: 4,
            undated: ["a.jpg", "b.png", "c.mp4"].map(String::from).into(),
            placed: 1,
        }
    }

    fn enabled(f: &Form) -> bool {
        let ok = f.items.iter().find(|i| i.id == OK).map(|i| &i.control);
        matches!(ok, Some(Control::Button { enabled: true, .. }))
    }

    #[test]
    fn sort_is_live_once_a_plan_moves_a_photo() {
        let mut f = form(false, true);
        assert!(!enabled(&f), "the dates are being read");
        set_plan(&mut f, &plan());
        assert!(enabled(&f));
        let still = Plan {
            folders: Vec::new(),
            ..plan()
        };
        set_plan(&mut f, &still);
        assert!(!enabled(&f), "every photo stays");
    }

    #[test]
    fn a_folders_tip_names_the_photos_whose_name_gave_the_date() {
        let mut f = form(false, true);
        let names: Vec<String> = (1..=12).map(|n| n.to_string()).collect();
        let tip = |f: &mut Form, names: &[String]| {
            let folder = || "2024".to_string();
            let plan = Plan {
                folders: vec![(folder(), 12), ("2025".into(), 1)],
                by_name: vec![(folder(), names.to_vec())],
                ..Plan::default()
            };
            set_plan(f, &plan);
            let Some(Control::ListBox { list, .. }) = f.item(FOLDERS).map(|i| &i.control) else {
                panic!("the list");
            };
            assert_eq!(list.tips[1], "");
            list.tips[0].clone()
        };
        assert_eq!(tip(&mut f, &names[..2]), "2024\nDate from the name: 1, 2");
        let all = "2024\nDate from the name: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 and 2 more";
        assert_eq!(tip(&mut f, &names), all);
    }

    #[test]
    fn the_photos_without_a_date_are_named_under_the_folders() {
        let mut f = form(false, true);
        set_plan(&mut f, &plan());
        let Some(Control::ListBox { list, .. }) = f.item(FOLDERS).map(|i| &i.control) else {
            panic!("the list");
        };
        let first = list.items.len() - 3;
        assert_eq!(list.items[first..], ["a.jpg", "b.png", "c.mp4"]);
        assert_eq!(list.detail[first..], ["no date, stays"; 3]);
        assert_eq!((list.greyed[first], list.tips.len()), (true, first + 3));
    }

    #[test]
    fn a_folder_without_photos_says_so_and_the_notes_leave_no_gap() {
        let mut f = form(false, true);
        let notes = |f: &Form| {
            NOTES.map(|id| match f.item(id).map(|i| &i.control) {
                Some(Control::Label { text, .. }) => text.clone(),
                other => panic!("{id} is {other:?}"),
            })
        };
        set_plan(&mut f, &Plan::default());
        assert_eq!(
            notes(&f),
            ["This folder holds no photos or films.", "", "", "", ""]
        );
        let one = Plan {
            folders: vec![("2024".into(), 1)],
            companions: 1,
            ..Plan::default()
        };
        set_plan(&mut f, &one);
        assert!(notes(&f)[0].starts_with("1 file named after a photo"));
    }

    #[test]
    fn the_dialog_fits_its_text_under_every_interface() {
        let over = crate::interfaces::form_overflows(|_, _, _| {
            let mut f = form(true, true);
            set_plan(&mut f, &plan());
            vec![("Sort".into(), f)]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn the_dialog_is_pinned_reading_and_planned_in_every_look_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        let mut planned = form(true, false);
        set_plan(&mut planned, &plan());
        for (state, f) in [("reading", &form(false, true)), ("planned", &planned)] {
            for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
                for s in [1, 2] {
                    let theme = crate::interfaces::theme_for(i).scaled(s);
                    let (w, h) = CLIENT;
                    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                    let text = crate::text::TextRenderer::load(&theme.fonts);
                    let p = theme.paint();
                    c.fill_rect(c.bounds(), p.cs.button_face);
                    let px = theme.fonts.size_px;
                    crate::controls::form::draw(&mut c, &text, &p, f, true, px);
                    got.push((format!("{state} {i:?} {s}"), crate::pins::fnv(&c)));
                }
            }
        }
        crate::pins::check("controls/sort_photos", &got);
    }
}
