//! Reading `config.toml` into [`Settings`] and writing it back.

use super::fields::{GLASS_STYLE, INTERFACE, fields};
use super::shortcuts::{
    DENIED, GLOBALS, KEYBINDS, keybind_entries, merge_denied, merge_programs, place_moved,
    program_tables, read_programs, read_shortcuts, shortcut_tables,
};
use super::{
    ACTIONS, ProgramShortcut, Settings, Shortcut, check_keys, check_program_keys, default_chord,
    glass_swatch,
};
use repriseconf::config::parse_hhmm;
use repriseconf::fields::words;
use repriseconf::{Key, get, key as k, remove, remove_table_if_empty, set};
use reprisekit::interface::Interface;
use reprisekit::tr;
use toml_edit::{Array, DocumentMut, Item, Value};

/// Read for the Remote Desktop page and never written: no page sets it.
const LOCKER: Key = k("power", "locker");

const WALLPAPER: Key = k("wallpaper", "image");

/// The look the High Contrast shortcut replaced, which its off puts back.
const HIGH_CONTRAST_RESTORE: Key = k("accessibility", "high_contrast_restore");
const HIGH_CONTRAST_RESTORE_SCHEME: Key = k("accessibility", "high_contrast_restore_scheme");

/// `[glass] transmission` and `inactive_lift`, read for the Appearance sample and never written:
/// no page sets them. A value the compositor would refuse leaves the default.
fn read_glass_optics(doc: &DocumentMut, s: &mut Settings) {
    let int = |v: &Value| v.as_integer().and_then(|i| u8::try_from(i).ok());
    if let Some(t) = get(doc, &k("glass", "transmission"))
        .and_then(Item::as_array)
        .map(|a| {
            a.iter()
                .filter_map(int)
                .filter(|&c| c <= 100)
                .collect::<Vec<u8>>()
        })
        .and_then(|t| <[u8; 3]>::try_from(t).ok())
    {
        s.glass_transmission = t;
    }
    if let Some(l) = get(doc, &k("glass", "inactive_lift"))
        .and_then(Item::as_value)
        .and_then(int)
        .filter(|&l| l <= reprisekit::glass::INACTIVE_LIFT_MAX)
    {
        s.glass_inactive_lift = l;
    }
}

fn defaults_in(doc: &DocumentMut) -> Settings {
    let text = |key| get(doc, key).and_then(Item::as_str).unwrap_or("");
    Settings::for_look(text(&INTERFACE), text(&GLASS_STYLE))
}

/// Glass under a High Contrast scheme, which lies on the scheme's colour while `[wallpaper] image`
/// is unset, as the compositor reads it.
fn lies_on_scheme(interface: &str, scheme: &str) -> bool {
    interface == Interface::Glass.as_str()
        && reprisekit::glass::contrast::Contrast::named(scheme).is_some()
}

/// Read every key the sheet knows out of `text`, leaving the rest of the
/// defaults of its interface in place. A file that does not parse gives
/// the defaults whole, as the compositor's own `Config::load` does.
pub fn load(text: &str) -> Settings {
    let Ok(mut doc) = text.parse::<DocumentMut>() else {
        log::warn!("config.toml does not parse; showing defaults");
        return Settings::default();
    };
    settle_mode_keys(&mut doc);
    let mut s = defaults_in(&doc);
    repriseconf::fields::load(&doc, &fields(), &mut s);
    if lies_on_scheme(&s.interface, &s.color_scheme) && get(&doc, &WALLPAPER).is_none() {
        s.wallpaper.clear();
    }
    read_glass_optics(&doc, &mut s);
    if let Some(list) = get(&doc, &KEYBINDS).and_then(read_shortcuts) {
        use repriseconf::keybind::{NONE, layered, same};
        // A default's "none" stays a row, shown and re-enabled from the list:
        // `layered` drops entries it reads as "none", so it sees them as "".
        let mut binds = layered(
            list,
            |b| (&b.keys, if b.action == NONE { "" } else { &b.action }),
            |k, a| Shortcut::new(k, a, ""),
        );
        let bound: Vec<String> = (binds.iter())
            .filter(|b| b.action != NONE)
            .map(|b| b.keys.clone())
            .collect();
        binds.retain(|b| {
            b.action != NONE || default_chord(&b.keys) && !bound.iter().any(|k| same(k, &b.keys))
        });
        place_moved(&mut binds);
        s.shortcuts = binds;
    }
    if let Some(list) = get(&doc, &GLOBALS).and_then(Item::as_array_of_tables) {
        s.programs = read_programs(list);
    }
    if let Some(arr) = get(&doc, &DENIED).and_then(Item::as_array) {
        s.denied = arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(str::to_string)
            .collect();
    }
    if let Some(menu) = crate::startmenu::read(&doc) {
        s.startmenu = menu;
    }
    s.tablet_pads = crate::tabletpage::read(&doc);
    s.window_rules = crate::windowrules::read(&doc);
    s.output_wallpapers = crate::outputwrite::read_wallpapers(&doc);
    if let Some(t) = doc.get("colors").and_then(Item::as_table_like) {
        s.colors = (t.iter())
            .filter(|(name, _)| *name != "background")
            .filter_map(|(name, v)| Some((name.to_string(), v.as_str()?.to_string())))
            .collect();
    }
    if let Some(locker) = get(&doc, &LOCKER).and_then(Item::as_str) {
        s.power_locker = locker.to_string();
    }
    if glass_swatch(&s.glass_color).is_none() {
        s.glass_custom = s.glass_color.clone();
    }
    s
}

/// Settle `[glass]`'s `mode`, `dark_from` and `dark_to` as the compositor reads `doc`: under
/// Glass they move into `[appearance]` where it leaves them out, under another interface they
/// apply to nothing and go.
fn settle_mode_keys(doc: &mut DocumentMut) {
    let glass = get(doc, &INTERFACE).and_then(Item::as_str) == Some("glass");
    let has = |doc: &DocumentMut, names: &[&'static str]| {
        names
            .iter()
            .any(|n| get(doc, &k("appearance", n)).is_some())
    };
    // The hours move as a pair: `[appearance]` setting either time keeps both of `[glass]`'s out.
    for names in [&["mode"][..], &["dark_from", "dark_to"]] {
        let take = !has(doc, names);
        for &name in names {
            let (new, old) = (k("appearance", name), k("glass", name));
            let Some(v) = get(doc, &old).and_then(Item::as_value).cloned() else {
                continue;
            };
            if glass && take && set(doc, &new, v).is_err() {
                continue;
            }
            remove(doc, &old);
        }
    }
    remove_table_if_empty(doc, "glass");
}

/// Write into `text` the fields the sheet moved, `want` against `base`, touching as little as possible: keys the sheet did not move are left alone even if the file changed under it, keys moved back to the interface's default are removed (and tables left empty, unless a comment sits on or under the header), tables are created only when a key needs one.
///
/// `Err` when `text` does not parse; the caller must not write then.
pub fn save(text: &str, want: &Settings, base: &Settings) -> Result<String, String> {
    let mut doc = text.parse::<DocumentMut>().map_err(|e| e.to_string())?;
    // What the file says today, with the defaults standing in for the
    // keys it leaves out.
    let have = load(text);
    // The defaults of the interface and style the file names once this save
    // lands: the sheet's when it moved them, else the ones on disk.
    let moved = |of: fn(&Settings) -> &String| of(want) != of(base) && of(want) != of(&have);
    let pick = |of: fn(&Settings) -> &String| if moved(of) { of(want) } else { of(&have) };
    let mut def = Settings::for_look(pick(|s| &s.interface), pick(|s| &s.glass_style));
    // A picture picked where the look shows none by itself is written, its own built-in too. With
    // the key unset, a new interface's built-in came with it and is no pick.
    if want.wallpaper != base.wallpaper
        && !want.wallpaper.is_empty()
        && lies_on_scheme(pick(|s| &s.interface), pick(|s| &s.color_scheme))
        && (want.interface == base.interface || get(&doc, &WALLPAPER).is_some())
    {
        def.wallpaper.clear();
    }
    // Before the interface is written: the keys settle as the file read until now.
    let mode = (&want.mode, &want.dark_from, &want.dark_to);
    if mode != (&base.mode, &base.dark_from, &base.dark_to) || want.interface != base.interface {
        settle_mode_keys(&mut doc);
    }
    // A field the file leaves out and whose default the new look moves is written against that
    // default alone: the sheet's value may equal the old look's default and still be the user's
    // pick. A key the file sets depends on no default, so it goes when the pick is the new one.
    let old = Settings::for_look(&have.interface, &have.glass_style);
    let (shifted, kept): (Vec<_>, Vec<_>) =
        (fields().into_iter()).partition(|f| !f.same(&old, &def) && get(&doc, f.key()).is_none());
    repriseconf::fields::save(&mut doc, &kept, want, base, &have, &def)
        .map_err(|e| e.to_string())?;
    repriseconf::fields::save(&mut doc, &shifted, want, &def, &def, &def)
        .map_err(|e| e.to_string())?;
    // A look picked here stays when the High Contrast shortcut turns off.
    if want.color_scheme != base.color_scheme || want.interface != base.interface {
        remove(&mut doc, &HIGH_CONTRAST_RESTORE);
        remove(&mut doc, &HIGH_CONTRAST_RESTORE_SCHEME);
        remove_table_if_empty(&mut doc, HIGH_CONTRAST_RESTORE.table);
    }
    // The list is written whole or not at all: a table's comments do not
    // survive a rewrite anyway.
    if want.shortcuts != base.shortcuts && want.shortcuts != have.shortcuts {
        let entries = keybind_entries(&want.shortcuts);
        if entries.is_empty() {
            remove(&mut doc, &KEYBINDS);
        } else {
            doc[KEYBINDS.name] = Item::ArrayOfTables(shortcut_tables(&entries));
        }
    }
    // Merged per entry: the portal writes these too.
    if want.programs != base.programs {
        let list = merge_programs(&want.programs, &base.programs, &have.programs);
        if list.is_empty() {
            remove(&mut doc, &GLOBALS);
        } else {
            doc[GLOBALS.name] = Item::ArrayOfTables(program_tables(&list));
        }
    }
    if want.denied != base.denied {
        let list = merge_denied(&want.denied, &base.denied, &have.denied);
        if list.is_empty() {
            remove(&mut doc, &DENIED);
            remove_table_if_empty(&mut doc, DENIED.table);
        } else {
            let arr: Array = list.iter().map(String::as_str).collect();
            set(&mut doc, &DENIED, Value::Array(arr)).map_err(|e| e.to_string())?;
        }
    }
    crate::startmenu::write(&mut doc, &want.startmenu, &base.startmenu, &have.startmenu);
    crate::tabletpage::write(&mut doc, &want.tablet_pads, &base.tablet_pads);
    crate::windowrules::write(
        &mut doc,
        &want.window_rules,
        &base.window_rules,
        &have.window_rules,
    );
    crate::outputwrite::write_wallpapers(
        &mut doc,
        &want.output_wallpapers,
        &base.output_wallpapers,
    )?;
    Ok(doc.to_string())
}

/// `config.toml` changed under the sheet: every value `want` still holds as `base` (what the sheet loaded or last saved) takes `fresh`'s, the file as it reads now; a value the user moved stays pending. The window rules merge, so the rules added or removed outside join the pending edits.
pub fn rebase(want: &mut Settings, base: &Settings, fresh: &Settings) {
    fn keep<T: PartialEq + Clone>(out: &mut T, want: &T, base: &T) {
        if want != base {
            *out = want.clone();
        }
    }
    let mut out = fresh.clone();
    for f in fields() {
        if !f.same(want, base) {
            f.copy(want, &mut out);
        }
    }
    keep(
        &mut out.glass_custom,
        &want.glass_custom,
        &base.glass_custom,
    );
    keep(&mut out.shortcuts, &want.shortcuts, &base.shortcuts);
    keep(&mut out.programs, &want.programs, &base.programs);
    keep(&mut out.denied, &want.denied, &base.denied);
    keep(&mut out.startmenu, &want.startmenu, &base.startmenu);
    keep(&mut out.tablet_pads, &want.tablet_pads, &base.tablet_pads);
    keep(
        &mut out.output_wallpapers,
        &want.output_wallpapers,
        &base.output_wallpapers,
    );
    out.window_rules =
        crate::windowrules::merge(&want.window_rules, &base.window_rules, &fresh.window_rules);
    *want = out;
}

/// The keys whose values `a` and `b` hold apart, in the field table's order.
pub fn keys_apart(a: &Settings, b: &Settings) -> Vec<Key> {
    (fields().iter())
        .filter(|f| !f.same(a, b))
        .map(|f| *f.key())
        .collect()
}

/// The keys the sheet edits that `text` sets, whatever their values.
pub fn keys_in(text: &str) -> Vec<Key> {
    let Ok(doc) = text.parse::<DocumentMut>() else {
        return Vec::new();
    };
    let lists = [
        crate::startmenu::STARTMENU,
        crate::startmenu::CHANGES,
        KEYBINDS,
    ];
    (fields().iter().map(|f| *f.key()))
        .chain(lists)
        .filter(|k| get(&doc, k).is_some())
        .collect()
}

/// `text` with `keys` taken out, and the tables they leave empty.
pub fn without_keys(text: &str, keys: &[Key]) -> Result<String, String> {
    let mut doc = text.parse::<DocumentMut>().map_err(|e| e.to_string())?;
    for k in keys {
        if get(&doc, k).is_none() {
            continue;
        }
        remove(&mut doc, k);
        remove_table_if_empty(&mut doc, k.table);
    }
    Ok(doc.to_string())
}

#[cfg(test)]
pub fn keys() -> Vec<Key> {
    fields().iter().map(|f| *f.key()).collect()
}

/// Copy the fields of `keys` from `from` into `to`.
pub fn copy_keys(keys: &[Key], from: &Settings, to: &mut Settings) {
    for f in fields().iter().filter(|f| keys.contains(f.key())) {
        f.copy(from, to);
    }
}

/// The sheet's interface moved from `from` to `s.interface`: the scheme goes back to the new interface's own, and every field `text` leaves unset that held `from`'s default takes the new one's. Moved back to `loaded`'s interface, the scheme and glass colour are `loaded`'s again.
pub fn switch_interface(s: &mut Settings, from: &str, text: &str, loaded: &Settings) {
    let old = Settings::for_look(from, &s.glass_style);
    follow_defaults(s, &old, text);
    if s.interface == loaded.interface {
        s.color_scheme = loaded.color_scheme.clone();
        s.glass_color = loaded.glass_color.clone();
        let own = Settings::for_look(&s.interface, &s.glass_style).wallpaper;
        if lies_on_scheme(&s.interface, &s.color_scheme)
            && s.wallpaper == own
            && !keys_in(text).contains(&WALLPAPER)
        {
            s.wallpaper.clear();
        }
    } else {
        s.color_scheme.clear();
    }
}

/// The Style combo moved off `from`: every field `text` leaves unset that held `from`'s default
/// takes the new style's.
pub fn switch_style(s: &mut Settings, from: &str, text: &str) {
    let old = Settings::for_look(&s.interface, from);
    follow_defaults(s, &old, text);
}

/// Each field `text` leaves unset that holds `old`'s default takes `s`'s look's.
fn follow_defaults(s: &mut Settings, old: &Settings, text: &str) {
    let doc = text
        .parse::<DocumentMut>()
        .unwrap_or_else(|_| DocumentMut::new());
    let new = Settings::for_look(&s.interface, &s.glass_style);
    for f in fields() {
        if get(&doc, f.key()).is_none() && f.same(s, old) {
            f.copy(&new, s);
        }
    }
}

/// What keeps the compositor from taking the snap layouts `text` names, worded: too many, or the
/// first entry that does not parse and why. None when it takes them.
pub fn snap_layouts_problem(text: &str) -> Option<String> {
    use reprisekit::snaplayouts::{SpecFault, ZONE_MAX, ZoneLayout};
    let specs: Vec<&str> = words(text).collect();
    if specs.len() > ZONE_MAX {
        return Some(tr!(
            "model-io-snap-layouts-too-many",
            max = ZONE_MAX.to_string(),
            got = specs.len().to_string()
        ));
    }
    let (n, e) = (specs.iter().enumerate())
        .find_map(|(i, s)| ZoneLayout::parse(s).err().map(|e| (i + 1, e)))?;
    let (fault, part) = match e.fault {
        SpecFault::Mixed => ("mixed", String::new()),
        SpecFault::Weight(w) => ("weight", w),
        SpecFault::Parts(p) => ("parts", p),
        SpecFault::Bands => ("bands", String::new()),
    };
    Some(tr!(
        "model-io-snap-layout-bad",
        n = n.to_string(),
        spec = e.spec,
        fault = fault,
        part = part,
        max = ZONE_MAX.to_string()
    ))
}

/// What Apply refuses before writing: a bind's key that will not bind, or a program key changed from `base` that fails `check_program_keys`.
pub fn validate(s: &Settings, base: &Settings) -> Result<(), String> {
    if s.nl_from == s.nl_to {
        return Err(tr!("model-io-the-night-lights-from-and-to"));
    }
    if let (Some(f), Some(t)) = (parse_hhmm(&s.dark_from), parse_hhmm(&s.dark_to))
        && f == t
    {
        return Err(tr!("model-io-dark-hours-must-differ"));
    }
    // A file already holding equal times still applies other changes; the compositor drops the key alone.
    if s.quiet_hours != base.quiet_hours
        && let [from, to] = &s.quiet_hours[..]
        && let (Some(f), Some(t)) = (parse_hhmm(from), parse_hhmm(to))
        && f == t
    {
        return Err(tr!("model-io-the-quiet-hours-from-and-to"));
    }
    for sc in &s.shortcuts {
        check_keys(&sc.keys)?;
        if sc.action == repriseconf::keybind::NONE && default_chord(&sc.keys) {
            continue;
        }
        if !ACTIONS.contains(&sc.action.as_str()) {
            return Err(tr!("model-io-a-shortcuts-action-is-not-one"));
        }
        if sc.action == "spawn" && sc.command.trim().is_empty() {
            return Err(tr!("model-io-a-spawn-shortcut-needs-a-command"));
        }
    }
    if let Some(why) = snap_layouts_problem(&s.snap_layouts) {
        return Err(why);
    }
    if s.window_rules != base.window_rules
        && let Some(i) = (s.window_rules.iter()).position(|r| r.app_id.trim().is_empty())
    {
        return Err(tr!(
            "model-io-window-rule-needs-app-id",
            n = (i + 1).to_string()
        ));
    }
    let as_loaded = |p: &ProgramShortcut| {
        (base.programs.iter()).any(|b| b.app == p.app && b.id == p.id && b.keys == p.keys)
    };
    for p in s.programs.iter().filter(|p| !as_loaded(p)) {
        if let Err(why) = check_program_keys(&p.keys, &p.keys) {
            let name = if p.description.is_empty() {
                &p.id
            } else {
                &p.description
            };
            return Err(tr!(
                "model-io-program-keys-refused",
                name = name.to_string(),
                why = why
            ));
        }
    }
    Ok(())
}
