use super::fields::{FIELDS, GLASS_STYLE, INTERFACE};
use super::shortcuts::{
    DENIED, GLOBALS, KEYBINDS, drop_void, merge_shortcuts, place_moved, read_programs,
    read_shortcuts, write_programs, write_shortcuts,
};
use super::{
    ACTIONS, OutputWallpaper, ProgramShortcut, Settings, Shortcut, check_program_keys, chord_text,
    default_chord, glass_swatch,
};
use repriseconf::config::parse_hhmm;
use repriseconf::fields::words;
use repriseconf::startmenu::{merged, merged_set, one_each};
use repriseconf::{Key, get, key as k, remove, set};
use reprisekit::interface::Interface;
use reprisekit::tr;
use std::path::PathBuf;
use toml_edit::{Array, DocumentMut, Item, Value};

/// Read for the Remote Desktop page and never written: no page sets it.
const LOCKER: Key = k("power", "locker");

/// Read for the Screen Saver and Lock page and never written: no page sets them.
const BATTERY_IDLE: [Key; 2] = [k("idle.battery", "blank_after"), k("idle.battery", "lock_after")];

/// Read for the check of `shm_gpu_copy` and never written: no page sets it.
const DISPLAY_GPU: Key = k("display", "gpu");

const WALLPAPER: Key = k("wallpaper", "image");

/// The look the High Contrast shortcut replaced, which its off puts back.
const HIGH_CONTRAST_RESTORE: Key = k("accessibility", "high_contrast_restore");
const HIGH_CONTRAST_RESTORE_SCHEME: Key = k("accessibility", "high_contrast_restore_scheme");

fn defaults_in(doc: &DocumentMut) -> Settings {
    let text = |key| get(doc, key).and_then(Item::as_str).unwrap_or("");
    Settings::for_look(text(&INTERFACE), text(&GLASS_STYLE))
}

/// Glass under a High Contrast scheme, which lies on the scheme's colour while `[wallpaper] image`
/// is unset, as the compositor reads it.
fn lies_on_scheme(interface: &str, scheme: &str) -> bool {
    interface == Interface::Glass.name()
        && reprisekit::glass::contrast::Contrast::named(scheme).is_some()
}

/// A file that does not parse gives the defaults whole, as the compositor's `Config::load` does.
pub fn load(text: &str) -> Settings {
    let Ok(doc) = text.parse::<DocumentMut>() else {
        log::warn!("config.toml does not parse; showing defaults");
        return Settings::default();
    };
    let mut s = defaults_in(&doc);
    repriseconf::fields::load(&doc, FIELDS, &mut s);
    if lies_on_scheme(&s.interface, &s.color_scheme) && get(&doc, &WALLPAPER).is_none() {
        s.wallpaper.clear();
    }
    if let Some(list) = get(&doc, &KEYBINDS).and_then(read_shortcuts) {
        use repriseconf::keybind::{NONE, layered};
        // A default's "none" stays a row, shown and re-enabled from the list:
        // `layered` drops entries it reads as "none", so it sees them as "".
        let mut binds = layered(
            list,
            |b| (&b.keys, if b.action == NONE { "" } else { &b.action }),
            |k, a| Shortcut::new(k, a, ""),
        );
        drop_void(&mut binds);
        place_moved(&mut binds);
        s.shortcuts = binds;
    }
    if let Some(list) = get(&doc, &GLOBALS).and_then(read_programs) {
        s.programs = list;
    }
    if let Some(arr) = get(&doc, &DENIED).and_then(Item::as_array) {
        s.denied = arr.iter().filter_map(|v| v.as_str()).map(str::to_string).collect();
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
    s.battery_idle = BATTERY_IDLE.map(|key| get(&doc, &key).and_then(Item::as_integer));
    // The desktop takes no other path.
    s.display_gpu = (get(&doc, &DISPLAY_GPU).and_then(Item::as_str).map(PathBuf::from))
        .filter(|p| p.is_absolute());
    if glass_swatch(&s.glass_color).is_none() {
        s.glass_custom = s.glass_color.clone();
    }
    s
}

/// Writes what differs between `want` and `base` into `text`; a key back at its default goes. Err
/// when `text` does not parse or holds something else where a list goes.
pub fn save(text: &str, want: &Settings, base: &Settings) -> Result<String, String> {
    repriseconf::change(text, |doc| {
        let (have, mut met) = (load(text), want.clone());
        if let Some(why) = merge_moved(&mut met, want, base, &have).pop() {
            return Err(why);
        }
        save_in(doc, &have, &met, base)
    })
}

fn save_in(
    doc: &mut DocumentMut,
    have: &Settings,
    want: &Settings,
    base: &Settings,
) -> Result<(), String> {
    // The look the file names once this save lands.
    let moved = |of: fn(&Settings) -> &String| of(want) != of(base) && of(want) != of(have);
    let pick = |of: fn(&Settings) -> &String| if moved(of) { of(want) } else { of(have) };
    let mut def = Settings::for_look(pick(|s| &s.interface), pick(|s| &s.glass_style));
    // A picture picked where the look shows none by itself is written, its own built-in too. With
    // the key unset, a new interface's built-in came with it and is no pick.
    if want.wallpaper != base.wallpaper
        && !want.wallpaper.is_empty()
        && lies_on_scheme(pick(|s| &s.interface), pick(|s| &s.color_scheme))
        && (want.interface == base.interface || get(doc, &WALLPAPER).is_some())
    {
        def.wallpaper.clear();
    }
    // A field the file leaves out and whose default the new look moves is written against that
    // default alone: the sheet's value may equal the old look's default and still be the user's
    // pick. A key the file sets depends on no default, so it goes when the pick is the new one.
    let old = Settings::for_look(&have.interface, &have.glass_style);
    let (shifted, kept): (Vec<_>, Vec<_>) =
        FIELDS.iter().partition(|f| !f.same(&old, &def) && get(doc, f.key()).is_none());
    repriseconf::fields::save(doc, kept, want, base, have, &def)?;
    repriseconf::fields::save(doc, shifted, want, &def, &def, &def)?;
    // A look picked here stays when the High Contrast shortcut turns off.
    if want.color_scheme != base.color_scheme || want.interface != base.interface {
        remove(doc, &HIGH_CONTRAST_RESTORE);
        remove(doc, &HIGH_CONTRAST_RESTORE_SCHEME);
    }
    if want.shortcuts != have.shortcuts {
        write_shortcuts(doc, &want.shortcuts, &have.shortcuts)?;
    }
    if want.programs != have.programs {
        write_programs(doc, &want.programs)?;
    }
    if want.denied != have.denied {
        if want.denied.is_empty() {
            remove(doc, &DENIED);
        } else {
            let arr: Array = want.denied.iter().map(String::as_str).collect();
            set(doc, &DENIED, Value::Array(arr))?;
        }
    }
    crate::startmenu::write(doc, &want.startmenu, &have.startmenu)?;
    crate::tabletpage::write(doc, &want.tablet_pads, &base.tablet_pads)?;
    crate::windowrules::write(doc, &want.window_rules, &have.window_rules)?;
    crate::outputwrite::write_wallpapers(doc, &want.output_wallpapers, &have.output_wallpapers)
}

/// Puts what `want` moved from `base` into `out`, a list entry by entry. One where that takes a
/// guess is left as in `have`, the file now, and a text for a box comes back for it.
fn merge_moved(
    out: &mut Settings,
    want: &Settings,
    base: &Settings,
    have: &Settings,
) -> Vec<String> {
    fn take<T: Clone>(out: &mut Vec<T>, met: Option<Vec<T>>, have: &[T]) -> bool {
        let fits = met.is_some();
        *out = met.unwrap_or_else(|| have.to_vec());
        fits
    }
    let (binds, programs) = merge_shortcuts(want, base, have).unzip();
    let rules =
        crate::windowrules::merge(&want.window_rules, &base.window_rules, &have.window_rules);
    let [old, mine, now] = [base, want, have].map(|settings| settings.output_wallpapers.as_slice());
    let papers = merged([old, mine, now], OutputWallpaper::became, OutputWallpaper::met)
        .and_then(|met| one_each(met, [mine, now], OutputWallpaper::same_entry));
    let denied = merged_set([&base.denied, &want.denied, &have.denied]);
    let mut lists: Vec<(bool, &str)> =
        (FIELDS.iter()).map(|f| (f.merge([base, want, have], out), f.key().name)).collect();
    lists.extend([
        (take(&mut out.denied, denied, &have.denied), DENIED.name),
        (
            take(&mut out.shortcuts, binds, &have.shortcuts)
                & take(&mut out.programs, programs, &have.programs),
            KEYBINDS.name,
        ),
        (take(&mut out.window_rules, rules, &have.window_rules), crate::windowrules::KEY.name),
        (take(&mut out.output_wallpapers, papers, &have.output_wallpapers), "outputs"),
    ]);
    let mut told: Vec<String> = (lists.iter().filter(|(fits, _)| !fits))
        .map(|&(_, list)| tr!("model-list-changed", list = list))
        .collect();
    let menus = [&base.startmenu, &want.startmenu, &have.startmenu];
    let menu = crate::startmenu::merge(menus.map(Vec::as_slice));
    if !take(&mut out.startmenu, menu, &have.startmenu) {
        told.push(tr!("model-startmenu-changed"));
    }
    told
}

/// Takes `fresh`, the file as it reads now, for every value `want` still holds as in `base`; a
/// value the user moved stays pending. A text for a box for each list whose edits had to go.
#[must_use]
pub fn rebase(want: &mut Settings, base: &Settings, fresh: &Settings) -> Vec<String> {
    fn keep<T: PartialEq + Clone>(out: &mut T, want: &T, base: &T) {
        if want != base {
            *out = want.clone();
        }
    }
    let mut out = fresh.clone();
    let told = merge_moved(&mut out, want, base, fresh);
    keep(&mut out.glass_custom, &want.glass_custom, &base.glass_custom);
    keep(&mut out.tablet_pads, &want.tablet_pads, &base.tablet_pads);
    *want = out;
    told
}

pub fn keys_apart(a: &Settings, b: &Settings) -> Vec<Key> {
    FIELDS.iter().filter(|f| !f.same(a, b)).map(|f| *f.key()).collect()
}

pub fn keys_in(text: &str) -> Vec<Key> {
    let Ok(doc) = text.parse::<DocumentMut>() else {
        return Vec::new();
    };
    let lists = [crate::startmenu::STARTMENU, crate::startmenu::CHANGES, KEYBINDS];
    (FIELDS.iter().map(|f| *f.key())).chain(lists).filter(|k| get(&doc, k).is_some()).collect()
}

/// Tables left empty go too.
pub fn without_keys(text: &str, keys: &[Key]) -> Result<String, String> {
    repriseconf::change(text, |doc| {
        keys.iter().for_each(|k| remove(doc, k));
        Ok(())
    })
}

#[cfg(test)]
pub fn keys() -> Vec<Key> {
    FIELDS.iter().map(|f| *f.key()).collect()
}

pub fn copy_keys(keys: &[Key], from: &Settings, to: &mut Settings) {
    for f in FIELDS.iter().filter(|f| keys.contains(f.key())) {
        f.copy(from, to);
    }
}

/// Every field `text` leaves unset that held `from`'s default takes the new interface's. Back on
/// `loaded`'s interface, the scheme and glass colour are `loaded`'s again.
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

/// Every field `text` leaves unset that held `from`'s default takes the new style's.
pub fn switch_style(s: &mut Settings, from: &str, text: &str) {
    let old = Settings::for_look(&s.interface, from);
    follow_defaults(s, &old, text);
}

fn follow_defaults(s: &mut Settings, old: &Settings, text: &str) {
    let doc = text.parse::<DocumentMut>().unwrap_or_else(|_| DocumentMut::new());
    let new = Settings::for_look(&s.interface, &s.glass_style);
    for f in FIELDS {
        if get(&doc, f.key()).is_none() && f.same(s, old) {
            f.copy(&new, s);
        }
    }
}

/// Why the compositor would refuse the layouts `text` names; None when it takes them.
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

/// Why Apply refuses `s`. What stands in `base` as well does not count: the desktop skips it.
pub fn validate(s: &Settings, base: &Settings) -> Result<(), String> {
    let equal = |from: &str, to: &str| parse_hhmm(from).is_some_and(|f| parse_hhmm(to) == Some(f));
    if (&s.nl_from, &s.nl_to) != (&base.nl_from, &base.nl_to) && equal(&s.nl_from, &s.nl_to) {
        return Err(tr!("model-io-the-night-lights-from-and-to"));
    }
    if (&s.dark_from, &s.dark_to) != (&base.dark_from, &base.dark_to)
        && equal(&s.dark_from, &s.dark_to)
    {
        return Err(tr!("model-io-dark-hours-must-differ"));
    }
    if s.quiet_hours != base.quiet_hours
        && let [from, to] = &s.quiet_hours[..]
        && equal(from, to)
    {
        return Err(tr!("model-io-the-quiet-hours-from-and-to"));
    }
    for sc in s.shortcuts.iter().filter(|sc| !base.shortcuts.contains(sc)) {
        let refused = |why| tr!("model-io-keys-refused", name = chord_text(&sc.keys), why = why);
        repriseconf::keybind::check(&sc.keys).map_err(refused)?;
        if sc.action == repriseconf::keybind::NONE && default_chord(&sc.keys) {
            continue;
        }
        if !ACTIONS.contains(&sc.action.as_str()) {
            return Err(refused(tr!("model-io-a-shortcuts-action-is-not-one")));
        }
        if sc.action == "spawn" && sc.command.trim().is_empty() {
            return Err(refused(tr!("model-io-a-spawn-shortcut-needs-a-command")));
        }
    }
    if s.snap_layouts != base.snap_layouts
        && let Some(why) = snap_layouts_problem(&s.snap_layouts)
    {
        return Err(why);
    }
    if let Some(i) = (s.window_rules.iter())
        .position(|r| r.app_id.trim().is_empty() && !base.window_rules.contains(r))
    {
        return Err(tr!("model-io-window-rule-needs-app-id", n = (i + 1).to_string()));
    }
    let as_loaded = |p: &ProgramShortcut| {
        (base.programs.iter()).any(|b| b.app == p.app && b.id == p.id && b.keys == p.keys)
    };
    for p in s.programs.iter().filter(|p| !as_loaded(p)) {
        if let Err(why) = check_program_keys(&p.keys, &p.keys) {
            let name = if p.description.is_empty() { &p.id } else { &p.description };
            return Err(tr!("model-io-keys-refused", name = name.to_string(), why = why));
        }
    }
    Ok(())
}
