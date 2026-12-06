//! User Accounts' nav row: Control Panel ▸ System ▸ User Accounts, Back and Forward greyed (the
//! window has one page). Control Panel and System start Settings and leave the window open;
//! their chevrons list the headings and System's rows.

use crate::AccountsApp;
use repriseapp::ctxmenu::{Popup, Step};
use repriseapp::navrow::{self as nav, panel};
use repriseapp::{Ctx, Event, Reply};
use reprisekit::controls::navrow;
use std::ffi::OsString;

/// User Accounts' desktop entry id, which its crumbs name.
pub(crate) const ME: &str = "reprise-accounts.desktop";
/// The theme icon the crumbs show.
const PLACE_ICON: &str = "system-users";

/// A menu the nav row opened, each row the command line it starts.
pub(crate) type NavMenu = Option<Popup<Vec<OsString>>>;

/// Whether the nav row shows under `ctx`'s look: where the frame's glass runs under the client.
pub(crate) fn glass(theme: &reprisekit::theme::Theme) -> bool {
    reprisekit::look::client_glass(theme, true).is_some()
}

fn spawn(argv: Option<Vec<OsString>>) -> Reply {
    match argv {
        Some(argv) => Reply {
            spawn: vec![argv],
            ..Reply::redraw()
        },
        None => Reply::redraw(),
    }
}

/// A crumb's target or the typed address ([`panel::row_target`]).
fn row_go(text: &str) -> Reply {
    spawn(panel::row_target(text).and_then(|t| t.argv(ME)))
}

impl AccountsApp {
    /// The row follows the look: on over the glass, with its crumbs, else off.
    pub(crate) fn sync_row(&mut self, ctx: &mut Ctx) {
        let h = match glass(&ctx.theme) {
            true => navrow::height(&ctx.theme.controls()),
            false => 0,
        };
        self.users.set_row(h);
        self.follow_row_icon(ctx);
        if self.users.row_height() > 0 && self.users.nav.row.crumbs.crumbs.is_empty() {
            panel::set_place(&mut self.users.nav, ME);
        }
    }

    /// Before each draw: the crumbs' icon follows the text size and the scale.
    pub(crate) fn follow_row_icon(&mut self, ctx: &mut Ctx) {
        if self.users.row_height() > 0 {
            self.users.nav.follow(&[PLACE_ICON], ctx);
        }
    }

    /// An event on the main window, the nav row's first: `Some` for what the row or its open
    /// menu took, else whether the row relit.
    pub(crate) fn nav_event(&mut self, ev: &Event, ctx: &Ctx) -> (Option<Reply>, bool) {
        if self.users.row_height() == 0 {
            return (None, false);
        }
        if let Some(menu) = self.nav_menu.as_mut() {
            let step = match ev {
                Event::Key(k) => Some(menu.key(k, ctx)),
                Event::Pointer(repriseapp::PointerInput::Press { x, y, .. }) => {
                    Some(menu.press(*x, *y, ctx))
                }
                Event::Pointer(repriseapp::PointerInput::Motion { x, y }) => {
                    Some(if menu.motion(*x, *y, ctx) {
                        Step::Redraw
                    } else {
                        Step::None
                    })
                }
                _ => None,
            };
            if let Some(step) = step {
                return (Some(self.menu_step(step)), false);
            }
        }
        let lay = self.users.nav.layout(ctx);
        let mut clip = Reply::none();
        let out = match ev {
            Event::Pointer(p) => match self.users.nav.pointer(p, &lay, ctx) {
                (Some(out), _) => out,
                (None, lit) => return (None, lit),
            },
            Event::Key(k) => {
                if self.users.nav.focus().is_some() {
                    clip = self.users.nav.clipboard(k);
                }
                match self.users.nav.key(k) {
                    Some(out) => out,
                    None => return (None, false),
                }
            }
            Event::Pasted(t) | Event::PastedPrimary(t) => match self.users.nav.paste(t) {
                Some(out) => out,
                None => return (None, false),
            },
            Event::KeyUp(k) => {
                self.users.nav.key_up(k);
                return (None, false);
            }
            Event::Focus(on) => {
                self.users.nav.keyboard(*on);
                return (None, true);
            }
            _ => return (None, false),
        };
        if self.users.nav.focus().is_some() {
            self.users.form.set_focus(None);
            self.users.list_focus = false;
        }
        (
            Some(self.nav_out(out, &lay, ctx).with_clipboard(clip)),
            false,
        )
    }

    pub(crate) fn nav_out(&mut self, out: nav::Out, lay: &navrow::Layout, ctx: &Ctx) -> Reply {
        match out {
            nav::Out::None => Reply::none(),
            nav::Out::Go(t) if panel::unknown(&t) => {
                let icon = self.users.nav.error_icon();
                self.error.show(&crate::title(), panel::not_found(&t), icon);
                self.users.nav.retype(&t);
                Reply::redraw()
            }
            nav::Out::Go(t) => row_go(&t),
            nav::Out::Menu(m, under) => {
                let rows = match m {
                    nav::Menu::Chevron(i) => panel::chevron(ME, i),
                    nav::Menu::Folded => self.users.nav.folded(lay, ctx),
                    nav::Menu::Recent => Vec::new(),
                };
                let rows = (rows.into_iter())
                    .map(|(m, t)| (m, t.and_then(|t| panel::Target::parse(&t)?.argv(ME))))
                    .collect();
                self.nav_menu = Popup::open(rows, under.x, under.bottom(), ctx, false);
                if self.nav_menu.is_none() {
                    self.users.nav.menu_closed();
                }
                Reply::redraw()
            }
            nav::Out::Leave => {
                self.users.focus_first();
                Reply::redraw()
            }
            nav::Out::Search => {
                self.users.filter();
                Reply::redraw()
            }
            nav::Out::Redraw | nav::Out::Back | nav::Out::Forward | nav::Out::Refresh => {
                Reply::redraw()
            }
        }
    }

    fn menu_step(&mut self, step: Step<Vec<OsString>>) -> Reply {
        if matches!(step, Step::Chosen(_) | Step::Closed) {
            self.nav_menu = None;
            self.users.nav.menu_closed();
        }
        match step {
            Step::Chosen(argv) => spawn(argv),
            Step::Closed | Step::Redraw => Reply::redraw(),
            Step::None => Reply::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_program_target_starts_nothing_and_a_typed_name_starts_it() {
        assert!(row_go("program:reprise-network.desktop").spawn.is_empty());
        assert!(!row_go("heading:system").spawn.is_empty());
        assert_eq!(
            row_go("Printers").spawn,
            [vec![OsString::from("reprise-printers")]]
        );
    }
}
