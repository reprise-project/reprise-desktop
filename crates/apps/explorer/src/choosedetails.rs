//! View > Choose Details...: a folder's Details columns in a [`ColumnPick`], every one in the
//! folder order with the shown ones ticked, each with its width. OK shows, orders and sizes them
//! as the header menu's ticks, a title drag and a divider drag would.

use crate::Explorer;
use crate::dialogs::Dialog;
use crate::settings;
use repriseapp::{Ctx, Reply};
use reprisekit::controls::columnpick::{CANCEL, ColumnPick, DOWN, OK, Row, UP};
use reprisekit::controls::form;
use reprisekit::controls::shellview::Field;
use reprisekit::tr;

pub type Pick = ColumnPick<Field>;

impl Explorer {
    /// Opens Choose Details over a folder's listing.
    pub(crate) fn choose_details(&mut self, ctx: &mut Ctx) -> Reply {
        if !self.folder_columns() {
            return Reply::none();
        }
        let order = self.settings.folder_order();
        let shown_w = |f: Field| {
            let at = self.sv.fields.iter().position(|&g| g == f)?;
            self.sv.columns.get(at).map(|c| c.width)
        };
        let rows = (settings::columns_for(&order).into_iter().zip(order))
            .map(|(c, f)| Row {
                id: f,
                label: c.title,
                shown: !self.settings.is_hidden(f),
                width: Some(shown_w(f).or(self.settings.width(f)).unwrap_or(c.width)),
            })
            .collect();
        let mut pick = ColumnPick::new(&tr!("choose-details-intro"), rows);
        let forms = ctx.forms();
        pick.fit_text(&ctx.text, forms.fonts.size_px, forms.text);
        pick.form = self.built(pick.form);
        self.raise(Dialog::ChooseDetails(Box::new(pick)))
    }

    pub(crate) fn choose_details_answered(&mut self, out: form::Event, ctx: &mut Ctx) -> Reply {
        let Some(Dialog::ChooseDetails(p)) = self.dialogs.up_mut() else {
            return Reply::none();
        };
        match out {
            form::Event::Cancel | form::Event::Pressed(CANCEL) => self.dismiss_up(ctx),
            form::Event::Default | form::Event::Pressed(OK) => {
                let rows = p.rows();
                self.take_up();
                self.apply_details(&rows);
                self.read_song_cells(ctx);
                Reply::redraw_all()
            }
            form::Event::Pressed(id @ (UP | DOWN)) => {
                p.move_picked(id == UP);
                Reply::redraw()
            }
            form::Event::Changed(_) => {
                p.follow();
                Reply::redraw()
            }
            form::Event::None => Reply::none(),
            _ => Reply::redraw(),
        }
    }

    /// Shows the ticked columns of `rows` in its order at its widths, if the listing is still a
    /// folder's.
    fn apply_details(&mut self, rows: &[(Field, bool, Option<i32>)]) {
        if !self.folder_columns() {
            return;
        }
        let order: Vec<Field> = rows.iter().map(|&(f, ..)| f).collect();
        self.settings.keep_order(&order);
        let mut widths = Vec::new();
        for &(f, on, w) in rows {
            self.settings.set_hidden(f, !on);
            match (on, w) {
                (true, Some(w)) => widths.push((f, w)),
                (false, Some(w)) => self.settings.keep_width(f, w),
                _ => {}
            }
        }
        self.relay_folder_columns(&widths);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Command;
    use crate::place::Place;
    use crate::tests::{test_ctx, test_explorer};
    use reprisekit::controls::{columnpick, shellview};

    fn pick(ex: &mut Explorer) -> &mut Pick {
        match ex.dialogs.up_mut() {
            Some(Dialog::ChooseDetails(p)) => p,
            _ => panic!("Choose Details is up"),
        }
    }

    #[test]
    fn ok_shows_orders_and_sizes_the_columns_as_picked() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.sv.set_mode(shellview::Mode::Details);
        ex.run(Command::ToggleColumn(Field::Kind), &mut ctx);
        ex.run(Command::ChooseDetails, &mut ctx);
        let p = pick(&mut ex);
        assert_eq!(
            p.rows().iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(),
            [
                (Field::Name, true),
                (Field::Size, true),
                (Field::Kind, false),
                (Field::Modified, true)
            ],
            "every column in the folder order, the hidden one unticked"
        );
        p.select(Field::Modified);
        assert!(p.move_picked(true));
        assert!(p.move_picked(true));
        p.tick(Field::Kind, true);
        p.tick(Field::Size, false);
        p.select(Field::Kind);
        p.form.focus_id(columnpick::WIDTH);
        let typed = p.form.key(form::Key::Up);
        ex.choose_details_answered(typed, &mut ctx);
        let kind_w = match pick(&mut ex).rows().iter().find(|r| r.0 == Field::Kind) {
            Some(&(_, _, Some(w))) => w,
            _ => panic!("Type has a width"),
        };
        ex.choose_details_answered(form::Event::Pressed(OK), &mut ctx);
        assert!(ex.dialogs.up().is_none(), "OK closes it");
        assert_eq!(ex.sv.fields, [Field::Name, Field::Modified, Field::Kind]);
        assert_eq!(ex.sv.columns[2].width, kind_w);
        assert_eq!(ex.settings.width(Field::Kind), Some(kind_w));
        assert_eq!(
            ex.settings.folder_order(),
            [Field::Name, Field::Modified, Field::Size, Field::Kind]
        );
        assert!(ex.settings.is_hidden(Field::Size));
    }

    #[test]
    fn cancel_changes_nothing() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let saved = ex.settings.clone();
        ex.run(Command::ChooseDetails, &mut ctx);
        let p = pick(&mut ex);
        p.tick(Field::Size, false);
        p.select(Field::Modified);
        p.move_picked(true);
        ex.choose_details_answered(form::Event::Pressed(CANCEL), &mut ctx);
        assert!(ex.dialogs.up().is_none());
        assert_eq!(ex.settings, saved);
        assert_eq!(ex.sv.fields, shellview::details_fields());
    }
}
