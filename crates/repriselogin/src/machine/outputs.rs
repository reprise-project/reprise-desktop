//! `[[outputs]]` in `MACHINE_CONFIG`: what the login screen runs on each connector, in the keys
//! and spellings a session's `[[outputs]]` takes.

use serde::{Deserialize, Serialize};

/// Most `[[outputs]]` tables the login screen takes; more are refused whole.
pub const MAX_OUTPUTS: usize = 16;
/// How far from the origin an output may sit, either way on each axis.
pub const MAX_POSITION: i32 = 65536;
/// The widest and tallest mode taken, in pixels.
pub const MAX_MODE_SIDE: u32 = 16384;
/// The smallest screen the login screen lays out on, in logical pixels: long side, short side.
pub const LOGIN_SCREEN_MIN: (u32, u32) = (800, 600);

/// Whether a `width` x `height` mode at `quarters` / 4 leaves the login screen at least
/// [`LOGIN_SCREEN_MIN`], either way round.
pub fn roomy(width: u32, height: u32, quarters: u8) -> bool {
    let logical = |side: u32| side * 4 / u32::from(quarters.max(1));
    let (w, h) = (logical(width), logical(height));
    w.max(h) >= LOGIN_SCREEN_MIN.0 && w.min(h) >= LOGIN_SCREEN_MIN.1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginOutput {
    /// The connector, "DP-1".
    pub name: String,
    pub mode: Option<LoginMode>,
    /// The scale in quarters: 4 is 100%, 16 is 400%.
    pub quarters: u8,
    pub transform: Transform,
    /// The top-left in the layout; `None` places it automatically.
    pub position: Option<(i32, i32)>,
    pub primary: bool,
}

impl LoginOutput {
    /// Connector `name` at its preferred mode and scale 1.
    pub fn named(name: &str) -> LoginOutput {
        LoginOutput {
            name: name.into(),
            mode: None,
            quarters: 4,
            transform: Transform::Normal,
            position: None,
            primary: false,
        }
    }

    pub fn scale(&self) -> f32 {
        f32::from(self.quarters) / 4.0
    }

    /// Whether the login screen runs this output at 100% instead of its scale, the mode at that
    /// scale not being [`roomy`].
    pub fn floored(&self) -> bool {
        self.quarters > 4 && (self.mode).is_some_and(|m| !roomy(m.width, m.height, self.quarters))
    }
}

/// What a session runs on one connector. The login screen starts at the console's last one when
/// `[[outputs]]` names no output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShownOutput {
    pub name: String,
    pub mode: LoginMode,
    /// The scale in quarters, as [`LoginOutput`]'s.
    pub quarters: u8,
    /// The monitor on the connector, as a session's saved layouts name it; empty from a session
    /// that does not say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub monitor: String,
}

/// The longest monitor id taken, in bytes.
pub const MAX_MONITOR: usize = 256;

/// Whether `id` could be a monitor id: at most [`MAX_MONITOR`] bytes, no control characters.
pub fn monitor_ok(id: &str) -> bool {
    id.len() <= MAX_MONITOR && !id.chars().any(char::is_control)
}

impl ShownOutput {
    /// Whether the login screen takes `outputs`: at most [`MAX_OUTPUTS`] connectors, each named
    /// once, with a mode and scale an `[[outputs]]` table could hold, the mode [`roomy`] at
    /// scale 1, and a monitor id [`monitor_ok`] takes.
    pub fn layout_ok(outputs: &[ShownOutput]) -> bool {
        outputs.len() <= MAX_OUTPUTS
            && outputs.iter().enumerate().all(|(i, o)| {
                connector(&o.name)
                    && o.mode.fits()
                    && (4..=16).contains(&o.quarters)
                    && roomy(o.mode.width, o.mode.height, 4)
                    && monitor_ok(&o.monitor)
                    && !outputs[..i].iter().any(|p| p.name == o.name)
            })
    }

    /// Lowers to scale 1 each output whose scale leaves the login screen short of [`roomy`].
    pub fn floor(outputs: &mut [ShownOutput]) {
        for o in outputs {
            if !roomy(o.mode.width, o.mode.height, o.quarters) {
                o.quarters = 4;
            }
        }
    }

    /// As an `[[outputs]]` table: placed automatically, untransformed, not primary.
    pub fn login(&self) -> LoginOutput {
        LoginOutput {
            mode: Some(self.mode),
            quarters: self.quarters,
            ..LoginOutput::named(&self.name)
        }
    }
}

/// `mode = "1920x1080"` or `"1920x1080@59.94"`; the refresh is in mHz.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginMode {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: Option<u32>,
}

impl LoginMode {
    pub fn parse(s: &str) -> Result<LoginMode, String> {
        let bad = || format!("\"{s}\" is not WIDTHxHEIGHT[@HZ]");
        let (size, hz) = match s.split_once('@') {
            Some((size, hz)) => (size, Some(hz)),
            None => (s, None),
        };
        let (w, h) = size.split_once('x').ok_or_else(bad)?;
        let side = |v: &str| {
            v.parse::<u32>()
                .ok()
                .filter(|n| (1..=MAX_MODE_SIDE).contains(n))
        };
        let (Some(width), Some(height)) = (side(w), side(h)) else {
            return Err(bad());
        };
        let refresh_mhz = match hz {
            Some(hz) => {
                let hz: f64 = hz.parse().map_err(|_| bad())?;
                if !hz.is_finite() || hz <= 0.0 || hz > 1000.0 {
                    return Err(bad());
                }
                Some((hz * 1000.0).round() as u32)
            }
            None => None,
        };
        Ok(LoginMode {
            width,
            height,
            refresh_mhz,
        })
    }

    /// Sides of 1 to [`MAX_MODE_SIDE`] and a refresh of at most 1000 Hz, as `parse` takes.
    fn fits(&self) -> bool {
        let side = 1..=MAX_MODE_SIDE;
        side.contains(&self.width)
            && side.contains(&self.height)
            && self
                .refresh_mhz
                .is_none_or(|r| (1..=1_000_000).contains(&r))
    }
}

impl std::fmt::Display for LoginMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{}", self.width, self.height)?;
        let Some(mhz) = self.refresh_mhz else {
            return Ok(());
        };
        let hz = format!("{}.{:03}", mhz / 1000, mhz % 1000);
        write!(f, "@{}", hz.trim_end_matches('0').trim_end_matches('.'))
    }
}

/// A rotation or flip by its `[[outputs]] transform` name (wlr-randr's); the discriminants are the
/// `wl_output.transform` values, and rotations are counter-clockwise as the protocol's are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u32)]
pub enum Transform {
    #[default]
    #[serde(rename = "normal")]
    Normal = 0,
    #[serde(rename = "90")]
    Rotate90 = 1,
    #[serde(rename = "180")]
    Rotate180 = 2,
    #[serde(rename = "270")]
    Rotate270 = 3,
    #[serde(rename = "flipped")]
    Flipped = 4,
    #[serde(rename = "flipped-90")]
    Flipped90 = 5,
    #[serde(rename = "flipped-180")]
    Flipped180 = 6,
    #[serde(rename = "flipped-270")]
    Flipped270 = 7,
}

impl Transform {
    pub const ALL: [Transform; 8] = [
        Transform::Normal,
        Transform::Rotate90,
        Transform::Rotate180,
        Transform::Rotate270,
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Transform::Normal => "normal",
            Transform::Rotate90 => "90",
            Transform::Rotate180 => "180",
            Transform::Rotate270 => "270",
            Transform::Flipped => "flipped",
            Transform::Flipped90 => "flipped-90",
            Transform::Flipped180 => "flipped-180",
            Transform::Flipped270 => "flipped-270",
        }
    }

    pub fn parse(s: &str) -> Option<Transform> {
        Transform::ALL.into_iter().find(|t| t.name() == s)
    }

    pub fn wl(self) -> u32 {
        self as u32
    }

    /// The transform for a `wl_output.transform` value; `Normal` past the eight.
    pub fn from_wl(v: u32) -> Transform {
        Transform::ALL.get(v as usize).copied().unwrap_or_default()
    }
}

/// A connector name: letters, digits, `-`, `_` and `.`, at most 32.
fn connector(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// A scale of 1 to 4 in quarter steps, in quarters.
fn quarters(value: &toml::Value) -> Result<u8, String> {
    let s = match *value {
        toml::Value::Float(f) => f,
        toml::Value::Integer(n) => n as f64,
        _ => return Err("expected a number".into()),
    };
    let q = s * 4.0;
    if !(4.0..=16.0).contains(&q) || q.fract() != 0.0 {
        return Err(format!("{s} is not 1 to 4 in steps of 0.25"));
    }
    Ok(q as u8)
}

fn position(value: &toml::Value) -> Result<(i32, i32), String> {
    let expected = || "expected [x, y]".to_string();
    let Some([x, y]) = value.as_array().map(Vec::as_slice) else {
        return Err(expected());
    };
    let (Some(x), Some(y)) = (x.as_integer(), y.as_integer()) else {
        return Err(expected());
    };
    let range = -i64::from(MAX_POSITION)..=i64::from(MAX_POSITION);
    if !range.contains(&x) || !range.contains(&y) {
        return Err(format!("[{x}, {y}] is past {MAX_POSITION} from the origin"));
    }
    Ok((x as i32, y as i32))
}

/// One `[[outputs]]` table, warning for each value it could not use; `None` without a name.
fn output(table: &toml::Table, at: usize, warnings: &mut Vec<String>) -> Option<LoginOutput> {
    let name = match table.get("name").map(|v| v.as_str()) {
        Some(Some(s)) if connector(s) => s,
        Some(Some(s)) => {
            warnings.push(format!(
                "outputs[{at}].name: \"{s}\" is not a connector name"
            ));
            return None;
        }
        Some(None) => {
            warnings.push(format!("outputs[{at}].name: expected a string"));
            return None;
        }
        None => {
            warnings.push(format!("outputs[{at}]: no name"));
            return None;
        }
    };
    let mut o = LoginOutput::named(name);
    for (key, value) in table {
        let set = match key.as_str() {
            "name" => Ok(()),
            "mode" => value
                .as_str()
                .ok_or_else(|| "expected a string".to_string())
                .and_then(LoginMode::parse)
                .map(|m| o.mode = Some(m)),
            "scale" => quarters(value).map(|q| o.quarters = q),
            "transform" => match value.as_str() {
                Some(s) => Transform::parse(s)
                    .map(|t| o.transform = t)
                    .ok_or_else(|| format!("\"{s}\" is not a transform")),
                None => Err("expected a string".into()),
            },
            "position" => position(value).map(|p| o.position = Some(p)),
            "primary" => value
                .as_bool()
                .map(|b| o.primary = b)
                .ok_or_else(|| "expected true or false".into()),
            _ => Err("unknown key".into()),
        };
        if let Err(w) = set {
            warnings.push(format!("outputs[{at}].{key}: {w}"));
        }
    }
    Some(o)
}

/// The `outputs` array of tables: none when it holds more than [`MAX_OUTPUTS`]; a connector
/// named twice keeps its first table, and only the first primary output stays primary.
pub(super) fn parse(value: &toml::Value, warnings: &mut Vec<String>) -> Vec<LoginOutput> {
    let Some(tables) = value.as_array() else {
        warnings.push("outputs: expected [[outputs]] tables".into());
        return Vec::new();
    };
    if tables.len() > MAX_OUTPUTS {
        warnings.push(format!(
            "outputs: {} tables, more than {MAX_OUTPUTS}",
            tables.len()
        ));
        return Vec::new();
    }
    let mut outputs: Vec<LoginOutput> = Vec::new();
    for (at, t) in tables.iter().enumerate() {
        let Some(table) = t.as_table() else {
            warnings.push(format!("outputs[{at}]: expected a table"));
            continue;
        };
        let Some(mut o) = output(table, at, warnings) else {
            continue;
        };
        if outputs.iter().any(|p| p.name == o.name) {
            warnings.push(format!("outputs[{at}]: {} is named twice", o.name));
            continue;
        }
        if o.primary && outputs.iter().any(|p| p.primary) {
            warnings.push(format!("outputs[{at}].primary: another output is primary"));
            o.primary = false;
        }
        outputs.push(o);
    }
    outputs
}

/// `outputs` as `[[outputs]]` tables, leaving out what is automatic.
pub(super) fn render(out: &mut String, outputs: &[LoginOutput]) {
    for o in outputs {
        out.push_str("\n[[outputs]]\n");
        super::line(out, "name", o.name.as_str());
        if let Some(m) = o.mode {
            super::line(out, "mode", m.to_string());
        }
        super::line(out, "scale", f64::from(o.scale()));
        if o.transform != Transform::Normal {
            super::line(out, "transform", o.transform.name());
        }
        if let Some((x, y)) = o.position {
            super::line(
                out,
                "position",
                toml::Value::Array(vec![i64::from(x).into(), i64::from(y).into()]),
            );
        }
        if o.primary {
            super::line(out, "primary", true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::MachineConfig;

    fn outputs(toml: &str) -> (Vec<LoginOutput>, Vec<String>) {
        let (config, warnings) = MachineConfig::parse(toml);
        (config.outputs, warnings)
    }

    #[test]
    fn reads_every_key_of_an_output() {
        let (got, warnings) = outputs(
            "[[outputs]]\nname = \"DP-1\"\nmode = \"2560x1440@143.912\"\nscale = 1.25\n\
             transform = \"90\"\nposition = [-1440, 0]\nprimary = true\n\
             [[outputs]]\nname = \"eDP-1\"\nscale = 2\n",
        );
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            got,
            [
                LoginOutput {
                    name: "DP-1".into(),
                    mode: Some(LoginMode {
                        width: 2560,
                        height: 1440,
                        refresh_mhz: Some(143_912),
                    }),
                    quarters: 5,
                    transform: Transform::Rotate90,
                    position: Some((-1440, 0)),
                    primary: true,
                },
                LoginOutput {
                    quarters: 8,
                    ..LoginOutput::named("eDP-1")
                },
            ]
        );
    }

    #[test]
    fn a_scale_off_the_quarter_steps_or_outside_1_to_4_is_refused() {
        for bad in ["1.3", "0.75", "4.25", "0", "\"2\""] {
            let (got, warnings) =
                outputs(&format!("[[outputs]]\nname = \"DP-1\"\nscale = {bad}\n"));
            assert_eq!(warnings.len(), 1, "scale = {bad}: {warnings:?}");
            assert!(
                warnings[0].starts_with("outputs[0].scale: "),
                "{warnings:?}"
            );
            assert_eq!(got, [LoginOutput::named("DP-1")], "scale = {bad} stays 1");
        }
        let (got, warnings) = outputs("[[outputs]]\nname = \"DP-1\"\nscale = 4\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(got[0].quarters, 16);
    }

    #[test]
    fn an_unknown_transform_is_refused() {
        let (got, warnings) = outputs("[[outputs]]\nname = \"DP-1\"\ntransform = \"45\"\n");
        assert_eq!(
            warnings,
            ["outputs[0].transform: \"45\" is not a transform"]
        );
        assert_eq!(got[0].transform, Transform::Normal);
    }

    #[test]
    fn more_than_sixteen_outputs_are_refused_whole() {
        let many: String = (0..=MAX_OUTPUTS)
            .map(|n| format!("[[outputs]]\nname = \"DP-{n}\"\n"))
            .collect();
        let (got, warnings) = outputs(&many);
        assert_eq!(warnings, ["outputs: 17 tables, more than 16"]);
        assert!(got.is_empty(), "{got:?}");
        let (got, warnings) = outputs(&many[..many.rfind("[[outputs]]").unwrap()]);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(got.len(), MAX_OUTPUTS);
    }

    #[test]
    fn positions_past_the_bound_and_bad_modes_are_refused() {
        let (got, warnings) = outputs(
            "[[outputs]]\nname = \"DP-1\"\nposition = [65537, 0]\nmode = \"0x1080\"\n\
             [[outputs]]\nname = \"DP-2\"\nposition = [1, 2, 3]\nmode = \"1920x1080@0\"\n",
        );
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert_eq!(
            got,
            [LoginOutput::named("DP-1"), LoginOutput::named("DP-2")]
        );
        let (got, warnings) = outputs("[[outputs]]\nname = \"DP-1\"\nposition = [-65536, 65536]\n");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(got[0].position, Some((-65536, 65536)));
    }

    #[test]
    fn a_bad_name_a_twice_named_connector_and_a_second_primary_are_dropped() {
        let (got, warnings) = outputs(
            "[[outputs]]\nname = \"DP-1\"\nprimary = true\n\
             [[outputs]]\nname = \"../etc\"\n\
             [[outputs]]\nscale = 2\n\
             [[outputs]]\nname = \"DP-1\"\nscale = 2\n\
             [[outputs]]\nname = \"DP-2\"\nprimary = true\nwidth = 3\n",
        );
        assert_eq!(warnings.len(), 5, "{warnings:?}");
        assert_eq!(
            got,
            [
                LoginOutput {
                    primary: true,
                    ..LoginOutput::named("DP-1")
                },
                LoginOutput::named("DP-2"),
            ]
        );
        let (_, warnings) = outputs("outputs = 3\n");
        assert_eq!(warnings, ["outputs: expected [[outputs]] tables"]);
    }

    #[test]
    fn outputs_round_trip_through_to_toml() {
        let c = MachineConfig {
            outputs: vec![
                LoginOutput {
                    name: "HDMI-A-1".into(),
                    mode: Some(LoginMode {
                        width: 1920,
                        height: 1080,
                        refresh_mhz: Some(59_940),
                    }),
                    quarters: 6,
                    transform: Transform::Flipped270,
                    position: Some((1920, -200)),
                    primary: true,
                },
                LoginOutput::named("eDP-1"),
                LoginOutput {
                    mode: Some(LoginMode {
                        width: 800,
                        height: 600,
                        refresh_mhz: Some(60_000),
                    }),
                    ..LoginOutput::named("DP-3")
                },
            ],
            ..MachineConfig::default()
        };
        let text = c.to_toml();
        assert!(text.contains("mode = \"1920x1080@59.94\""), "{text}");
        assert!(text.contains("mode = \"800x600@60\""), "{text}");
        assert_eq!(MachineConfig::parse(&text), (c, vec![]));
    }

    #[test]
    fn every_transform_name_parses_back_and_its_wl_value_names_it() {
        for t in Transform::ALL {
            assert_eq!(Transform::parse(t.name()), Some(t));
            assert_eq!(Transform::from_wl(t.wl()), t);
            assert_eq!(
                serde_json::to_string(&t).unwrap(),
                format!("\"{}\"", t.name())
            );
        }
        assert_eq!(Transform::from_wl(5), Transform::Flipped90);
        assert_eq!(Transform::from_wl(99), Transform::Normal);
    }

    fn shown(name: &str, (width, height): (u32, u32), quarters: u8) -> ShownOutput {
        ShownOutput {
            name: name.into(),
            mode: LoginMode {
                width,
                height,
                refresh_mhz: Some(60_000),
            },
            quarters,
            monitor: String::new(),
        }
    }

    const FHD: (u32, u32) = (1920, 1080);

    #[test]
    fn a_shown_layout_takes_what_an_outputs_table_could_hold() {
        assert!(ShownOutput::layout_ok(&[
            shown("DP-1", FHD, 4),
            shown("eDP-1", (2880, 1800), 8)
        ]));
        assert!(ShownOutput::layout_ok(&[]));
        for bad in [
            vec![shown("DP 1", FHD, 4)],
            vec![shown("", FHD, 4)],
            vec![shown("DP-1", (0, 1080), 4)],
            vec![shown("DP-1", (MAX_MODE_SIDE + 1, 1080), 4)],
            vec![shown("DP-1", FHD, 3)],
            vec![shown("DP-1", FHD, 17)],
            vec![shown("DP-1", FHD, 4), shown("DP-1", (1280, 1024), 4)],
            (0..=MAX_OUTPUTS)
                .map(|i| shown(&format!("DP-{i}"), FHD, 4))
                .collect(),
        ] {
            assert!(!ShownOutput::layout_ok(&bad), "{bad:?} is refused");
        }
        let mut fast = shown("DP-1", FHD, 4);
        fast.mode.refresh_mhz = Some(1_000_001);
        assert!(
            !ShownOutput::layout_ok(&[fast]),
            "a refresh past 1000 Hz is refused"
        );
        for (monitor, ok) in [
            ("Dell|U2720Q|A1B2".to_string(), true),
            ("x".repeat(MAX_MONITOR), true),
            ("x".repeat(MAX_MONITOR + 1), false),
            ("Dell\n|U2720Q|".to_string(), false),
        ] {
            let o = ShownOutput {
                monitor: monitor.clone(),
                ..shown("DP-1", FHD, 4)
            };
            assert_eq!(ShownOutput::layout_ok(&[o]), ok, "{monitor:?}");
        }
    }

    #[test]
    fn a_shown_mode_under_800x600_is_refused_and_a_scale_under_it_drops_to_1() {
        assert!(!ShownOutput::layout_ok(&[shown("HDMI-A-1", (640, 480), 4)]));
        assert!(
            !ShownOutput::layout_ok(&[shown("DP-1", FHD, 4), shown("DP-2", (640, 480), 4)]),
            "one mode under the floor refuses the layout"
        );
        assert!(ShownOutput::layout_ok(&[shown("DP-1", (800, 600), 4)]));
        let mut layout = vec![
            shown("DP-1", FHD, 8),
            shown("DP-2", (1366, 768), 6),
            shown("DP-3", (1080, 1920), 5),
            shown("DP-4", (3840, 2160), 12),
        ];
        assert!(ShownOutput::layout_ok(&layout));
        ShownOutput::floor(&mut layout);
        let quarters: Vec<u8> = layout.iter().map(|o| o.quarters).collect();
        assert_eq!(
            quarters,
            [4, 4, 5, 12],
            "960x540 and 910x512 drop to 1; portrait 864x1536 and 1280x720 stay"
        );
    }

    #[test]
    fn a_shown_output_is_an_automatic_untransformed_outputs_table() {
        assert_eq!(
            shown("eDP-1", (2880, 1800), 6).login(),
            LoginOutput {
                mode: Some(LoginMode {
                    width: 2880,
                    height: 1800,
                    refresh_mhz: Some(60_000),
                }),
                quarters: 6,
                ..LoginOutput::named("eDP-1")
            }
        );
    }
}
