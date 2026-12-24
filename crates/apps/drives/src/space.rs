//! The low disk space warning: the disks of `$HOME` and `/` are read every [`INTERVAL`] on a
//! thread of their own and warn once when one falls below its [`limit`], again only after it
//! has climbed a point of its size past the limit and fallen back; that climb also takes the
//! warning down. The Recycle Bins are asked only for a warning, since a drive that hangs holds up
//! each answer.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reprisekit::tr;

pub const INTERVAL: Duration = Duration::from_secs(120);
/// Free space under this is low whatever the share; a tenth of a disk smaller than ten times it.
pub const FLOOR: u64 = 1 << 30;
/// The paths to watch instead of `$HOME` and `/`, `:`-separated: for a test on a small file
/// system of its own.
pub const PATHS_ENV: &str = "REPRISE_LOW_SPACE_PATHS";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    /// Its file system's device number ([`reprisefs::ops::file_system_of`]).
    pub dev: u64,
    pub mount: PathBuf,
    pub free: u64,
    pub total: u64,
    /// The Recycle Bin holds something; asked only of a disk that warns.
    pub bin: bool,
}

/// The free bytes under which a disk of `total` bytes is low: `percent` of it, or [`FLOOR`]
/// when that is more (a tenth of the disk at most). None while `percent` is 0.
pub fn limit(total: u64, percent: u8) -> Option<u64> {
    (percent > 0).then(|| (total / 100 * u64::from(percent)).max(FLOOR.min(total / 10)))
}

/// The disks warned about, until each climbs back.
#[derive(Default)]
pub struct Warned(HashSet<u64>);

#[derive(Debug, Default, PartialEq)]
pub struct Round {
    pub warn: Vec<Reading>,
    /// The disks (by [`Reading::dev`]) whose warning no longer holds.
    pub over: Vec<u64>,
}

impl Warned {
    /// `bin` tells whether the Recycle Bin holds something.
    fn feed(&mut self, readings: &[Reading], percent: u8, bin: impl FnOnce() -> bool) -> Round {
        let mut round = Round::default();
        if percent == 0 {
            round.over = self.0.drain().collect();
            return round;
        }
        for r in readings {
            let Some(low) = limit(r.total, percent) else {
                continue;
            };
            if r.free < low {
                if self.0.insert(r.dev) {
                    round.warn.push(r.clone());
                }
            } else if r.free >= low + r.total / 100 && self.0.remove(&r.dev) {
                round.over.push(r.dev);
            }
        }
        if !round.warn.is_empty() {
            let bin = bin();
            round.warn.iter_mut().for_each(|r| r.bin = bin);
        }
        round
    }
}

pub fn balloon(r: &Reading) -> (String, String) {
    (
        tr!("low-space-title"),
        tr!(
            "low-space-body",
            mount = r.mount.display().to_string(),
            free = reprisefs::props::short_size_floor(r.free),
            total = reprisefs::props::short_size(r.total),
        ),
    )
}

pub const OPEN: usize = 0;
pub const CLEAN_UP: usize = 1;
pub const EMPTY_BIN: usize = 2;

pub fn buttons(r: &Reading) -> Vec<String> {
    let mut b = vec![tr!("low-space-open"), tr!("low-space-clean-up")];
    if r.bin {
        b.push(tr!("empty-bin"));
    }
    b
}

fn watched() -> Vec<PathBuf> {
    match std::env::var_os(PATHS_ENV) {
        Some(v) => std::env::split_paths(&v).collect(),
        None => [
            std::env::var_os("HOME").map(PathBuf::from),
            Some("/".into()),
        ]
        .into_iter()
        .flatten()
        .collect(),
    }
}

fn bin_has_items() -> bool {
    use reprisefs::{binage::any_items, deadline::ACTION_DEADLINE, trash::Bins};
    Bins::system().is_some_and(|b| any_items(&b, ACTION_DEADLINE))
}

/// Each of `paths`' file systems once, in order, named by the outermost of the mounts the paths are
/// on: `/` where it and `/home` are subvolumes of one btrfs.
fn disks(
    paths: &[PathBuf],
    file_system: impl Fn(&Path) -> Option<(u64, PathBuf)>,
) -> Vec<(u64, PathBuf, &Path)> {
    let mut out: Vec<(u64, PathBuf, &Path)> = Vec::new();
    for path in paths {
        let Some((dev, mount)) = file_system(path) else {
            continue;
        };
        match out.iter_mut().find(|(d, ..)| *d == dev) {
            Some((_, m, _)) if m.starts_with(&mount) => *m = mount,
            Some(_) => {}
            None => out.push((dev, mount, path)),
        }
    }
    out
}

/// A read-only file system is left out: a system image is always full, and nothing on it can be
/// deleted.
fn read(mut paths: Vec<PathBuf>, read_only: impl Fn(&Path) -> bool) -> Vec<Reading> {
    paths.retain(|p| !read_only(p));
    (disks(&paths, reprisefs::ops::file_system_of).into_iter())
        .filter_map(|(dev, mount, path)| {
            let (total, free) = reprisefs::places::statvfs_totals(path)?;
            Some(Reading {
                dev,
                mount,
                free,
                total,
                bin: false,
            })
        })
        .collect()
}

/// `[storage] low_space_percent` is read at each round, so a change applies to the next.
pub fn watch(poster: repriseapp::Poster<Round>) {
    let run = move || {
        let mut warned = Warned::default();
        loop {
            let readings = read(watched(), |p| reprisefs::props::Mount::of(p).read_only);
            let percent = repriseconf::current().low_space_percent;
            poster.post(warned.feed(&readings, percent, bin_has_items));
            std::thread::sleep(INTERVAL);
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("low-space".into())
        .spawn(run)
    {
        log::warn!("low disk space warning off: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    fn disk(dev: u64, free: u64, total: u64) -> Reading {
        Reading {
            dev,
            mount: "/".into(),
            free,
            total,
            bin: false,
        }
    }

    #[test]
    fn a_disk_is_low_below_its_share_or_the_floor() {
        assert_eq!(limit(2000 * GB, 5), Some(100 * GB));
        assert_eq!(limit(16 * GB, 5), Some(GB), "the floor on a small disk");
        assert_eq!(
            limit(64 << 20, 5),
            Some((64 << 20) / 10),
            "a tenth on a tiny one"
        );
        assert_eq!(limit(2000 * GB, 0), None, "0 turns it off");
    }

    #[test]
    fn the_recycle_bins_are_asked_only_for_a_warning() {
        let mut w = Warned::default();
        let mut asked = 0;
        let mut bins = |free| {
            let round = w.feed(&[disk(1, free, 100 * GB)], 5, || {
                asked += 1;
                true
            });
            let warned: Vec<bool> = round.warn.iter().map(|r| r.bin).collect();
            (warned, asked)
        };
        assert_eq!(bins(50 * GB), (vec![], 0));
        assert_eq!(bins(4 * GB), (vec![true], 1));
        assert_eq!(bins(3 * GB), (vec![], 1), "warned about already");
    }

    #[test]
    fn a_read_only_file_system_is_not_read() {
        let here = || vec![std::env::temp_dir()];
        assert_eq!(read(here(), |_| false).len(), 1);
        assert_eq!(read(here(), |_| true), []);
    }

    #[test]
    fn a_disk_warns_once_per_fall_and_again_after_it_climbs_a_point() {
        let mut w = Warned::default();
        let at = |w: &mut Warned, free| w.feed(&[disk(1, free, 100 * GB)], 5, || false).warn.len();
        assert_eq!(at(&mut w, 6 * GB), 0);
        assert_eq!(at(&mut w, 4 * GB), 1, "it fell below 5 %");
        assert_eq!(at(&mut w, 3 * GB), 0, "still low: once");
        assert_eq!(at(&mut w, 5 * GB + GB / 2), 0, "above 5 % but under 6 %");
        assert_eq!(
            at(&mut w, 4 * GB),
            0,
            "not climbed far enough to warn again"
        );
        assert_eq!(at(&mut w, 6 * GB), 0, "6 % re-arms it");
        assert_eq!(at(&mut w, 4 * GB), 1, "the next fall warns");
    }

    #[test]
    fn a_warning_is_over_once_its_disk_climbs_a_point() {
        let mut w = Warned::default();
        let over = |w: &mut Warned, free| w.feed(&[disk(1, free, 100 * GB)], 5, || false).over;
        assert!(over(&mut w, 7 * GB).is_empty(), "nothing was warned about");
        assert!(over(&mut w, 4 * GB).is_empty());
        assert!(over(&mut w, 5 * GB + GB / 2).is_empty());
        assert_eq!(over(&mut w, 6 * GB), [1]);
        assert!(over(&mut w, 7 * GB).is_empty(), "told once");
    }

    #[test]
    fn each_disk_warns_for_itself_and_0_forgets_them() {
        let mut w = Warned::default();
        let both = [disk(1, GB, 100 * GB), disk(2, GB, 100 * GB)];
        assert_eq!(w.feed(&both, 5, || false).warn.len(), 2);
        let mut off = w.feed(&both, 0, || false);
        off.over.sort();
        assert_eq!((off.warn.len(), off.over), (0, vec![1, 2]));
        assert_eq!(
            w.feed(&both, 5, || false).warn.len(),
            2,
            "turned back on, both warn"
        );
    }

    #[test]
    fn subvolumes_of_one_file_system_are_one_disk_named_by_the_outermost() {
        let paths = ["/home/u", "/", "/data"].map(PathBuf::from);
        let fs = |p: &Path| match p.to_str()? {
            "/home/u" => Some((35, "/home".into())),
            "/" => Some((35, "/".into())),
            _ => None,
        };
        assert_eq!(
            disks(&paths, fs),
            [(35, PathBuf::from("/"), Path::new("/home/u"))]
        );
        let apart = |p: &Path| Some((p.as_os_str().len() as u64, p.to_path_buf()));
        assert_eq!(disks(&paths, apart).len(), 3);
    }

    #[test]
    fn the_bin_button_shows_only_with_something_in_the_bin() {
        let mut r = disk(1, 812 << 20, 20 * GB);
        assert_eq!(buttons(&r), ["Open", "Clean Up..."]);
        r.bin = true;
        assert_eq!(buttons(&r), ["Open", "Clean Up...", "Empty Recycle Bin"]);
        assert_eq!(
            balloon(&r),
            (
                "Low Disk Space".to_string(),
                "The disk of / has only 812 MB free of 20.0 GB.".to_string()
            )
        );
    }

    #[test]
    fn both_button_sets_show_whole_on_every_glass_sheet() {
        use reprisekit::controls::notifysheet::{SheetContent, sheet_layout};
        use reprisekit::style::SheetShape;
        let text = reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default());
        let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
        let mut r = disk(1, 812 << 20, 20 * GB);
        let (title, body) = balloon(&r);
        for bin in [false, true] {
            r.bin = bin;
            let owned = buttons(&r);
            let actions: Vec<&str> = owned.iter().map(String::as_str).collect();
            let c = SheetContent {
                app: "Drives",
                when: "now",
                title: &title,
                body: &body,
                actions: &actions,
                action_icons: &[],
                reply: None,
                has_picture: false,
                has_app_icon: true,
            };
            for shape in [SheetShape::Lozenge, SheetShape::Halo, SheetShape::Droplet] {
                let lay = sheet_layout(&theme, &text, shape, &c, true).unwrap();
                let whole: Vec<Option<String>> =
                    actions.iter().map(|a| Some(a.to_string())).collect();
                let labels: Vec<_> = (lay.labels.iter())
                    .map(|l| l.clone().map(String::from))
                    .collect();
                assert_eq!(labels, whole, "{shape:?}, bin {bin}");
            }
        }
    }
}
