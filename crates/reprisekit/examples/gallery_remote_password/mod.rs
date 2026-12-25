//! The Remote Desktop password section of an account's Password page in each state.

use crate::interfaces;
use crate::layout::{form_box, named_rows};
use reprisekit::controls::form::Form;
use reprisekit::controls::remotepassword::{self, Access, Answer, Facts, Manager};
use reprisekit::raster::Canvas;
use reprisekit::theme::Theme;

/// The width of an account sheet's page inside its margins.
const W: i32 = 366;
/// Room around the group box, so its title and frame draw whole.
const M: i32 = 8;

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![
        ("Classic".to_string(), interfaces::classic()),
        ("Blue".to_string(), interfaces::blue_theme(reprisekit::blue::Variant::ALL[0])),
    ];
    for mode in [reprisekit::glass::Mode::Light, reprisekit::glass::Mode::Dark] {
        let g = reprisekit::glass::Settings { mode, ..Default::default() };
        let t = interfaces::glass(&g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

fn states() -> Vec<Facts> {
    let yours = |has: bool| Facts {
        manager: Manager::Running(Answer::Has(has)),
        yours: true,
        access: Access::Allowed,
        busy: false,
    };
    vec![
        yours(false),
        yours(true),
        Facts { manager: Manager::Running(Answer::TooShort), ..yours(true) },
        Facts { access: Access::NotInGroup("reprise-remote".into()), ..yours(false) },
        Facts { access: Access::NotInGroup("reprise-remote".into()), ..yours(true) },
        Facts { access: Access::RemoteLoginsOff, ..yours(false) },
        Facts { access: Access::Root, ..yours(false) },
        Facts { manager: Manager::Stopped, ..yours(false) },
        Facts { manager: Manager::Running(Answer::Silent), ..yours(false) },
        Facts { yours: false, ..yours(true) },
    ]
}

pub fn render(s: i32) -> Canvas {
    let forms: Vec<(Form, i32)> = states()
        .iter()
        .map(|f| {
            let shown = remotepassword::section(f).expect("shown");
            let (items, bottom) = remotepassword::items(&shown, M, M, W);
            (Form::new(items), bottom + M)
        })
        .collect();
    named_rows(s, 90, &looks(), |theme, text| {
        forms.iter().map(|(f, h)| form_box(theme, text, (W + 2 * M, *h), f)).collect()
    })
}
