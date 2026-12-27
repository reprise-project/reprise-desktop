//! View > Choose Details...: a folder's Details columns in a [`ColumnPick`]. OK shows, orders and
//! sizes them as the header menu's ticks, a title drag and a divider drag would.

use crate::Explorer;
use crate::dialogs::Dialog;
use repriseapp::{Ctx, Reply};
use reprisekit::controls::columnpick::{ColumnPick, DOWN, Row, UP};
use reprisekit::controls::form::{self, CANCEL, OK};
use reprisekit::controls::shellview::{self, Field};
use reprisekit::tr;

pub type Pick = ColumnPick<Field>;

impl Explorer {
    pub(crate) fn choose_details(&mut self, ctx: &mut Ctx) -> Reply {
        if !self.folder_columns() {
            return Reply::none();
        }
        let order = self.settings.folder_order();
        let shown_w = |f: Field| {
            let at = self.sv.fields.iter().position(|&g| g == f)?;
            self.sv.columns.get(at).map(|c| c.width)
        };
        let rows = (shellview::columns(&order).into_iter().zip(order))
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
    use reprisekit::controls::columnpick;

    fn pick(ex: &mut Explorer) -> &mut Pick {
        match ex.dialogs.up_mut() {
            Some(Dialog::ChooseDetails(p)) => p,
            _ => panic!("Choose Details is up"),
        }
    }

    #[test]
    fn in_a_short_window_the_boxes_with_a_scroll_keep_their_buttons() {
        use repriseapp::Extended;
        use reprisekit::controls::filesheet::{ADV_OK, Subject};
        use reprisekit::raster::Canvas;
        type Open = fn(&mut Explorer, &mut Ctx);
        let dir = tempfile::tempdir().expect("a temp dir");
        let boxes: [(Open, _); 6] = [
            (|ex, ctx| _ = ex.run(Command::ChooseDetails, ctx), OK),
            (|ex, ctx| _ = ex.run(Command::OrganizeFavorites, ctx), form::CLOSE),
            (|ex, ctx| _ = ex.advanced_attributes(Subject::Folder, None, ctx), ADV_OK),
            (
                |ex, ctx| {
                    let u = repriseapp::unlock::Unlock::open("/dev/sdz1".into(), "Stick", ctx);
                    ex.raise(Dialog::Unlock(Box::new(u), crate::zipkey::Unlocks::Drive(None)));
                },
                form::CANCEL,
            ),
            (|ex, ctx| _ = ex.open_connect(ctx), form::CANCEL),
            (
                |ex, ctx| {
                    use crate::shares::tests::{connect_in, login};
                    let steps = connect_in(ex, "smb://nas/private", ctx);
                    let asks = reprisefs::netshare::mount::Step::Login(login(false));
                    steps.send(asks).expect("the connection listens");
                    ex.poll_connection(ctx);
                },
                form::CANCEL,
            ),
        ];
        for (open, last) in boxes {
            let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
            ex.sv.set_mode(shellview::Mode::Details);
            open(&mut ex, &mut ctx);
            let win = ex.dialog_win();
            let mut app = crate::tests::window(ex);
            ctx.size = (360, 240);
            let mut c = Canvas::new(360, 240);
            repriseapp::draw_window(&mut app, win, &mut c, &ctx);
            let form = app.drop_form(win).expect("its form").form;
            let r = form.rect(last).expect("its button");
            assert!(r.right() <= 360 && r.bottom() <= 240, "{last}: {r:?}");
        }
    }

    #[test]
    fn ok_shows_orders_and_sizes_the_columns_as_picked() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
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
        assert!(ex.dialogs.up().is_none());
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
        let (mut ctx, mut ex) = crate::tests::folder_window(dir.path());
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
