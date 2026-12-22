use super::{ICON_PX, LABEL_X, NAME, SEP_IDS, SEP_RIGHT, button, name_edit, sep};
use crate::classic::widgets::{BUTTON_H, BUTTON_W};
use crate::controls::form::{Form, Item};
use crate::pieart::{KEY, PIE_H, PIE_W, Slice};
use crate::raster::{Canvas, Rect};
use crate::text::escape_mnemonic;

/// What the General page of a mounted drive says, already worded. The drive's space is read off
/// its file system, so nothing on the page walks the files on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveFacts {
    pub type_name: String,
    pub file_system: String,
    pub used: String,
    pub free: String,
    pub capacity: String,
    /// The bytes used and the drive's size, which the pie shares out; no pie at size 0.
    pub space: (u64, u64),
    /// The block device, `/dev/...`.
    pub device: String,
    /// A removable drive: the page offers Eject.
    pub eject: bool,
    /// The volume's label, for a drive whose label can change: the name row is a field holding
    /// it.
    pub label: Option<String>,
}

pub const EJECT: &str = "eject";

pub const DRIVE_SHEET_H: i32 = 418;
const DRIVE_ICON_Y: i32 = 40;
const DRIVE_NAME: (i32, i32) = (63, 47);
const DRIVE_FIELD: Rect = Rect::new(63, 44, SEP_RIGHT - 63, 23);
const DRIVE_VALUE_X: i32 = 115;
const DRIVE_SEPS: [i32; 3] = [81, 161, 220];
const DRIVE_BLOCKS: [i32; 3] = [94, 174, 233];
const DRIVE_PITCH: i32 = 21;
/// The Used and Free labels sit right of their key squares, which stand a pixel above the text.
const KEY_GAP: i32 = 6;
const KEY_DY: i32 = 1;
const PIE_Y: i32 = 255;
const EJECT_X: i32 = 265;

/// Only the label of a drive that takes one can be changed. A drive with a size gets the pie,
/// centred under the Capacity row, and key squares before the Used and Free labels; a removable
/// drive gets Eject beside the pie.
pub fn drive_page(facts: &DriveFacts, name: &str, icon: Option<Canvas>) -> Form {
    let mut items = vec![
        Item::picture(
            "icon",
            Rect::new(LABEL_X, DRIVE_ICON_Y, ICON_PX, ICON_PX),
            icon,
        ),
        match &facts.label {
            Some(label) => name_edit(DRIVE_FIELD, label),
            None => Item::label_at(
                NAME,
                DRIVE_NAME.0,
                DRIVE_NAME.1,
                SEP_RIGHT - DRIVE_NAME.0,
                &escape_mnemonic(name),
            ),
        },
    ];
    for (id, y) in SEP_IDS.iter().zip(DRIVE_SEPS) {
        items.push(sep(id, y, SEP_RIGHT));
    }
    let [kind, space, capacity] = DRIVE_BLOCKS;
    let rows: [(&'static str, &'static str, String, &str, i32); 6] = [
        (
            "l_type",
            "v_type",
            tr!("filesheet-drive-type"),
            &facts.type_name,
            kind,
        ),
        (
            "l_fs",
            "v_fs",
            tr!("filesheet-drive-file-system"),
            &facts.file_system,
            kind + DRIVE_PITCH,
        ),
        (
            "l_device",
            "v_device",
            tr!("filesheet-drive-device"),
            &facts.device,
            kind + 2 * DRIVE_PITCH,
        ),
        (
            "l_used",
            "v_used",
            tr!("filesheet-drive-used-space"),
            &facts.used,
            space,
        ),
        (
            "l_free",
            "v_free",
            tr!("filesheet-drive-free-space"),
            &facts.free,
            space + DRIVE_PITCH,
        ),
        (
            "l_capacity",
            "v_capacity",
            tr!("filesheet-drive-capacity"),
            &facts.capacity,
            capacity,
        ),
    ];
    let (used, total) = facts.space;
    for (l, v, label, value, y) in rows {
        let key = match l {
            "l_used" => Some(("k_used", Slice::Used)),
            "l_free" => Some(("k_free", Slice::Free)),
            _ => None,
        };
        let x = match key.filter(|_| total > 0) {
            Some((id, slice)) => {
                items.push(Item::pie_key(id, LABEL_X, y - KEY_DY, slice));
                LABEL_X + KEY + KEY_GAP
            }
            None => LABEL_X,
        };
        items.push(Item::label_at(l, x, y, DRIVE_VALUE_X - x, &label));
        let w = SEP_RIGHT - DRIVE_VALUE_X;
        items.push(Item::label_at(
            v,
            DRIVE_VALUE_X,
            y,
            w,
            &escape_mnemonic(value),
        ));
    }
    if total > 0 {
        let x = (LABEL_X + SEP_RIGHT - PIE_W) / 2;
        let share = used as f64 / total as f64;
        items.push(Item::pie("pie", x, PIE_Y, share));
    }
    if facts.eject {
        let y = PIE_Y + (PIE_H - BUTTON_H) / 2;
        let rect = Rect::new(EJECT_X, y, BUTTON_W, BUTTON_H);
        items.push(button(EJECT, rect, &tr!("filesheet-drive-eject"), true));
    }
    let mut page = Form::new(items);
    // Enter closes the sheet, so it never starts on Eject.
    if page.focus() == page.index_of(EJECT) {
        page.set_focus(None);
    }
    page
}
