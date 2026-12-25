//! A secret `TextEdit` never hands the allocator a block that still holds
//! the typed text. Its own binary, because the check is a global allocator
//! that scans every block as it is freed.

use reprisekit::controls::form::{self, Form};
use reprisekit::raster::Rect;
use reprisekit::textedit::{EditKey, TextEdit};
use std::cell::Cell;

/// Every copy the edit could leave behind (a clone, an undo op, a buffer outgrown) starts with it.
const NEEDLE: &[u8] = b"qZ7";

#[path = "../../reprisefs/tests/alloc/scanning.rs"]
mod scanning;
use scanning::{Scanning, copies_freed_by};

#[global_allocator]
static GLOBAL: Scanning = Scanning(|block| block.windows(NEEDLE.len()).any(|w| w == NEEDLE));

#[test]
fn a_secret_edit_leaves_no_copy_of_its_text_in_freed_memory() {
    let planted = copies_freed_by(|| drop(std::hint::black_box(NEEDLE.to_vec())));
    assert_eq!(planted, 1, "the search sees a planted copy");
    let left = copies_freed_by(|| {
        {
            let mut edit = TextEdit::secret();
            for c in "qZ7".chars().chain(std::iter::repeat_n('x', 600)) {
                edit.key(EditKey::Insert(c.to_string()));
                edit.place(1, true);
                edit.place(edit.text().len(), false);
            }
            edit.key(EditKey::Backspace { word: false });
            edit.key(EditKey::Home { select: false });
            edit.key(EditKey::Delete { word: false });
            edit.key(EditKey::Undo);
            edit.paste("qZ7 pasted", &[]);
            assert!(edit.text().contains("Z7"), "the edits reached the field");
        }
        {
            let mut form = Form::new(vec![form::Item::new(
                "pw",
                Rect::new(0, 0, 100, 20),
                form::Control::Edit {
                    edit: TextEdit::secret(),
                    first: Cell::new(0),
                    enabled: true,
                },
            )]);
            form.paste(String::from("qZ7 pasted\nnext"));
        }
    });
    assert_eq!(left, 0, "no freed block holds the secret");
}
