//! The Fingerprints page in each state and the Add a Fingerprint dialog in each step.

use crate::interfaces;
use crate::layout::{form_box, named_rows};
use reprisekit::controls::addfinger::{AddFinger, Scan, Scanned};
use reprisekit::controls::fingerprints::{self, Facts, Finger, Reader};
use reprisekit::controls::form::{Event, Form, Key};
use reprisekit::raster::Canvas;
use reprisekit::theme::Theme;

/// The width of an account sheet's page inside its margins.
const W: i32 = 366;
/// Room around each form.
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

fn yours(reader: Reader) -> Facts {
    Facts { reader, yours: true, busy: false }
}

fn found(fingers: &[Finger]) -> Reader {
    Reader::Found { name: "Synaptics Sensors".into(), fingers: fingers.to_vec() }
}

/// Each page state and dialog step as a form at `(M, M)`, with the canvas it draws on.
fn forms() -> Vec<(Form, (i32, i32))> {
    let pages = [
        yours(Reader::NoService),
        yours(Reader::NoReader),
        yours(found(&[])),
        yours(found(&[Finger::LeftThumb, Finger::RightIndex])),
        Facts { yours: false, ..yours(found(&[Finger::RightIndex])) },
    ];
    let mut out: Vec<(Form, (i32, i32))> = pages
        .iter()
        .map(|f| {
            let s = fingerprints::section(f);
            let (items, bottom) = fingerprints::items(&s, M, M, W);
            let mut form = Form::new(items);
            if s.fingers.len() == 2 {
                form.focus_id(fingerprints::LIST);
                form.key(Key::Down);
                fingerprints::follow(&mut form, &s);
            }
            (form, (W + 2 * M, bottom + M))
        })
        .collect();
    let dialog = || AddFinger::new(vec![Finger::LeftThumb], Scan::Press, 5, 1);
    let mut steps = vec![dialog()];
    let mut scanning = dialog();
    scanning.event(Event::Default);
    scanning.started();
    scanning.scanned(Scanned::Passed);
    scanning.scanned(Scanned::Passed);
    scanning.scanned(Scanned::NotCentred);
    steps.push(scanning);
    let mut added = dialog();
    added.event(Event::Default);
    added.started();
    added.scanned(Scanned::Completed);
    steps.push(added);
    let mut failed = dialog();
    failed.event(Event::Default);
    failed.refused("You weren't allowed to add a fingerprint.".into());
    steps.push(failed);
    out.extend(steps.into_iter().map(|d| {
        let size = d.client();
        (d.form, size)
    }));
    out
}

pub fn render(s: i32) -> Canvas {
    let forms = forms();
    named_rows(s, 90, &looks(), |theme, text| {
        forms.iter().map(|(f, client)| form_box(theme, text, *client, f)).collect()
    })
}
