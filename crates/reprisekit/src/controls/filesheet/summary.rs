use super::{ROW_PITCH, SEP_TO_ROW, button, field_texts, moves};
use crate::classic::widgets::BUTTON_H;
use crate::controls::form::{Control, Form, Item};
use crate::raster::Rect;

pub const SUMMARY_IDS: [&str; 6] = [
    "sum_title",
    "sum_subject",
    "sum_author",
    "sum_category",
    "sum_keywords",
    "sum_comments",
];
pub const SUMMARY_ADVANCED: &str = "sum_advanced";
fn summary_labels() -> [String; 6] {
    [
        tr!("filesheet-summary-title"),
        tr!("filesheet-summary-subject"),
        tr!("filesheet-summary-author"),
        tr!("filesheet-summary-category"),
        tr!("filesheet-summary-keywords"),
        tr!("filesheet-summary-comments"),
    ]
}
const SUM_LABEL_X: i32 = 22;
const SUM_FIELD_X: i32 = 81;
const SUM_FIELD_W: i32 = 263;
const SUM_LABEL_DY: i32 = 3;
const SUM_ROWS: [i32; 5] = [41, 72, 103, 152, 183];
const SUM_FIELD_H: i32 = 21;
pub(super) const SUM_COMMENTS: Rect = Rect::new(81, 214, 263, 80);
const SUM_SEP: Rect = Rect::new(22, 137, 318, 2);
const SUM_ADVANCED: Rect = Rect::new(244, 305, 99, BUTTON_H);
const SUM_PHOTO_SEP: Rect = Rect::new(22, 340, 318, 2);

/// When a photo was taken and with what, as its own data says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PhotoFacts {
    pub taken: Option<String>,
    pub camera: Option<String>,
}

/// The Summary page on `values`, greyed for None, with `photo`'s facts below them.
pub fn summary_page(values: Option<&[String; 6]>, photo: &PhotoFacts) -> Form {
    let live = values.is_some();
    let value = |k: usize| values.map_or("", |v| v[k].as_str());
    let labels = summary_labels();
    let mut items = Vec::new();
    for (k, &y) in SUM_ROWS.iter().enumerate() {
        items.push(Item::label_at(
            ["sum_l0", "sum_l1", "sum_l2", "sum_l3", "sum_l4"][k],
            SUM_LABEL_X,
            y + SUM_LABEL_DY,
            SUM_FIELD_X - SUM_LABEL_X,
            &labels[k],
        ));
        items.push(Item::edit(
            SUMMARY_IDS[k],
            Rect::new(SUM_FIELD_X, y, SUM_FIELD_W, SUM_FIELD_H),
            value(k),
            live,
        ));
        if k == 2 {
            items.push(Item::new("sum_sep", SUM_SEP, Control::Separator));
        }
    }
    items.push(Item::label_at(
        "sum_l5",
        SUM_LABEL_X,
        SUM_COMMENTS.y + SUM_LABEL_DY,
        SUM_FIELD_X - SUM_LABEL_X,
        &labels[5],
    ));
    items.push(Item::memo(SUMMARY_IDS[5], SUM_COMMENTS, value(5), live));
    items.push(button(
        SUMMARY_ADVANCED,
        SUM_ADVANCED,
        &tr!("filesheet-summary-advanced"),
        false,
    ));
    let facts = [
        (
            "sum_l_taken",
            "sum_taken",
            tr!("filesheet-summary-taken"),
            &photo.taken,
        ),
        (
            "sum_l_camera",
            "sum_camera",
            tr!("filesheet-summary-camera"),
            &photo.camera,
        ),
    ];
    let mut y = SUM_PHOTO_SEP.y + SEP_TO_ROW;
    for (label_id, id, label, value) in facts {
        let Some(value) = value else {
            continue;
        };
        if y == SUM_PHOTO_SEP.y + SEP_TO_ROW {
            items.push(Item::new("sum_sep1", SUM_PHOTO_SEP, Control::Separator));
        }
        let label_w = SUM_FIELD_X - SUM_LABEL_X;
        items.push(Item::label_at(label_id, SUM_LABEL_X, y, label_w, &label));
        let value_at = Rect::new(SUM_FIELD_X, y, SUM_FIELD_W, ROW_PITCH);
        items.push(Item::lines(id, value_at, &[value]));
        y += ROW_PITCH;
    }
    Form::new(items)
}

pub fn summary_values(page: &Form) -> [String; 6] {
    field_texts(page, SUMMARY_IDS)
}

pub fn summary_moves(page: &Form, opened: &[String; 6]) -> Vec<(usize, String)> {
    moves(summary_values(page), opened)
}

pub fn summary_of(pages: &[Form]) -> Option<&Form> {
    pages.iter().find(|p| p.item(SUMMARY_IDS[0]).is_some())
}

pub fn no_summary_page() -> Form {
    Form::new(vec![
        Item::lines_at(
            "ns_text",
            22,
            44,
            310,
            &[
                &tr!("filesheet-summary-there-are-no-summary-properties-in"),
                "sources.",
            ],
        ),
        button(
            "ns_simple",
            Rect::new(244, 410, 99, BUTTON_H),
            &tr!("filesheet-summary-simple"),
            false,
        ),
    ])
}
