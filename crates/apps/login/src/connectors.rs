//! What the kernel lists for each display connector, so a session's reported outputs are checked
//! against the monitors actually plugged in.

use std::path::Path;

use repriselogin::machine::ShownOutput;

const DRM_CLASS: &str = "/sys/class/drm";

/// The sizes a connector offers.
pub type Modes = fn(&str) -> Vec<(u32, u32)>;

/// Whether every output of `outputs` is a connector whose monitor lists its mode's size.
pub fn listed(outputs: &[ShownOutput], modes: Modes) -> bool {
    outputs.iter().all(|o| {
        let size = (o.mode.width, o.mode.height);
        modes(&o.name).contains(&size)
    })
}

/// The sizes in the `modes` file of every `cardN-NAME` connector; none for a connector the kernel
/// lacks or one with no monitor.
pub fn sysfs_modes(name: &str) -> Vec<(u32, u32)> {
    sysfs_modes_in(Path::new(DRM_CLASS), name)
}

fn sysfs_modes_in(class: &Path, name: &str) -> Vec<(u32, u32)> {
    let Ok(entries) = std::fs::read_dir(class) else {
        return Vec::new();
    };
    let card = |e: &str| {
        e.strip_prefix("card")
            .and_then(|r| r.split_once('-'))
            .is_some_and(|(n, c)| {
                !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && c == name
            })
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(card))
        .filter_map(|e| std::fs::read_to_string(e.path().join("modes")).ok())
        .flat_map(|text| {
            text.lines()
                .filter_map(|l| {
                    let (w, h) = l.split_once('x')?;
                    let h = h.trim_end_matches(|c: char| !c.is_ascii_digit());
                    Some((w.parse().ok()?, h.parse().ok()?))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use repriselogin::machine::LoginMode;

    use super::*;

    fn on(name: &str, width: u32) -> ShownOutput {
        ShownOutput {
            name: name.into(),
            mode: LoginMode {
                width,
                height: 1080,
                refresh_mhz: None,
            },
            quarters: 4,
            monitor: String::new(),
        }
    }

    #[test]
    fn a_layout_is_listed_only_when_each_connector_offers_its_size() {
        let modes: Modes = |name| match name {
            "DP-1" => vec![(2560, 1440), (1920, 1080)],
            _ => Vec::new(),
        };
        assert!(listed(&[on("DP-1", 1920)], modes));
        assert!(
            !listed(&[on("DP-1", 1600)], modes),
            "a size the monitor lacks"
        );
        assert!(
            !listed(&[on("DP-1", 1920), on("DP-2", 1920)], modes),
            "no DP-2"
        );
    }

    #[test]
    fn sysfs_modes_reads_the_named_connector_of_any_card() {
        let class = tempfile::tempdir().unwrap();
        for (dir, modes) in [
            ("card1-DP-1", "2560x1440\n1920x1080\n1920x1080i\n"),
            ("card1-DP-10", "640x480\n"),
            ("renderD128-DP-1", "800x600\n"),
        ] {
            std::fs::create_dir(class.path().join(dir)).unwrap();
            std::fs::write(class.path().join(dir).join("modes"), modes).unwrap();
        }
        assert_eq!(
            sysfs_modes_in(class.path(), "DP-1"),
            [(2560, 1440), (1920, 1080), (1920, 1080)]
        );
        assert_eq!(sysfs_modes_in(class.path(), "HDMI-A-1"), []);
    }
}
