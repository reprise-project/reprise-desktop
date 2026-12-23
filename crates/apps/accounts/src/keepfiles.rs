//! Keep Files: who gets the files of an account that is deleted, an administrator as root or
//! another account of the computer.

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Control, Form, Hit, Item, Part};
use reprisekit::controls::listbox::ListBox;
use reprisekit::pointer::{Click, DoubleClick};
use reprisekit::raster::Rect;
use reprisekit::{kit_tr, person, tr};

use crate::acct::{Files, Op, User};

pub const CLIENT: (i32, i32) = (360, 236);

const WHO: &str = "who";
const OK: &str = "ok";
const CANCEL: &str = "cancel";

const X: i32 = 12;
const W: i32 = CLIENT.0 - 2 * X;
const LIST_Y: i32 = 82;

pub enum Outcome {
    None,
    Redraw,
    Delete(Op),
    Cancel,
}

pub struct KeepFiles {
    pub form: Form,
    pub uid: u32,
    /// The user names of the list's rows after its first, root.
    people: Vec<String>,
    clicks: DoubleClick<Option<(usize, Part)>>,
}

impl KeepFiles {
    /// Asks about the files of `gone`, of the accounts `rows`.
    pub fn new(gone: &User, rows: &[User]) -> KeepFiles {
        let others = || rows.iter().filter(|u| u.uid != gone.uid);
        let named = others().map(|u| person::named(&u.real_name, &u.login));
        let (names, keep) = std::iter::once((tr!("keep-files-root"), 0))
            .chain(named.map(|n| (n.text, n.keep)))
            .unzip();
        let list = ListBox {
            keep,
            ..ListBox::new(names, Some(0))
        };
        let by = CLIENT.1 - X - BUTTON_H;
        let cancel_x = CLIENT.0 - X - BUTTON_W;
        let intro = tr!("keep-files-intro");
        let mut form = Form::new(vec![
            Item::lines_at("intro", X, 12, W, &intro.lines().collect::<Vec<_>>()),
            Item::label("home", Rect::new(X, 42, W, 16), &gone.home),
            Item::label_at("who_l", X, 62, W, &tr!("keep-files-who")),
            Item::new(
                WHO,
                Rect::new(X, LIST_Y, W, by - X - LIST_Y),
                Control::ListBox {
                    list,
                    icons: Vec::new(),
                },
            ),
            Item::button(
                OK,
                Rect::new(cancel_x - 6 - BUTTON_W, by, BUTTON_W, BUTTON_H),
                &kit_tr!("ok"),
                true,
                true,
            ),
            Item::button_at(CANCEL, cancel_x, by, BUTTON_W, &kit_tr!("cancel"), true),
        ]);
        form.focus_id(WHO);
        KeepFiles {
            form,
            uid: gone.uid,
            people: others().map(|u| u.login.clone()).collect(),
            clicks: DoubleClick::default(),
        }
    }

    /// Whether the dialog still names what `rows` has: its account and the others.
    pub fn lists(&self, rows: &[User]) -> bool {
        let (gone, others): (Vec<_>, Vec<_>) = rows.iter().partition(|u| u.uid == self.uid);
        gone.len() == 1 && others.iter().map(|u| &u.login).eq(&self.people)
    }

    /// OK carries the administrator shield unless the user is an `admin`.
    pub fn shield(&mut self, admin: bool) {
        self.form.set_shield(OK, !admin);
    }

    /// The account picked, None for root.
    fn to(&self) -> Option<String> {
        match self.form.item(WHO).map(|i| &i.control) {
            Some(Control::ListBox { list, .. }) => {
                self.people.get(list.selected?.checked_sub(1)?).cloned()
            }
            _ => None,
        }
    }

    /// A left press on `hit` at `at`. A double click on a row chooses it.
    pub fn press(&mut self, hit: Option<Hit>, at: Click) -> Outcome {
        let ev = match self.clicks.press(hit.map(|h| (h.item, h.part)), at) {
            true => self.form.double_click(hit),
            false => self.form.click(hit),
        };
        self.event(ev)
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed(OK) | form::Event::Default => Outcome::Delete(Op::Delete {
                uid: self.uid,
                files: match self.to() {
                    None => Files::Keep,
                    Some(to) => Files::Give(to),
                },
            }),
            form::Event::Pressed(CANCEL) | form::Event::Cancel => Outcome::Cancel,
            form::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(uid: u32, login: &str, name: &str) -> User {
        User {
            uid,
            login: login.into(),
            real_name: name.into(),
            home: format!("/srv/{login}"),
            ..Default::default()
        }
    }

    fn dialog() -> KeepFiles {
        let rows = [
            user(1000, "jo", "Jo Doe"),
            user(1001, "al", ""),
            user(1002, "mia", "Mia Long"),
        ];
        KeepFiles::new(&rows[1], &rows)
    }

    fn list(d: &mut KeepFiles) -> &mut ListBox {
        match d.form.item_mut(WHO).map(|i| &mut i.control) {
            Some(Control::ListBox { list, .. }) => list,
            _ => panic!("no list"),
        }
    }

    #[test]
    fn the_files_go_to_root_or_to_the_picked_account_but_never_to_the_deleted_one() {
        let mut d = dialog();
        assert_eq!(
            list(&mut d).items,
            ["An administrator, as root", "Jo Doe (jo)", "Mia Long (mia)"]
        );
        for (row, files) in [
            (0, Files::Keep),
            (1, Files::Give("jo".into())),
            (2, Files::Give("mia".into())),
        ] {
            list(&mut d).selected = Some(row);
            let Outcome::Delete(op) = d.event(form::Event::Default) else {
                panic!("OK deletes")
            };
            assert_eq!(op, Op::Delete { uid: 1001, files });
        }
    }

    #[test]
    fn a_row_too_long_for_the_list_keeps_its_user_name() {
        let mut d = dialog();
        let list = list(&mut d);
        let kept: Vec<_> = (list.items.iter().zip(&list.keep))
            .map(|(row, keep)| &row[row.len() - keep..])
            .collect();
        assert_eq!(kept, ["", " (jo)", " (mia)"]);
    }

    #[test]
    fn the_dialog_lists_the_accounts_until_one_comes_or_goes() {
        let d = dialog();
        let mut rows = vec![
            user(1000, "jo", ""),
            user(1001, "al", ""),
            user(1002, "mia", ""),
        ];
        assert!(d.lists(&rows));
        rows.remove(1);
        assert!(!d.lists(&rows), "the deleted account is gone already");
        rows[1] = user(1001, "al", "");
        assert!(!d.lists(&rows), "mia is gone");
    }

    #[test]
    fn the_dialog_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            let mut d = dialog();
            d.shield(false);
            vec![("keep files".into(), d.form.clone())]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }
}
