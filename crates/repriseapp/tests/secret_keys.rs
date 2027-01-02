//! A key typed or a text pasted into a password field leaves no copy of its text in freed memory. Its own binary, as
//! the check is a global allocator that scans every block it frees.

use repriseapp::keys::{dialog_key, form_input};
use repriseapp::{Ctx, Event, KeyInput};
use reprisekit::controls::form::{self, Form};
use reprisekit::raster::Rect;
use reprisekit::textedit::TextEdit;
use reprisekit::theme::Theme;
use std::cell::Cell;

/// What one key press types (a compose result can be several chars).
const NEEDLE: &[u8] = b"qZ7";

#[path = "../../reprisefs/tests/alloc/scanning.rs"]
mod scanning;
use scanning::{Scanning, copies_freed_by};

#[global_allocator]
static GLOBAL: Scanning = Scanning(|block| block.windows(NEEDLE.len()).any(|w| w == NEEDLE));

#[test]
fn what_goes_into_a_password_field_leaves_no_copy_in_freed_memory() {
    let planted = copies_freed_by(|| drop(std::hint::black_box(NEEDLE.to_vec())));
    assert_eq!(planted, 1, "the search sees a planted copy");
    let ctx = Ctx::for_tests(Theme::default());
    let left = copies_freed_by(|| {
        let mut form = Form::new(vec![form::Item::new(
            "pw",
            Rect::new(0, 0, 100, 20),
            form::Control::Edit { edit: TextEdit::secret(), first: Cell::new(0), enabled: true },
        )]);
        form.set_focus(Some(0));
        let typed = std::str::from_utf8(NEEDLE).unwrap();
        let key = KeyInput::pressed(0x71, Some(typed), repriseapp::Mods::default());
        form.key(dialog_key(&key).expect("an insert"));
        drop(key);
        assert_eq!(form.edit_text("pw"), "qZ7", "the key reached the field");
        form.ask_paste();
        form_input(&mut form, &Event::Pasted("qZ7 too".into()), &ctx);
        assert_eq!(form.edit_text("pw"), "qZ7qZ7 too");
    });
    assert_eq!(left, 0, "no freed block holds the typed text");
}
