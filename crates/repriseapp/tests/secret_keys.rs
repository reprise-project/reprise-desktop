//! A key typed into a password field leaves no copy of its text in freed memory. Its own binary, as
//! the check is a global allocator that scans every block it frees.

use repriseapp::KeyInput;
use repriseapp::keys::dialog_key;
use reprisekit::controls::form::{self, Form};
use reprisekit::raster::Rect;
use reprisekit::textedit::{TextEdit, key_for};
use std::cell::Cell;

/// What one key press types (a compose result can be several chars).
const NEEDLE: &[u8] = b"qZ7";

#[path = "../../reprisefs/tests/alloc/scanning.rs"]
mod scanning;
use scanning::{Scanning, copies_freed_by};

#[global_allocator]
static GLOBAL: Scanning = Scanning(|block| block.windows(NEEDLE.len()).any(|w| w == NEEDLE));

#[test]
fn a_key_typed_into_a_password_field_leaves_no_copy_in_freed_memory() {
    let planted = copies_freed_by(|| drop(std::hint::black_box(NEEDLE.to_vec())));
    assert_eq!(planted, 1, "the search sees a planted copy");
    let left = copies_freed_by(|| {
        let mut form = Form::new(vec![form::Item::new(
            "pw",
            Rect::new(0, 0, 100, 20),
            form::Control::Edit { edit: TextEdit::secret(), first: Cell::new(0), enabled: true },
        )]);
        form.set_focus(Some(0));
        let utf8 = Some(String::from_utf8(NEEDLE.to_vec()).unwrap());
        let edit = key_for(0x71, false, false, utf8.as_deref());
        let key = KeyInput { sym: 0x71, utf8, mods: repriseapp::Mods::default(), edit };
        form.key(dialog_key(&key).expect("an insert"));
        drop(key);
        let form::Control::Edit { edit, .. } = &form.items[0].control else { unreachable!() };
        assert_eq!(edit.text(), "qZ7", "the key reached the field");
    });
    assert_eq!(left, 0, "no freed block holds the typed text");
}
