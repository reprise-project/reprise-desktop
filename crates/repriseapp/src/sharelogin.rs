//! The password box of a connection to a server ([`reprisefs::netshare::mount`]) and the words
//! around it, for Explorer and the file dialogs.

use reprisefs::netshare::Problem;
use reprisefs::netshare::mount::{Credentials, Login};
use reprisekit::controls::form::{self, Control, Form};
use reprisekit::controls::netconnect as nc;
use reprisekit::icontheme::IconCache;
use reprisekit::tr;

use crate::Ctx;
use crate::iconjobs::IconWaits;

/// Also what the boxes without a password are titled, so each names the server.
pub fn title(host: &str) -> String {
    tr!("shares-login-title-connect-to-host", host = host)
}

pub fn connecting(host: &str) -> String {
    tr!("shares-connecting-to-host", host = host)
}

/// Why connecting to `host` failed.
pub fn problem_text(problem: &Problem, host: &str) -> String {
    match problem {
        Problem::NoGio => tr!("shares-problem-no-gio"),
        Problem::UnknownHost => tr!("shares-problem-unknown-host", host = host),
        Problem::Unclear => tr!("shares-problem-unclear", host = host),
        Problem::Refused => tr!("shares-problem-refused", host = host),
        Problem::Denied => tr!("shares-problem-denied", host = host),
        Problem::NoAnswer => tr!("shares-problem-no-answer", host = host),
        Problem::NoFolder => tr!("shares-problem-no-folder"),
        Problem::Other(detail) => tr!("shares-problem-other", host = host, detail = detail),
    }
}

/// `text` wrapped to the boxes' message width at `ctx`'s text size, at most three lines.
pub fn wrapped(text: &str, ctx: &Ctx) -> Vec<String> {
    wrapped_to((nc::MSG_W, nc::MSG_LINES), text, ctx)
}

/// `text` wrapped to `width` design px at `ctx`'s text size, at most `most` lines.
pub fn wrapped_to((width, most): (i32, usize), text: &str, ctx: &Ctx) -> Vec<String> {
    let (forms, text) = (ctx.forms(), text.lines().filter(|l| !l.trim().is_empty()));
    let (width, px) = (forms.text.len(width), forms.fonts.size_px);
    let text = text.collect::<Vec<_>>().join("\n");
    reprisekit::text::wrap_capped(&ctx.text, &text, width, px, false, most)
}

pub struct LoginBox {
    pub form: Form,
    host: String,
    /// The message unwrapped, wrapped again at each text size.
    message: String,
    /// Why it asks again, or nothing.
    again: String,
    icon_px: i32,
    waits: IconWaits,
}

pub enum Answer {
    None,
    Redraw,
    Cancel,
    Login(Credentials),
}

impl LoginBox {
    pub fn open(l: &Login, host: &str, ctx: &mut Ctx) -> LoginBox {
        let login = nc::Login {
            lines: &wrapped(&l.message, ctx),
            user: &l.user,
            asks_user: l.asks_user,
            domain: l.domain.as_deref(),
            remember: l.remember,
        };
        let mut b = LoginBox {
            form: nc::login_form(&login, None),
            host: host.to_string(),
            message: l.message.clone(),
            again: if l.retry { nc::wrong() } else { String::new() },
            icon_px: ctx.forms().text.len(32),
            waits: IconWaits::default(),
        };
        b.wear_icon(&mut ctx.icons);
        b
    }

    pub fn title(&self) -> String {
        title(&self.host)
    }

    /// At 100% text.
    pub fn design_size(&self) -> (i32, i32) {
        nc::login_client(self.form.item(nc::DOMAIN).is_some())
    }

    pub fn rewrap(&mut self, ctx: &Ctx) {
        self.form.set_lines("message", &wrapped(&self.message, ctx));
    }

    /// Whether the icon landed that a stand-in stood for.
    pub fn land_icon(&mut self, icons: &mut IconCache) -> bool {
        let landed = self.waits.landed(icons);
        if landed {
            self.wear_icon(icons);
        }
        landed
    }

    fn wear_icon(&mut self, icons: &mut IconCache) {
        let (names, px) = ([nc::LOGIN_ICON], self.icon_px);
        self.waits = IconWaits::default();
        let icon = (self.waits.first(icons, &names, px))
            .or_else(|| Some(reprisekit::art::standin::draw(&names, px, icons.scale())));
        if let Some(it) = self.form.item_mut("icon")
            && let Control::Picture { canvas, .. } = &mut it.control
        {
            *canvas = icon;
        }
    }

    /// Read as the box draws.
    pub fn set_caps_lock(&mut self, on: bool) {
        // One line: Caps Lock's note stands in for the other until it goes.
        let caps = on.then(|| reprisekit::kit_tr!("caps-lock-on"));
        self.form.set_text(nc::STATUS, caps.as_ref().unwrap_or(&self.again));
    }

    /// `out` is what the form made of an event. The password leaves the box with its answer.
    pub fn answered(&mut self, out: form::Event) -> Answer {
        if self.form.take_retype() {
            nc::wipe(&mut self.form);
            self.again = reprisekit::kit_tr!("keys-too-early");
            return Answer::Redraw;
        }
        match out {
            form::Event::Changed(_) => {
                nc::follow(&mut self.form);
                Answer::Redraw
            }
            form::Event::Pressed(form::CANCEL) | form::Event::Cancel => Answer::Cancel,
            form::Event::Pressed(form::OK) | form::Event::Default => {
                if self.form.enabled(form::OK) != Some(true) {
                    return Answer::None;
                }
                let login = Credentials {
                    user: self.form.edit_text(nc::USER).to_string(),
                    domain: self.form.edit_text(nc::DOMAIN).to_string(),
                    password: self.form.edit_text(nc::PASSWORD).to_string().into(),
                    remember: self.form.checked(nc::REMEMBER) == Some(true),
                };
                nc::set_busy(&mut self.form, true, &tr!("shares-connect-answered-connecting"));
                nc::wipe(&mut self.form);
                Answer::Login(login)
            }
            form::Event::None => Answer::None,
            _ => Answer::Redraw,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_hands_over_what_was_typed_and_leaves_no_password_in_the_box() {
        let theme = reprisekit::theme::Theme::default();
        let text = reprisekit::text::TextRenderer::load(&theme.fonts);
        let icons = IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[]));
        let mut ctx = Ctx::new(theme, text.into(), icons, crate::waker());
        let asked = Login {
            message: "Password required for share private on nas".into(),
            user: "alice".into(),
            asks_user: true,
            domain: Some("HOME".into()),
            retry: false,
            remember: nc::Remember::Offered,
        };
        let mut b = LoginBox::open(&asked, "nas", &mut ctx);
        b.form.show_edit_text(nc::PASSWORD, "secret");
        let Answer::Login(login) = b.answered(form::Event::Default) else {
            panic!("OK answers");
        };
        let typed = (login.user.as_str(), login.domain.as_str(), login.password.as_str());
        assert_eq!((typed, login.remember), (("alice", "HOME", "secret"), false));
        assert_eq!(b.form.edit_text(nc::PASSWORD), "");
        assert!(matches!(b.answered(form::Event::Default), Answer::None), "sent once");
    }
}
