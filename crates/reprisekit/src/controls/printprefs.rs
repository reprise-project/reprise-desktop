//! Printing Preferences: the two-sided printing, colour and quality one print job asks for, from
//! the choices a printer reports ([`Options`]). Each starts at the printer's default, and only a
//! choice moved off it goes with the job ([`Prefs::changes`]). The paper stays with Page Setup,
//! which lays the pages out on it. Device Settings in the Printers folder offers these and the
//! paper as the printer's defaults.

use crate::classic::widgets::{BUTTON_H, BUTTON_W, LINE_H};
use crate::controls::form::{Control, Form, Item};
use crate::raster::Rect;
use crate::text::DialogFont;

/// What a printer offers for one choice, as IPP keywords (quality as its enum number), and its
/// default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    pub choices: Vec<String>,
    pub default: Option<String>,
}

impl Setting {
    /// The choice a box starts on: the default when it is listed, else the first.
    pub fn start(&self) -> usize {
        (self.default.as_ref())
            .and_then(|d| self.choices.iter().position(|c| c == d))
            .unwrap_or(0)
    }

    /// Whether a job has something to pick: the printer reports more than one choice.
    pub fn choosable(&self) -> bool {
        self.choices.len() > 1
    }
}

/// A printer's choices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub media: Setting,
    pub sides: Setting,
    pub color: Setting,
    pub quality: Setting,
}

impl Options {
    pub fn get(&self, k: Kind) -> &Setting {
        match k {
            Kind::Media => &self.media,
            Kind::Sides => &self.sides,
            Kind::Color => &self.color,
            Kind::Quality => &self.quality,
        }
    }

    /// Whether the printer reports a choice one job may make.
    pub fn offered(&self) -> bool {
        Kind::JOB.iter().any(|&k| self.get(k).choosable())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Media,
    Sides,
    Color,
    Quality,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Media, Kind::Sides, Kind::Color, Kind::Quality];
    /// The choices Printing Preferences offers.
    pub const JOB: [Kind; 3] = [Kind::Sides, Kind::Color, Kind::Quality];

    /// The form id of its box.
    pub fn id(self) -> &'static str {
        match self {
            Kind::Media => MEDIA,
            Kind::Sides => SIDES,
            Kind::Color => COLOR,
            Kind::Quality => QUALITY,
        }
    }

    /// The label before its box.
    pub fn caption(self) -> String {
        match self {
            Kind::Media => tr!("printprefs-paper-size"),
            Kind::Sides => tr!("printprefs-two-sided"),
            Kind::Color => tr!("printprefs-color"),
            Kind::Quality => tr!("printprefs-quality"),
        }
    }

    /// How `choice` reads in its box.
    pub fn label(self, choice: &str) -> String {
        match self {
            Kind::Media => media_label(choice),
            Kind::Sides => sides_label(choice),
            Kind::Color => color_label(choice),
            Kind::Quality => quality_label(choice),
        }
    }

    /// The rows of its box and the one it starts on.
    pub fn choices(self, s: &Setting) -> (Vec<String>, usize) {
        (s.choices.iter().map(|c| self.label(c)).collect(), s.start())
    }
}

/// A PWG media keyword as a size name: "iso_a4_210x297mm" reads "A4 (210 x 297 mm)",
/// "na_letter_8.5x11in" "Letter (8.5 x 11 in)".
pub fn media_label(k: &str) -> String {
    let parts: Vec<&str> = k.split('_').collect();
    if parts.len() < 3 {
        return k.to_string();
    }
    let size = parts[parts.len() - 1];
    let name = parts[1..parts.len() - 1].join(" ");
    let name: Vec<String> = name
        .split(['-', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let code = w.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && w.chars().skip(1).all(|c| c.is_ascii_digit());
            if code || w.len() <= 2 && w.chars().all(|c| c.is_ascii_alphabetic()) {
                w.to_uppercase()
            } else {
                capitalized(w)
            }
        })
        .collect();
    let (dims, unit) = if let Some(d) = size.strip_suffix("mm") {
        (d, "mm")
    } else if let Some(d) = size.strip_suffix("in") {
        (d, "in")
    } else {
        (size, "")
    };
    match dims.split_once('x') {
        Some((w, h)) if !unit.is_empty() => tr!(
            "printprefs-paper",
            name = name.join(" "),
            w = w,
            h = h,
            unit = unit
        ),
        _ => name.join(" "),
    }
}

pub fn sides_label(k: &str) -> String {
    match k {
        "one-sided" => tr!("printprefs-sides-off"),
        "two-sided-long-edge" => tr!("printprefs-sides-long-edge"),
        "two-sided-short-edge" => tr!("printprefs-sides-short-edge"),
        k => words(k),
    }
}

pub fn color_label(k: &str) -> String {
    match k {
        "monochrome" => tr!("printprefs-color-mono"),
        "color" => tr!("printprefs-color-color"),
        "auto" => tr!("printprefs-color-auto"),
        "auto-monochrome" => tr!("printprefs-color-auto-mono"),
        "process-monochrome" => tr!("printprefs-color-process-mono"),
        k => words(k),
    }
}

pub fn quality_label(k: &str) -> String {
    match k {
        "3" => tr!("printprefs-quality-draft"),
        "4" => tr!("printprefs-quality-normal"),
        "5" => tr!("printprefs-quality-high"),
        k => k.into(),
    }
}

/// A keyword with no words of its own: "two-sided-tumble" reads "Two sided tumble".
fn words(k: &str) -> String {
    capitalized(&k.replace('-', " "))
}

fn capitalized(w: &str) -> String {
    let mut c = w.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

pub const MEDIA: &str = "media";
pub const SIDES: &str = "sides";
pub const COLOR: &str = "color";
pub const QUALITY: &str = "quality";
pub const OK: &str = "ok";
pub const CANCEL: &str = "cancel";

pub const CLIENT: (i32, i32) = (312, 168);
const PAD: i32 = 8;
const LABEL_X: i32 = 12;
const VALUE_X: i32 = 100;
const VALUE_W: i32 = CLIENT.0 - VALUE_X - LABEL_X;
const ROWS_Y: i32 = 46;
const ROW_STEP: i32 = 30;
const DROP_ROWS: usize = 8;

/// One job's choices on one printer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefs {
    options: Options,
    /// The choice picked per [`Kind::JOB`], an index into its setting's choices.
    picked: [usize; 3],
}

impl Prefs {
    /// The printer's defaults.
    pub fn new(options: Options) -> Prefs {
        let picked = Kind::JOB.map(|k| options.get(k).start());
        Prefs { options, picked }
    }

    pub fn offered(&self) -> bool {
        self.options.offered()
    }

    /// The sheet on the choices picked so far: a box for each choice the printer reports more
    /// than one value for.
    pub fn form(&self) -> Form {
        let mut items = vec![Item::lines(
            "about",
            Rect::new(LABEL_X, 12, CLIENT.0 - 2 * LABEL_X, 2 * LINE_H),
            &[&tr!("printprefs-about")],
        )];
        let offered = Kind::JOB
            .into_iter()
            .zip(self.picked)
            .filter(|(k, _)| self.options.get(*k).choosable());
        for (row, (k, at)) in offered.enumerate() {
            let y = ROWS_Y + row as i32 * ROW_STEP;
            items.push(Item::label_at(
                label_id(k),
                LABEL_X,
                y + 4,
                VALUE_X - LABEL_X - 4,
                &k.caption(),
            ));
            let (labels, _) = k.choices(self.options.get(k));
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            let mut combo = Item::combo(k.id(), VALUE_X, y, VALUE_W, &refs, DROP_ROWS);
            if let Control::Combo(c) = &mut combo.control {
                c.selected = at;
            }
            items.push(combo);
        }
        let y = CLIENT.1 - PAD - BUTTON_H;
        items.push(Item::button(
            OK,
            Rect::new(CLIENT.0 - PAD - 2 * BUTTON_W - 6, y, BUTTON_W, BUTTON_H),
            &tr!("ok"),
            true,
            true,
        ));
        items.push(Item::button(
            CANCEL,
            Rect::new(CLIENT.0 - PAD - BUTTON_W, y, BUTTON_W, BUTTON_H),
            &tr!("cancel"),
            true,
            false,
        ));
        let mut f = Form::new(items)
            .set_in(DialogFont::ShellDlg)
            .labels_at_ink();
        if let Some(k) = Kind::JOB
            .into_iter()
            .find(|k| self.options.get(*k).choosable())
        {
            f.focus_id(k.id());
        }
        f
    }

    /// OK on sheet `f`: its choices stand for the job.
    pub fn ok(&mut self, f: &Form) {
        for (i, k) in Kind::JOB.into_iter().enumerate() {
            if let Some(at) = f.combo_selected(k.id()) {
                self.picked[i] = at;
            }
        }
    }

    /// The choices moved off the printer's default, as each goes with the job.
    pub fn changes(&self) -> Vec<(Kind, String)> {
        Kind::JOB
            .into_iter()
            .zip(self.picked)
            .filter_map(|(k, at)| {
                let s = self.options.get(k);
                (at != s.start())
                    .then(|| s.choices.get(at).cloned())
                    .flatten()
                    .map(|v| (k, v))
            })
            .collect()
    }
}

fn label_id(k: Kind) -> &'static str {
    match k {
        Kind::Media => "medialabel",
        Kind::Sides => "sideslabel",
        Kind::Color => "colorlabel",
        Kind::Quality => "qualitylabel",
    }
}

#[cfg(test)]
mod tests;
