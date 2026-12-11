//! Bluetooth Pairing Request: the modal box for a pairing the Add wizard is not running. Closing it
//! unanswered refuses the request. A request the user did not start from Settings is a consent
//! form: it starts on its refusing answer, Enter refuses a typed PIN or passkey, and it trusts the
//! device only through its "trust" box. A code to type on such a device shows only after Allow.

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::text::TextRenderer;
use reprisekit::theme::Theme;
use reprisekit::tr;

use crate::bz::{AgentRequest, Answer, Ask};
use crate::passkey;

pub const CLIENT: (i32, i32) = (380, 200);
const BODY: Rect = Rect::new(12, 12, CLIENT.0 - 24, CLIENT.1 - 24 - BUTTON_H - 12);
const OK: &str = "ok";
const CANCEL: &str = "cancel";
const TRUST: &str = "trust";

pub struct PairDialog {
    pub req: AgentRequest,
    pub form: Form,
    /// The user started this pairing from Settings.
    started: bool,
    /// The shown code's form, held back while `form` asks whether to allow the pairing.
    code: Option<Form>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Answered(Answer),
    Done,
    /// Closed without allowing a pairing the device started: cancel it and end the link.
    Refused,
}

/// The box's form for `ask`. `refusable` makes Cancel live; `trust` adds the "trust" box. A PIN
/// or passkey the user did not start is typed with Cancel as the default button.
fn build(
    ask: &Ask,
    name: &str,
    started: bool,
    refusable: bool,
    trust: bool,
    text: &TextRenderer,
    forms: &Theme,
) -> Form {
    let mut items = passkey::items(ask, name, BODY, text, forms, started);
    if trust {
        let y = items
            .iter()
            .map(|i| i.rect.bottom())
            .max()
            .unwrap_or(BODY.y)
            + 10;
        items.push(Item::check(TRUST, BODY.x, y, &tr!("pair-trust")));
    }
    let y = CLIENT.1 - 12 - BUTTON_H;
    let cancel_default = !started && matches!(ask, Ask::PinCode | Ask::Passkey);
    items.push(Item::button(
        OK,
        Rect::new(CLIENT.0 - 12 - 2 * BUTTON_W - 6, y, BUTTON_W, BUTTON_H),
        &reprisekit::kit_tr!("ok"),
        true,
        !cancel_default,
    ));
    items.push(Item::button(
        CANCEL,
        Rect::new(CLIENT.0 - 12 - BUTTON_W, y, BUTTON_W, BUTTON_H),
        &reprisekit::kit_tr!("cancel"),
        refusable,
        cancel_default,
    ));
    Form::new(items)
}

impl PairDialog {
    pub fn new(
        req: AgentRequest,
        name: &str,
        started: bool,
        text: &TextRenderer,
        forms: &Theme,
    ) -> PairDialog {
        let waits = req.done.is_some();
        let code =
            (!started && !waits).then(|| build(&req.ask, name, false, false, false, text, forms));
        let mut form = match code {
            Some(_) => build(&Ask::Authorize, name, false, true, false, text, forms),
            None => build(
                &req.ask,
                name,
                started,
                waits,
                !started && waits,
                text,
                forms,
            ),
        };
        if !started {
            form.set_consent();
        }
        let mut d = PairDialog {
            req,
            form,
            started,
            code,
        };
        d.sync();
        d
    }

    /// Whether accepting should trust the device, so it may connect its services on its own.
    pub fn trusts(&self) -> bool {
        self.started || self.form.checked(TRUST) == Some(true)
    }

    /// What closing the box means: a refusal while it still asks to allow the pairing.
    pub fn close(&self) -> Outcome {
        if self.code.is_some() {
            Outcome::Refused
        } else {
            Outcome::Done
        }
    }

    fn ok_live(&self) -> bool {
        self.req.done.is_none() || passkey::ready(&self.req.ask, &self.form)
    }

    fn sync(&mut self) {
        let live = self.ok_live();
        self.form.set_enabled(OK, live);
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed(OK) | form::Event::Default => {
                if !self.ok_live() {
                    return Outcome::None;
                }
                if self.code.is_some() {
                    let allowed =
                        passkey::answer(&Ask::Authorize, &self.form) == Some(Answer::Accept);
                    return match self.code.take_if(|_| allowed) {
                        Some(code) => {
                            self.form = code;
                            Outcome::Redraw
                        }
                        None => Outcome::Refused,
                    };
                }
                match passkey::answer(&self.req.ask, &self.form) {
                    Some(a) if self.req.done.is_some() => {
                        self.req.answer(a.clone());
                        Outcome::Answered(a)
                    }
                    _ => Outcome::Done,
                }
            }
            form::Event::Pressed(CANCEL) | form::Event::Cancel => self.close(),
            form::Event::Changed(_) => {
                self.sync();
                Outcome::Redraw
            }
            form::Event::None => Outcome::None,
            _ => Outcome::Redraw,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::text::TextRenderer;
    use reprisekit::theme::{FontConfig, Theme};

    fn dialog(ask: Ask) -> (PairDialog, async_channel::Receiver<Answer>) {
        asked(ask, true)
    }

    /// A box for `ask`; `started` when the user started the pairing from Settings.
    fn asked(ask: Ask, started: bool) -> (PairDialog, async_channel::Receiver<Answer>) {
        let (done, wait) = async_channel::bounded(1);
        let req = AgentRequest {
            device: "/d/1".into(),
            ask,
            done: Some(done),
        };
        let text = TextRenderer::load(&FontConfig::default());
        (
            PairDialog::new(req, "Pad", started, &text, &Theme::default()),
            wait,
        )
    }

    /// The box fits its text for each request under every interface and text size.
    #[test]
    fn the_box_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, forms, text| {
            [
                Ask::PinCode,
                Ask::Passkey,
                Ask::ShowPin("0000".into()),
                Ask::ShowPasskey(123_456),
                Ask::Confirm(123_456),
                Ask::Authorize,
            ]
            .into_iter()
            .flat_map(|ask| {
                [false, true].map(|started| {
                    let name = format!("{ask:?} started={started}");
                    let req = AgentRequest {
                        device: "/d/1".into(),
                        ask: ask.clone(),
                        done: None,
                    };
                    let d = PairDialog::new(req, "Pad", started, text, forms);
                    (name, d.code.unwrap_or(d.form))
                })
            })
            .collect()
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }

    #[test]
    fn ok_answers_and_cancel_drops() {
        let (mut d, wait) = dialog(Ask::Confirm(7));
        assert_eq!(
            d.event(form::Event::Pressed(OK)),
            Outcome::Answered(Answer::Accept)
        );
        assert_eq!(wait.try_recv(), Ok(Answer::Accept));
        let (mut d, wait) = dialog(Ask::Authorize);
        assert_eq!(d.event(form::Event::Cancel), Outcome::Done);
        drop(d);
        assert!(wait.try_recv().is_err(), "closed unanswered");
    }

    #[test]
    fn a_request_nobody_started_refuses_by_default() {
        for ask in [Ask::Confirm(7), Ask::Authorize] {
            let (mut d, wait) = asked(ask.clone(), false);
            assert_eq!(
                d.event(form::Event::Default),
                Outcome::Answered(Answer::Reject),
                "{ask:?}"
            );
            assert_eq!(wait.try_recv(), Ok(Answer::Reject));
        }
    }

    #[test]
    fn keys_typed_without_alt_never_accept_or_trust_a_request_nobody_started() {
        use reprisekit::controls::form::Key;
        for ask in [Ask::Confirm(7), Ask::Authorize] {
            let (mut d, wait) = asked(ask.clone(), false);
            let mut out = Outcome::None;
            for k in [
                Key::Char('m'),
                Key::Char('a'),
                Key::Char('y'),
                Key::Up,
                Key::Tab { back: false },
                Key::Space,
                Key::Enter,
            ] {
                let e = d.form.key(k);
                out = d.event(e);
                if out != Outcome::Redraw && out != Outcome::None {
                    break;
                }
            }
            assert_eq!(out, Outcome::Answered(Answer::Reject), "{ask:?}");
            assert_eq!(wait.try_recv(), Ok(Answer::Reject), "{ask:?}");
            assert!(!d.trusts(), "{ask:?}: the trust box stays clear");
        }
    }

    #[test]
    fn typed_keys_and_enter_refuse_an_unsolicited_pin_or_passkey() {
        use reprisekit::controls::form::Key;
        use reprisekit::textedit::EditKey;
        for ask in [Ask::PinCode, Ask::Passkey] {
            let (mut d, wait) = asked(ask.clone(), false);
            for ch in ['1', '2', '3', '4'] {
                let e = d.form.key(Key::Edit(EditKey::Insert(ch.to_string())));
                assert_eq!(
                    d.event(e),
                    Outcome::Redraw,
                    "{ask:?}: {ch} goes into the field"
                );
            }
            assert!(
                passkey::ready(&ask, &d.form),
                "{ask:?}: 1234 is a valid answer"
            );
            let e = d.form.key(Key::Enter);
            assert_eq!(d.event(e), Outcome::Done, "{ask:?}: Enter presses Cancel");
            drop(d);
            assert!(
                wait.try_recv().is_err() && wait.is_closed(),
                "{ask:?}: closed with no answer"
            );
        }
    }

    #[test]
    fn a_click_on_ok_sends_an_unsolicited_pin() {
        let (mut d, wait) = asked(Ask::PinCode, false);
        crate::props::set_edit(&mut d.form, passkey::CODE, "0000");
        d.event(form::Event::Changed(passkey::CODE));
        let want = Answer::Pin("0000".into());
        assert_eq!(
            d.event(form::Event::Pressed(OK)),
            Outcome::Answered(want.clone())
        );
        assert_eq!(wait.try_recv(), Ok(want));
    }

    /// A box for a code to type on the device, which waits for no answer.
    fn showing(ask: Ask, started: bool) -> PairDialog {
        let req = AgentRequest {
            device: "/d/1".into(),
            ask,
            done: None,
        };
        let text = TextRenderer::load(&FontConfig::default());
        PairDialog::new(req, "Pad", started, &text, &Theme::default())
    }

    #[test]
    fn an_unsolicited_code_shows_only_after_allow() {
        use reprisekit::controls::form::Key;
        for ask in [Ask::ShowPin("0000".into()), Ask::ShowPasskey(123_456)] {
            let mut d = showing(ask.clone(), false);
            assert!(d.form.item("shown").is_none(), "{ask:?}: no code yet");
            assert!(d.form.item(TRUST).is_none(), "{ask:?}: nothing to trust");
            assert_eq!(d.event(form::Event::Default), Outcome::Refused, "{ask:?}");
            assert_eq!(d.close(), Outcome::Refused, "{ask:?}");
            assert_eq!(d.event(form::Event::Cancel), Outcome::Refused, "{ask:?}");

            let e = d.form.key(Key::Access('a'));
            d.event(e);
            assert_eq!(d.event(form::Event::Pressed(OK)), Outcome::Redraw);
            assert!(d.form.item("shown").is_some(), "{ask:?}: the code shows");
            assert_eq!(
                d.close(),
                Outcome::Done,
                "{ask:?}: allowed, closing only closes"
            );
            assert_eq!(d.event(form::Event::Pressed(OK)), Outcome::Done);
            assert!(!d.trusts());
        }
    }

    #[test]
    fn a_started_pairing_shows_its_code_at_once() {
        let d = showing(Ask::ShowPasskey(123_456), true);
        assert!(d.form.item("shown").is_some());
        assert_eq!(d.close(), Outcome::Done);
    }

    #[test]
    fn only_a_started_pairing_or_the_ticked_box_trusts_the_device() {
        let (d, _wait) = asked(Ask::Confirm(7), true);
        assert!(d.trusts());
        assert!(d.form.item(TRUST).is_none(), "no box to tick");
        let (mut d, _wait) = asked(Ask::Confirm(7), false);
        assert_eq!(d.form.checked(TRUST), Some(false), "off by default");
        assert!(!d.trusts());
        d.form.set_check(TRUST, true);
        assert!(d.trusts());
    }

    #[test]
    fn ok_waits_for_a_valid_passkey() {
        let (mut d, _wait) = dialog(Ask::Passkey);
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::None,
            "nothing typed"
        );
        crate::props::set_edit(&mut d.form, passkey::CODE, "123456");
        d.event(form::Event::Changed(passkey::CODE));
        assert_eq!(
            d.event(form::Event::Default),
            Outcome::Answered(Answer::Passkey(123456))
        );
    }
}
