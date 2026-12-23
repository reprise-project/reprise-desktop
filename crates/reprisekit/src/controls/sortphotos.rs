//! Sort into Folders by Date's dialog: the date photos were taken or files were changed, a folder
//! per year or per month, the folders the files go into with how many go to each, and how many
//! stay. The host plans the folders for [`choice`] and hands them back through [`set_plan`]; until
//! then the dates are being read ([`set_reading`]).

use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{Control, Form, Item};
use crate::controls::listbox::ListBox;
use crate::raster::Rect;

/// The date a photo was taken.
pub const TAKEN: &str = "taken";
/// The date any file was changed.
pub const CHANGED: &str = "changed";
pub const YEAR: &str = "year";
pub const MONTH: &str = "month";
/// The check box that takes the files that belong to another one along.
pub const ALONG: &str = "along";
pub const FOLDERS: &str = "folders";
const FOLDERS_LABEL: &str = "folderslabel";
/// The lines under the list, filled from the top.
pub const NOTES: [&str; 5] = ["note1", "note2", "note3", "note4", "note5"];
/// The most names a folder's tip lists.
const TIP_NAMES: usize = 10;
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

pub const CLIENT: (i32, i32) = (340, 384);

const MARGIN: i32 = 11;
/// The second choice of a date, beside the first.
const CHANGED_X: i32 = 171;
const YEAR_Y: i32 = 39;
const ALONG_Y: i32 = 86;
const LIST_Y: i32 = 138;
const LIST_H: i32 = 108;
const NOTES_Y: i32 = 253;
const NOTE_ROW: i32 = 17;
const BUTTONS_Y: i32 = CLIENT.1 - MARGIN - BUTTON_H;
const BUTTON_GAP: i32 = 6;

/// What a sort is by and takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// By the date a file was changed, not the one a photo was taken.
    pub changed: bool,
    /// A folder per month, not per year.
    pub by_month: bool,
    /// The files that belong to another one go along with it.
    pub along: bool,
}

/// What a sort would do: each folder by name with its photos, the names a file has with the photos
/// that stay for it, how many files go along with another, the photos without a date by name, and how
/// many photos, files named after another and unfinished downloads stay.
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
    pub loading: usize,
}

/// The dialog while the dates are read. Without `photos` only the date of change can be picked.
pub fn form(c: Choice, photos: bool) -> Form {
    let width = CLIENT.0 - 2 * MARGIN;
    let right = CLIENT.0 - MARGIN;
    let cancel_x = right - BUTTON_W;
    let ok_x = cancel_x - BUTTON_GAP - BUTTON_W;
    let list = Rect::new(MARGIN, LIST_Y, width, LIST_H);
    let button = |x| Rect::new(x, BUTTONS_Y, BUTTON_W, BUTTON_H);
    let date = |id, x, label: String| Item::radio(id, x, 11, &label, "date");
    let by = |id, y, label: String| Item::radio(id, MARGIN, y, &label, "by");
    let mut items = vec![
        date(TAKEN, MARGIN, tr!("sortphotos-date-taken")).checked(!c.changed),
        date(CHANGED, CHANGED_X, tr!("sortphotos-date-modified")).checked(c.changed),
        by(YEAR, YEAR_Y, tr!("sortphotos-by-year")).checked(!c.by_month),
        by(MONTH, YEAR_Y + 22, tr!("sortphotos-by-month")).checked(c.by_month),
        Item::check(ALONG, MARGIN, ALONG_Y, &tr!("sortphotos-along")).checked(c.along),
        Item::label_at(
            FOLDERS_LABEL,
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
    items.extend(
        (0..)
            .zip(NOTES)
            .map(|(i, id)| Item::label_at(id, MARGIN, NOTES_Y + i * NOTE_ROW, width, "")),
    );
    items.extend([
        Item::button(OK, button(ok_x), &tr!("sortphotos-sort"), false, true),
        Item::button(CANCEL, button(cancel_x), &tr!("cancel"), true, false),
    ]);
    let mut form = Form::new(items);
    form.set_enabled(TAKEN, photos);
    set_reading(&mut form);
    form
}

pub fn choice(form: &Form) -> Choice {
    let checked = |id| form.checked(id) == Some(true);
    Choice {
        changed: checked(CHANGED),
        by_month: checked(MONTH),
        along: checked(ALONG),
    }
}

/// Says over the list that the sort is for the whole folder, for the date chosen.
pub fn set_whole(form: &mut Form) {
    let what = match choice(form).changed {
        true => "files",
        false => "photos",
    };
    form.set_text(FOLDERS_LABEL, &tr!("sortphotos-folders-whole", what = what));
}

/// No folders to show yet, as the dates are being read.
pub fn set_reading(form: &mut Form) {
    set_plan(form, &Plan::default());
    form.set_text(NOTES[0], &tr!("sortphotos-reading"));
}

/// Lists `plan`'s folders, those that cannot be made and the photos without a date greyed, and says
/// what stays. Sort is live only while a file moves.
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
    // Only a sort by the date of change has any, and it takes no date from a name.
    if plan.loading > 0 {
        notes.push(tr!("sortphotos-loading", count = plan.loading as i64));
    }
    if *plan == Plan::default() {
        notes.push(match choice(form).changed {
            true => tr!("sortphotos-no-files"),
            false => tr!("sortphotos-none"),
        });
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
            loading: 0,
        }
    }

    /// The dialog by year or by month.
    fn sorts(by_month: bool, along: bool) -> Form {
        let by = Choice {
            changed: false,
            by_month,
            along,
        };
        form(by, true)
    }

    fn enabled(f: &Form) -> bool {
        let ok = f.items.iter().find(|i| i.id == OK).map(|i| &i.control);
        matches!(ok, Some(Control::Button { enabled: true, .. }))
    }

    fn notes(f: &Form) -> [String; 5] {
        NOTES.map(|id| match f.item(id).map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            other => panic!("{id} is {other:?}"),
        })
    }

    #[test]
    fn the_date_of_change_is_the_only_choice_without_photos_and_the_form_keeps_each_choice() {
        for changed in [false, true] {
            let by = Choice {
                changed,
                by_month: !changed,
                along: changed,
            };
            assert_eq!(choice(&form(by, true)), by);
            for photos in [true, false] {
                let f = form(by, photos);
                let live = |id| match f.item(id).map(|i| &i.control) {
                    Some(Control::Check { enabled, .. } | Control::Radio { enabled, .. }) => {
                        *enabled
                    }
                    other => panic!("{id} is {other:?}"),
                };
                assert!(live(TAKEN) == photos);
                assert_eq!([CHANGED, YEAR, MONTH, ALONG].map(live), [true; 4]);
            }
        }
    }

    #[test]
    fn reading_the_dates_again_empties_the_list_and_greys_sort() {
        let mut f = sorts(false, true);
        set_plan(&mut f, &plan());
        assert!(enabled(&f));
        set_reading(&mut f);
        let Some(Control::ListBox { list, .. }) = f.item(FOLDERS).map(|i| &i.control) else {
            panic!("the list");
        };
        assert!(list.items.is_empty() && !enabled(&f));
        let reading = "Reading the dates of the files...";
        assert_eq!(notes(&f), [reading, "", "", "", ""]);
    }

    #[test]
    fn sort_is_live_once_a_plan_moves_a_photo() {
        let mut f = sorts(false, true);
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
        let mut f = sorts(false, true);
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
        let mut f = sorts(false, true);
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
        let mut f = sorts(false, true);
        set_plan(&mut f, &Plan::default());
        assert_eq!(
            notes(&f),
            ["This folder holds no photos or films.", "", "", "", ""]
        );
        f.set_check(TAKEN, false);
        f.set_check(CHANGED, true);
        set_plan(&mut f, &Plan::default());
        assert_eq!(notes(&f)[0], "This folder holds no files to sort.");
        let one = Plan {
            folders: vec![("2024".into(), 1)],
            companions: 1,
            ..Plan::default()
        };
        set_plan(&mut f, &one);
        assert_eq!(notes(&f)[0], "1 file named after another one stays.");
        set_plan(&mut f, &by_change());
        assert_eq!(notes(&f)[4], "2 downloads are not finished. They stay.");
    }

    /// The plan of a sort by the date of change with every note it can have.
    fn by_change() -> Plan {
        Plan {
            by_name: Vec::new(),
            loading: 2,
            ..plan()
        }
    }

    #[test]
    fn a_sort_of_the_whole_folder_says_so_for_the_date_chosen() {
        let mut f = sorts(false, true);
        let said = |f: &Form| match f.item(FOLDERS_LABEL).map(|i| &i.control) {
            Some(Control::Label { text, .. }) => text.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(said(&f), "The files move into these &folders:");
        set_whole(&mut f);
        let photos = "All photos and films of this folder go into these &folders:";
        assert_eq!(said(&f), photos);
        f.set_check(TAKEN, false);
        f.set_check(CHANGED, true);
        set_whole(&mut f);
        assert_eq!(said(&f), "All files of this folder go into these &folders:");
    }

    #[test]
    fn the_dialog_fits_its_text_under_every_interface() {
        let over = crate::interfaces::form_overflows(|_, _, _| {
            let mut f = sorts(true, true);
            set_plan(&mut f, &plan());
            let mut whole = f.clone();
            set_whole(&mut whole);
            let mut changed = f.clone();
            set_plan(&mut changed, &by_change());
            [("picked", f), ("whole", whole), ("changed", changed)]
                .map(|(name, f)| (name.into(), f))
                .into()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn the_dialog_is_pinned_reading_and_planned_in_every_look_at_scale_1_and_2() {
        crate::pins::fonts();
        let mut got = Vec::new();
        let mut planned = sorts(true, false);
        set_plan(&mut planned, &plan());
        let by_change = Choice {
            changed: true,
            by_month: true,
            along: true,
        };
        let mut no_photos = form(by_change, false);
        let bills = Plan {
            folders: vec![("2024-07".into(), 3), ("2024-08".into(), 1)],
            ..Plan::default()
        };
        set_plan(&mut no_photos, &bills);
        set_whole(&mut no_photos);
        let states = [
            ("reading", &sorts(false, true)),
            ("planned", &planned),
            ("no photos", &no_photos),
        ];
        for (state, f) in states {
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
