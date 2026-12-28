//! Writes `[[outputs]]` and `[[touchscreens]]` entries of `config.toml`; `toml_edit` leaves the
//! rest of the file as it was.

use std::path::{Path, PathBuf};

use repriseapp::heads::{Head, Transform};
use repriseconf::config::{
    Config, OutputConfig, TouchscreenEntry, VrrPolicy, find_touchscreen, primary_output,
};
use repriseconf::displays::{
    Layouts, Monitor, Plug, is_built_in, monitor_ids, outputs_fingerprint,
};
use repriseconf::hz_string;
use repriseconf::outputs::{
    OUTPUTS, bare, check_outputs, entries, entries_mut, entry_mut, keys as entry_keys,
};
use repriseconf::projection::Home;
use repriseconf::startmenu::{remove_entries, tables, write_list};

use crate::model::OutputWallpaper;
use reprisekit::{glob, tr};
use toml_edit::{Array, DocumentMut, Item, Table, TableLike, Value, value};

/// A None leaves that key as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OutputKeys {
    /// Width, height and refresh in mHz; a refresh of 0 is written without its `@`.
    pub mode: Option<(i32, i32, i32)>,
    pub transform: Option<Transform>,
    /// A whole number is written as an integer.
    pub scale: Option<f64>,
    pub adaptive_sync: Option<VrrPolicy>,
    pub position: Option<(i32, i32)>,
    /// `Some(None)` removes the key.
    pub icc_profile: Option<Option<PathBuf>>,
}

/// A touchscreen's device name and the output it covers; None for the one Reprise finds.
pub type TouchPick = (String, Option<String>);

fn mode_text((w, h, mhz): (i32, i32, i32)) -> String {
    if mhz > 0 { format!("{w}x{h}@{}", hz_string(mhz)) } else { format!("{w}x{h}") }
}

pub fn read_wallpapers(doc: &DocumentMut) -> Vec<OutputWallpaper> {
    let text = |t: &dyn TableLike, k: &str| {
        (t.get(k).and_then(Item::as_str)).unwrap_or_default().to_string()
    };
    entries(doc)
        .into_iter()
        .filter_map(|t| {
            let o = OutputWallpaper {
                name: t.get("name")?.as_str()?.to_string(),
                monitor: entry_keys(t).1.map(str::to_string),
                wallpaper: text(t, "wallpaper"),
                position: text(t, "wallpaper_position"),
            };
            (!o.wallpaper.is_empty() || !o.position.is_empty()).then_some(o)
        })
        .collect()
}

/// The desktop takes an output's picture from the entries that set one.
fn sets_wallpaper(t: &dyn TableLike) -> bool {
    ["wallpaper", "wallpaper_position"]
        .iter()
        .any(|k| t.get(k).and_then(Item::as_str).is_some_and(|v| !v.is_empty()))
}

/// Writes the keys that moved from `base` to `want` into the entry the desktop reads them from. An
/// entry left holding only its name and monitor goes. `doc` is unchanged on Err.
pub fn write_wallpapers(
    doc: &mut DocumentMut,
    want: &[OutputWallpaper],
    base: &[OutputWallpaper],
) -> Result<(), String> {
    let of = |list: &[OutputWallpaper], o: &OutputWallpaper| {
        (list.iter().find(|l| l.same_entry(o))).cloned().unwrap_or_else(|| OutputWallpaper {
            name: o.name.clone(),
            monitor: o.monitor.clone(),
            ..Default::default()
        })
    };
    let mut all: Vec<&OutputWallpaper> = want.iter().chain(base).collect();
    all.dedup_by(|a, b| a.same_entry(b));
    let moved: Vec<(OutputWallpaper, OutputWallpaper)> =
        (all.iter()).map(|o| (of(want, o), of(base, o))).filter(|(w, b)| w != b).collect();
    if moved.is_empty() {
        return Ok(());
    }
    check_outputs(doc)?;
    for (w, b) in moved {
        let keys = [
            ("wallpaper", &w.wallpaper, &b.wallpaper),
            ("wallpaper_position", &w.position, &b.position),
        ];
        let own = (w.name.as_str(), w.monitor.as_deref());
        let shown = (entries(doc).iter()).position(|t| entry_keys(*t) == own && sets_wallpaper(*t));
        let moved = || keys.iter().filter(|(_, v, was)| v != was);
        let gone: Vec<&str> = moved().filter(|(_, v, _)| v.is_empty()).map(|k| k.0).collect();
        let only_gone = gone.len() == moved().count();
        let table = match shown {
            Some(at) if only_gone && bare(entries(doc)[at], &gone) => {
                let mut places = 0..;
                remove_entries(doc, &OUTPUTS, |_| places.next() == Some(at));
                continue;
            }
            Some(at) => entries_mut(doc).swap_remove(at),
            None if only_gone => continue,
            None => entry_mut(doc, &w.name, w.monitor.as_deref().unwrap_or(&w.name)),
        };
        for (k, v, _) in moved() {
            match v.is_empty() {
                true => table.remove(k),
                false => table.insert(k, value(v.as_str())),
            };
        }
    }
    Ok(())
}

/// Updates the entry that counts for the monitor, or adds it at the end. `doc` is unchanged on Err.
pub fn set_output_in(
    doc: &mut DocumentMut,
    (id, name): &Plug,
    keys: &OutputKeys,
) -> Result<(), String> {
    let profile = match &keys.icc_profile {
        Some(Some(p)) => Some(Some(p.to_str().filter(|_| p.is_absolute()).ok_or_else(|| {
            tr!("outputwrite-not-absolute-path", path = p.display().to_string())
        })?)),
        Some(None) => Some(None),
        None => None,
    };
    check_outputs(doc)?;
    let table = entry_mut(doc, name, id);
    let mut set = |key: &str, v: Value| drop(table.insert(key, value(v)));
    if let Some(m) = keys.mode {
        set("mode", mode_text(m).into());
    }
    if let Some(s) = keys.scale {
        set("scale", if s.fract() == 0.0 { (s as i64).into() } else { s.into() });
    }
    match keys.adaptive_sync {
        Some(VrrPolicy::Off) => set("adaptive_sync", false.into()),
        Some(VrrPolicy::On) => set("adaptive_sync", true.into()),
        Some(VrrPolicy::Fullscreen) => set("adaptive_sync", "fullscreen".into()),
        None => {}
    }
    if let Some((x, y)) = keys.position {
        set("position", Array::from_iter([x, y].map(i64::from)).into());
    }
    if let Some(Some(p)) = profile {
        set("icc_profile", p.into());
    }
    // Without the key a monitor is not turned, but a panel that is mounted turned is.
    let needs = |t: &Transform, table: &dyn TableLike| {
        *t != Transform::Normal || table.contains_key("transform") || is_built_in(name)
    };
    if let Some(t) = keys.transform.filter(|t| needs(t, table)) {
        table.insert("transform", value(t.name()));
    }
    if profile == Some(None) {
        table.remove("icc_profile");
    }
    Ok(())
}

const TOUCHSCREENS: repriseconf::Key = repriseconf::key("", "touchscreens");

/// The entry named `device` goes before the first one that matches it. With `output` None it goes,
/// or stays without an output where another entry would set one.
fn set_touch_in(doc: &mut DocumentMut, device: &str, output: Option<&str>) -> Result<(), String> {
    let read = |t: &dyn TableLike| {
        let name = t.get("name").map_or(Some("*"), Item::as_str)?;
        let output = t.get("output").and_then(Item::as_str).filter(|o| !o.is_empty());
        Some(TouchscreenEntry { name: name.into(), output: output.map(str::to_string) })
    };
    let old = repriseconf::get(doc, &TOUCHSCREENS).and_then(tables).unwrap_or_default();
    let mut list: Vec<TouchscreenEntry> = old.into_iter().filter_map(read).collect();
    let first = list.iter().position(|t| glob::whole(&t.name, device)).unwrap_or(list.len());
    if let Some(own) = list.iter().position(|t| t.name == device) {
        list.remove(own);
    }
    let other = find_touchscreen(&list, device).and_then(|t| t.output.as_ref());
    if output.is_some() || other.is_some() {
        let output = output.map(str::to_string);
        list.insert(first, TouchscreenEntry { name: device.into(), output });
    }
    let same = |pass, a: &TouchscreenEntry, b: &TouchscreenEntry| match pass {
        0 => a == b,
        _ => a.name == b.name,
    };
    write_list(doc, &TOUCHSCREENS, &list, read, same, |t| {
        let output = t.output.as_ref().map(|o| ("output", value(o)));
        Table::from_iter([("name", value(&t.name))].into_iter().chain(output))
    })
}

pub fn plugs(heads: &[Head]) -> Vec<Plug> {
    ids(heads).into_iter().zip(heads.iter().map(|h| h.name.clone())).collect()
}

/// One that is gone from `heads` is named by its connector alone.
pub fn plug(heads: &[Head], name: &str) -> Plug {
    (plugs(heads).into_iter().find(|(_, c)| c == name))
        .unwrap_or_else(|| (name.to_string(), name.to_string()))
}

/// By which the compositor tells the monitors of `heads` apart, in their order.
pub fn ids<'a>(heads: impl IntoIterator<Item = &'a Head>) -> Vec<String> {
    let monitors: Vec<Monitor<'_>> = (heads.into_iter())
        .map(|h| Monitor { connector: &h.name, make: &h.make, model: &h.model, serial: &h.serial })
        .collect();
    monitor_ids(&monitors)
}

pub fn outputs_in(config: &str) -> Vec<OutputConfig> {
    Config::parse_lenient(config).map(|(c, _)| c.outputs).unwrap_or_default()
}

pub fn touchscreens_in(config: &str) -> Vec<TouchscreenEntry> {
    Config::parse_lenient(config).map(|(c, _)| c.touchscreens).unwrap_or_default()
}

/// The saved side-by-side arrangement in `layouts` first, else the `[[outputs]]` entry.
pub fn homes(connected: &[Head], layouts: &str, config: &str) -> Vec<(String, Home)> {
    let (ids, outputs) = (ids(connected), outputs_in(config));
    let saved = Layouts::parse(layouts);
    let extended = (saved.find(&ids, &outputs_fingerprint(&outputs)))
        .and_then(|l| l.extended())
        .unwrap_or_default();
    let names: Vec<String> = connected.iter().map(|h| h.name.clone()).collect();
    let homes = repriseconf::projection::homes(extended, &ids, &names, &outputs);
    names.into_iter().zip(homes).collect()
}

/// The one the saved layout for the `connected` monitors marks, else the one `config` marks.
pub fn session_primary(connected: &[Head], layouts: &str, config: &str) -> Option<String> {
    let (ids, outputs) = (ids(connected), outputs_in(config));
    let saved = Layouts::parse(layouts);
    let marked = (saved.find(&ids, &outputs_fingerprint(&outputs)))
        .and_then(|l| l.monitors.iter().find(|(_, m)| m.primary))
        .and_then(|(id, _)| ids.iter().position(|i| i == id));
    match marked {
        Some(i) => Some(connected[i].name.clone()),
        None => primary_output(&outputs, &plugs(connected)).map(str::to_string),
    }
}

/// The compositor keeps its primary through the reload and saves the layouts again under the new
/// `[[outputs]]`.
pub fn layouts_behind(layouts: &str, config: &str) -> bool {
    let saved = Layouts::parse(layouts);
    !saved.list.is_empty() && saved.outputs_seen != outputs_fingerprint(&outputs_in(config))
}

pub fn set_output(text: &str, plug: &Plug, keys: &OutputKeys) -> Result<String, String> {
    repriseconf::change(text, |doc| set_output_in(doc, plug, keys))
}

/// All in one write, or none of them. Returns the file's text; Err is the error box's.
pub fn save(
    path: &Path,
    outputs: &[(Plug, OutputKeys)],
    touch: &[TouchPick],
) -> Result<String, String> {
    let set = |text: &str| {
        let mut outputs = outputs.iter();
        let text = outputs
            .try_fold(text.to_string(), |text, (plug, keys)| set_output(&text, plug, keys))?;
        repriseconf::change(&text, |doc| {
            touch.iter().try_for_each(|(d, o)| set_touch_in(doc, d, o.as_deref()))
        })
    };
    repriseconf::edit_config(path, set)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backgroundpage::{OwnKey, set_for_monitor};

    fn keys() -> OutputKeys {
        OutputKeys::default()
    }

    /// On a monitor that says nothing of itself.
    fn set_output(text: &str, name: &str, keys: &OutputKeys) -> Result<String, String> {
        super::set_output(text, &plug(&[], name), keys)
    }

    #[test]
    fn a_touchscreen_has_one_entry_and_automatic_takes_it_out() {
        let set = |text: &str, output| {
            repriseconf::change(text, |doc| set_touch_in(doc, "ILITEK", output)).unwrap()
        };
        let other = "[[touchscreens]]\nname = \"ELAN\" # the panel\noutput = \"eDP-1\"\n";
        let added = set(other, Some("DP-1"));
        let entry = |output| {
            format!("{other}\n[[touchscreens]]\nname = \"ILITEK\"\noutput = \"{output}\"\n")
        };
        assert_eq!(added, entry("DP-1"));
        assert_eq!(set(&added, Some("DP-2")), entry("DP-2"));
        assert_eq!(set(&added, None), other);

        let own = |output: &str| format!("[[touchscreens]]\nname = \"ILITEK\"\n{output}\n");
        for name in ["# ours\nname = \"ILITEK*\"\n", ""] {
            let theirs = format!("[[touchscreens]]\n{name}output = \"DP-1\" # left\n");
            let picked = format!("{other}\n{}{theirs}", own("output = \"DP-2\"\n"));
            let automatic = format!("{other}\n{}{theirs}", own(""));
            let below = format!("{other}\n{theirs}\n{}", own("output = \"eDP-1\""));
            for text in [format!("{other}\n{theirs}"), below, automatic.clone()] {
                assert_eq!(set(&text, Some("DP-2")), picked, "{text}");
                assert_eq!(set(&text, None), automatic, "{text}");
            }
            assert_eq!(set(&picked, None), automatic);
        }
    }

    #[test]
    fn an_emptied_entry_goes_and_a_second_with_its_name_stays() {
        let text = "[[outputs]]\nname = \"DP-1\"\nwallpaper = \"/a.png\"\n\n[[outputs]]\nname = \"DP-1\"\nscale = 2\n";
        let base = read_wallpapers(&text.parse().unwrap());
        let out = repriseconf::change(text, |doc| write_wallpapers(doc, &[], &base)).unwrap();
        assert_eq!(out, "[[outputs]]\nname = \"DP-1\"\nscale = 2\n");
    }

    #[test]
    fn a_picture_on_a_second_entry_of_a_name_is_shown_and_emptied_there() {
        let text = "[[outputs]]\nname = \"DP-1\"\nscale = 2\n\n[[outputs]]\nname = \"DP-1\"\nwallpaper = \"/a.png\"\n";
        let base = read_wallpapers(&text.parse().unwrap());
        assert_eq!(
            (base.iter()).map(|o| (o.name.as_str(), o.wallpaper.as_str())).collect::<Vec<_>>(),
            [("DP-1", "/a.png")]
        );
        let out = repriseconf::change(text, |doc| write_wallpapers(doc, &[], &base)).unwrap();
        assert_eq!(out, "[[outputs]]\nname = \"DP-1\"\nscale = 2\n");
    }

    #[test]
    fn a_mode_without_a_refresh_is_written_without_hz() {
        let out = set_output("", "Virtual-1", &OutputKeys { mode: Some((1280, 800, 0)), ..keys() })
            .unwrap();
        assert!(out.contains("mode = \"1280x800\"\n"), "{out}");
        let out =
            set_output("", "Virtual-1", &OutputKeys { mode: Some((1920, 1080, 59_940)), ..keys() })
                .unwrap();
        assert!(out.contains("mode = \"1920x1080@59.94\"\n"), "{out}");
    }

    #[test]
    fn a_new_entry_goes_at_the_end_and_keeps_the_file() {
        let text = "terminal = \"foot\"\n\n[idle]\nlock_after = 0\n";
        let out = set_output(
            text,
            "HDMI-A-1",
            &OutputKeys {
                mode: Some((1920, 1080, 60_000)),
                transform: Some(Transform::Rotate90),
                ..keys()
            },
        )
        .unwrap();
        assert_eq!(
            out,
            format!(
                "{text}\n[[outputs]]\nname = \"HDMI-A-1\"\nmode = \"1920x1080@60\"\ntransform = \"90\"\n"
            )
        );
    }

    #[test]
    fn an_inline_outputs_array_is_edited_not_refused() {
        let mode = OutputKeys { mode: Some((1920, 1080, 60_000)), ..keys() };
        for (list, after) in [
            (
                "# the desk\n  { name = \"DP-1\", scale = 2 }, { name = \"DP-2\" }",
                "# the desk\n  { name = \"DP-1\", scale = 2, mode = \"1920x1080@60\" }, { name = \"DP-2\" }",
            ),
            (
                "# { name = \"DP-2\" },",
                "# { name = \"DP-2\" },\n  { name = \"DP-1\", mode = \"1920x1080@60\" },",
            ),
        ] {
            let text = format!("# screens\noutputs = [\n  {list}\n] # mine\n");
            assert_eq!(set_output(&text, "DP-1", &mode).unwrap(), text.replace(list, after));
        }
        assert_eq!(
            set_output("outputs = [1]\n", "DP-1", &keys()).unwrap_err(),
            "outputs in config.toml is not a list of [[outputs]] tables. Correct it, then try \
             again."
        );
    }

    #[test]
    fn adaptive_sync_is_written_as_a_bool_or_fullscreen_and_read_back() {
        let mut text = String::new();
        for (name, p) in [("DP-1", VrrPolicy::Fullscreen), ("DP-2", VrrPolicy::Off)] {
            let vrr = OutputKeys { adaptive_sync: Some(p), ..OutputKeys::default() };
            text = set_output(&text, name, &vrr).unwrap();
        }
        assert!(text.contains("name = \"DP-1\"\nadaptive_sync = \"fullscreen\"\n"), "{text}");
        assert!(text.contains("name = \"DP-2\"\nadaptive_sync = false\n"), "{text}");
        let read: Vec<_> = outputs_in(&text).iter().map(|o| o.adaptive_sync).collect();
        assert_eq!(read, [Some(VrrPolicy::Fullscreen), Some(VrrPolicy::Off)]);
    }

    #[test]
    fn an_existing_entry_keeps_its_other_keys_and_its_comments() {
        let text = "[[outputs]]\n# the laptop panel\nname = \"eDP-1\"\nscale = 1.5\nmode = \"1280x800\"\n\n[[outputs]]\nname = \"DP-1\"\ntransform = \"90\"\n";
        let out = set_output(
            text,
            "DP-1",
            &OutputKeys {
                transform: Some(Transform::Normal),
                adaptive_sync: Some(VrrPolicy::On),
                ..keys()
            },
        )
        .unwrap();
        assert_eq!(
            out,
            "[[outputs]]\n# the laptop panel\nname = \"eDP-1\"\nscale = 1.5\nmode = \"1280x800\"\n\n[[outputs]]\nname = \"DP-1\"\ntransform = \"normal\"\nadaptive_sync = true\n"
        );
    }

    #[test]
    fn a_scale_is_written_into_the_entry_100_percent_included() {
        let text = "[[outputs]]\nname = \"Virtual-1\"\nmode = \"1920x1080@60\"\n";
        let at = |s: f64| OutputKeys { scale: Some(s), ..keys() };
        let out = set_output(text, "Virtual-1", &at(1.5)).unwrap();
        assert_eq!(
            out,
            "[[outputs]]\nname = \"Virtual-1\"\nmode = \"1920x1080@60\"\nscale = 1.5\n"
        );
        let out = set_output(&out, "Virtual-1", &at(2.0)).unwrap();
        assert!(out.contains("scale = 2\n"), "{out}");
        let out = set_output(&out, "Virtual-1", &at(1.0)).unwrap();
        assert_eq!(out, format!("{text}scale = 1\n"));
        let text = format!("{} # the TV's own\n", text.trim_end());
        let all = OutputKeys {
            mode: Some((1920, 1080, 60_000)),
            transform: Some(Transform::Normal),
            ..at(1.0)
        };
        assert_eq!(set_output(&text, "Virtual-1", &all).unwrap(), format!("{text}scale = 1\n"));
        let panel = set_output("", "eDP-1", &all).unwrap();
        assert!(panel.contains("transform = \"normal\"\n"), "it may be mounted turned: {panel}");
    }

    #[test]
    fn an_error_leaves_the_doc_as_it_was() {
        let text = "# top\noutputs = [1]\n# end\n";
        let mut doc: DocumentMut = text.parse().unwrap();
        assert!(set_output_in(&mut doc, &plug(&[], "DP-1"), &keys()).is_err());
        assert_eq!(doc.to_string(), text);
    }

    #[test]
    fn an_end_of_file_comment_moves_above_the_new_entry() {
        let out = set_output(
            "[idle]\nlock_after = 0\n# note\n",
            "DP-1",
            &OutputKeys { adaptive_sync: Some(VrrPolicy::On), ..keys() },
        )
        .unwrap();
        assert_eq!(
            out,
            "[idle]\nlock_after = 0\n# note\n\n[[outputs]]\nname = \"DP-1\"\nadaptive_sync = true\n"
        );
    }

    #[test]
    fn saving_an_output_edits_the_file_in_place() {
        let dir = std::env::temp_dir().join(format!("reprise-outputwrite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "# mine\n").unwrap();
        let keys = OutputKeys { adaptive_sync: Some(VrrPolicy::On), ..keys() };
        let vrr = [(plug(&[], "DP-1"), keys)];
        let text = "# mine\n\n[[outputs]]\nname = \"DP-1\"\nadaptive_sync = true\n";
        assert_eq!(save(&path, &vrr, &[]).as_deref(), Ok(text));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        std::fs::write(&path, "[[[").unwrap();
        let refused = save(&path, &vrr, &[]).unwrap_err();
        assert!(refused.starts_with("config.toml has a mistake in line 1: "), "{refused}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[[[");
        std::fs::write(&path, "outputs = 1\n").unwrap();
        assert_eq!(
            save(&path, &vrr, &[]),
            Err(
                "outputs in config.toml is not a list of [[outputs]] tables. Correct it, then try \
                 again."
                    .into()
            )
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_place_is_written_as_two_numbers() {
        let at = OutputKeys { position: Some((-1280, 56)), ..OutputKeys::default() };
        assert_eq!(
            set_output("", "DP-1", &at).unwrap(),
            "[[outputs]]\nname = \"DP-1\"\nposition = [-1280, 56]\n"
        );
    }

    #[test]
    fn a_profile_is_written_read_back_and_removed() {
        let set = |text: &str, p: Option<&str>| {
            let keys = OutputKeys { icc_profile: Some(p.map(PathBuf::from)), ..keys() };
            set_output(text, "DP-1", &keys).unwrap()
        };
        let text = set("[[outputs]]\nname = \"DP-1\"\nscale = 2\n", Some("/a b/x.icc"));
        assert!(text.contains("icc_profile = \"/a b/x.icc\"\n"), "{text}");
        assert!(text.contains("scale = 2\n"), "the rest stays: {text}");
        let icc = |text: &str| outputs_in(text)[0].icc_profile.clone();
        assert_eq!(icc(&text), Some(PathBuf::from("/a b/x.icc")));
        let gone = set(&text, None);
        assert!(!gone.contains("icc_profile"), "{gone}");
        assert_eq!(icc(&gone), None);
        let keys = OutputKeys { icc_profile: Some(Some(PathBuf::from("x.icc"))), ..keys() };
        assert!(set_output("", "DP-1", &keys).is_err(), "a relative path");
    }

    #[test]
    fn a_change_goes_to_the_connected_monitors_entry_and_names_it() {
        let write = |text: &str, id: &str| {
            let at = OutputKeys { scale: Some(2.0), ..keys() };
            super::set_output(text, &(id.into(), "DP-1".into()), &at).unwrap()
        };
        let plain =
            "[[outputs]]\n# the desk\nname = \"DP-1\" # left\nwallpaper = \"/a.png\"\nshade = 3\n";
        let dell = format!("{plain}monitor = \"Dell||1\"\nscale = 2\n");
        assert_eq!(write(plain, "Dell||1"), dell);
        assert_eq!(write(plain, "Dell||1|DP-1"), dell, "beside another without a serial number");
        assert_eq!(write(plain, "DP-1"), format!("{plain}scale = 2\n"), "nothing to name");
        let lg = "\n[[outputs]]\nname = \"DP-1\"\nmonitor = \"LG||\"\nscale = 2\n";
        assert_eq!(write(&dell, "LG||"), format!("{dell}{lg}"));
        let both = format!("{plain}{lg}");
        assert_eq!(write(&both, "LG||"), both, "the one without stays");
    }

    #[test]
    fn a_picture_of_a_monitor_goes_into_its_own_entry_alone() {
        let text = "[[outputs]]\nname = \"DP-1\"\nmonitor = \"Dell||\"\nwallpaper = \"/dell.png\"\n\n\
                    [[outputs]]\nname = \"DP-1\"\nscale = 2\n";
        let base = read_wallpapers(&text.parse().unwrap());
        let lg = OutputWallpaper {
            name: "DP-1".into(),
            monitor: Some("LG||".into()),
            wallpaper: "/lg.png".into(),
            ..Default::default()
        };
        let want = [&base[..], std::slice::from_ref(&lg)].concat();
        let out = repriseconf::change(text, |doc| write_wallpapers(doc, &want, &base)).unwrap();
        assert_eq!(out, format!("{text}monitor = \"LG||\"\nwallpaper = \"/lg.png\"\n"));
        assert_eq!(read_wallpapers(&out.parse().unwrap()), want);
        let gone = repriseconf::change(&out, |doc| write_wallpapers(doc, &[lg], &want)).unwrap();
        assert!(gone.contains("/lg.png") && !gone.contains("Dell"), "{gone}");
        let old = "[[outputs]]\nname = \"DP-1\"\nscale = 2\nwallpaper = \"/a.png\"\n\
                   wallpaper_position = \"fit\"\n";
        let base = crate::model::load(old);
        let mut want = base.clone();
        let plug = ("LG||".into(), "DP-1".into());
        set_for_monitor(&mut want, &plug, OwnKey::Wallpaper, "/lg.png".into());
        let out = crate::model::save(old, &want, &base).unwrap();
        assert_eq!(out, format!("{}monitor = \"LG||\"\n", old.replace("/a.png", "/lg.png")));
    }
}
