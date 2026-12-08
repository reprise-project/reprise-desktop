//! `FIRST_LAYOUT`: the outputs the login screen runs, each with the monitor on its connector.
//! reprise-login writes it as it greets; an account's first session takes it when the connected
//! monitors are the ones it names.

use super::outputs::{self, LoginOutput, monitor_ok};

/// Root's, readable by all: connectors, modes, scales, places and monitor ids.
pub const FIRST_LAYOUT: &str = "/var/lib/reprise-login/displays.toml";
/// The largest file a session reads, in bytes.
pub const MAX_FIRST_LAYOUT: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstOutput {
    /// The monitor's id, as a session's saved layouts name it.
    pub monitor: String,
    pub output: LoginOutput,
}

/// The file's text, or None when any of it does not parse: a file in part is not the login
/// screen's layout.
pub fn parse(text: &str) -> Option<Vec<FirstOutput>> {
    let mut table: toml::Table = text.parse().ok()?;
    let Some(value) = table.remove("outputs") else {
        return table.is_empty().then(Vec::new);
    };
    if !table.is_empty() {
        return None;
    }
    let mut tables = value.as_array()?.clone();
    let mut monitors = Vec::new();
    for t in &mut tables {
        let monitor = t.as_table_mut()?.remove("monitor")?;
        let monitor = monitor
            .as_str()
            .filter(|m| !m.is_empty() && monitor_ok(m))?;
        monitors.push(monitor.to_string());
    }
    let mut warnings = Vec::new();
    let parsed = outputs::parse(&toml::Value::Array(tables), &mut warnings);
    if !warnings.is_empty() || parsed.len() != monitors.len() {
        return None;
    }
    let first = (monitors.into_iter().zip(parsed))
        .map(|(monitor, output)| FirstOutput { monitor, output })
        .collect();
    Some(first)
}

pub fn render(first: &[FirstOutput]) -> String {
    let mut out = String::from("# Written by reprise-login: the login screen's displays.\n");
    for f in first {
        outputs::render(&mut out, std::slice::from_ref(&f.output));
        super::line(&mut out, "monitor", f.monitor.as_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::{LoginMode, Transform};

    fn first() -> Vec<FirstOutput> {
        vec![
            FirstOutput {
                monitor: "Dell|U2720Q|A1B2".into(),
                output: LoginOutput {
                    mode: Some(LoginMode {
                        width: 2560,
                        height: 1440,
                        refresh_mhz: Some(59_951),
                    }),
                    quarters: 5,
                    transform: Transform::Rotate90,
                    position: Some((-1440, 0)),
                    primary: true,
                    ..LoginOutput::named("DP-1")
                },
            },
            FirstOutput {
                monitor: "eDP-1".into(),
                output: LoginOutput::named("eDP-1"),
            },
        ]
    }

    #[test]
    fn a_first_layout_reads_back_as_written() {
        let text = render(&first());
        assert_eq!(parse(&text), Some(first()), "{text}");
        assert_eq!(parse(&render(&[])), Some(vec![]));
    }

    #[test]
    fn a_first_layout_with_anything_it_does_not_take_reads_as_none() {
        let good = render(&first());
        for bad in [
            "not toml [".to_string(),
            good.replace("monitor = \"eDP-1\"\n", ""),
            good.replace("monitor = \"eDP-1\"", "monitor = \"\""),
            good.replace("monitor = \"eDP-1\"", "monitor = 7"),
            good.replace("monitor = \"eDP-1\"", "monitor = \"e\\u0007\""),
            good.replace("scale = 1.25", "scale = 9"),
            good.replace("name = \"eDP-1\"", "name = \"eDP 1\""),
            good.replace("name = \"eDP-1\"", "name = \"DP-1\""),
            good.replace("primary = true", "primary = true\nlocked = true"),
            format!("extra = 1\n{good}"),
            "outputs = 3\n".to_string(),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }
}
