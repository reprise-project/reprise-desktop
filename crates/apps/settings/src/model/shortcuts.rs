use super::Settings;
use repriseconf::startmenu::{merged, one_each, one_side, paired, tables, write_list};
use repriseconf::{Key, key as k};
use reprisekit::controls::hotkey::Chord;
use reprisekit::keycap::shown_chord;
use reprisekit::tr;
use toml_edit::{DocumentMut, Item, Table, TableLike};

/// One `[[keybinds]]` entry; `keys` as the compositor parses it ("Super+Shift+b"), `command` for
/// `spawn` alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub keys: String,
    pub action: String,
    pub command: String,
    /// The default chord this bind was moved off; the file holds that chord as a
    /// [`NONE`](repriseconf::keybind::NONE) entry.
    pub stands_for: Option<&'static str>,
}

impl Shortcut {
    pub fn new(keys: &str, action: &str, command: &str) -> Shortcut {
        Shortcut {
            keys: keys.into(),
            action: action.into(),
            command: command.into(),
            stands_for: None,
        }
    }
}

/// One `[[global_shortcuts]]` entry, bound by a program through the portal; `keys` is empty when
/// unassigned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramShortcut {
    pub app: String,
    pub id: String,
    pub description: String,
    pub keys: String,
}

/// A row of the Shortcuts list by what config.toml has of it, as the file may change under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// Without what it stands for, which the entries around it decide.
    Bind(Shortcut),
    Program {
        app: String,
        id: String,
    },
    Denied(String),
}

/// `spawn`, the one with a command, then [`ACTION_NAMES`](repriseconf::keybind::ACTION_NAMES) in
/// its order.
pub const ACTIONS: [&str; repriseconf::keybind::ACTION_NAMES.len() + 1] = {
    let names = repriseconf::keybind::ACTION_NAMES;
    let mut out = ["spawn"; repriseconf::keybind::ACTION_NAMES.len() + 1];
    let mut i = 0;
    while i < names.len() {
        out[i + 1] = names[i].0;
        i += 1;
    }
    out
};

pub fn default_shortcuts() -> Vec<Shortcut> {
    (repriseconf::keybind::DEFAULTS.iter()).map(|(k, a)| Shortcut::new(k, a, "")).collect()
}

/// The only chords a [`repriseconf::keybind::NONE`] row unbinds.
pub fn default_chord(keys: &str) -> bool {
    default_on(keys).is_some()
}

/// As (keys, action).
fn default_on(keys: &str) -> Option<(&'static str, &'static str)> {
    use repriseconf::keybind::{DEFAULTS, same};
    DEFAULTS.iter().find(|(k, _)| same(keys, k)).copied()
}

fn overridden(b: &Shortcut) -> Option<(&'static str, &'static str)> {
    use repriseconf::keybind::DEFAULTS;
    let stood = |&&(k, _): &&(&str, &str)| b.stands_for == Some(k);
    default_on(&b.keys).or_else(|| DEFAULTS.iter().find(stood).copied())
}

/// A [`NONE`](repriseconf::keybind::NONE) is a row only on a default's chord that no bind holds.
pub(super) fn drop_void(binds: &mut Vec<Shortcut>) {
    use repriseconf::keybind::{NONE, same};
    let bound: Vec<String> =
        (binds.iter()).filter(|b| b.action != NONE).map(|b| b.keys.clone()).collect();
    binds.retain(|b| {
        b.action != NONE || default_chord(&b.keys) && !bound.iter().any(|k| same(k, &b.keys))
    });
}

/// The file does not say which moved bind was which default, so binds pair with unbound default
/// chords only when they are as many.
fn pairs_moved(binds: &[Shortcut], action: &str) -> bool {
    use repriseconf::keybind::{DEFAULTS, NONE, same};
    let held = |k: &str| (binds.iter()).any(|b| b.action != NONE && same(&b.keys, k));
    let unbound = (DEFAULTS.iter()).filter(|&&(k, a)| a == action && !held(k)).count();
    let off = (binds.iter()).filter(|b| b.action == action && !default_chord(&b.keys)).count();
    unbound == off
}

/// The file keeps a default given new keys as a "none" entry on its chord and a bind elsewhere:
/// this pairs them again, in file order, so the bind shows in the default's row.
pub(super) fn place_moved(binds: &mut Vec<Shortcut>) {
    let mut taken = Vec::new();
    for action in ACTIONS {
        if !pairs_moved(binds, action) {
            continue;
        }
        let nones = (binds.iter().enumerate()).filter_map(|(i, b)| {
            let def = (b.action == repriseconf::keybind::NONE).then(|| default_on(&b.keys));
            def.flatten().filter(|&(_, a)| a == action).map(|(k, _)| (i, k))
        });
        let off = (binds.iter().enumerate())
            .filter(|(_, b)| b.action == action && !default_chord(&b.keys))
            .map(|(j, _)| j);
        for ((i, k), j) in nones.zip(off).collect::<Vec<_>>() {
            binds[i] = Shortcut { stands_for: Some(k), ..binds[j].clone() };
            taken.push(j);
        }
    }
    taken.sort_unstable();
    for j in taken.into_iter().rev() {
        binds.remove(j);
    }
}

/// A default given new keys stands for its old chord only while [`place_moved`] would pair the two
/// on a reload.
pub fn replace(s: &mut Settings, i: usize, mut sc: Shortcut) {
    use repriseconf::keybind::same;
    let old = &s.shortcuts[i];
    let others_on =
        |k: &str| (s.shortcuts.iter().enumerate()).any(|(j, o)| j != i && same(&o.keys, k));
    let stood =
        old.stands_for.or_else(|| default_on(&old.keys).map(|(k, _)| k).filter(|k| !others_on(k)));
    sc.stands_for = stood.filter(|k| !same(k, &sc.keys) && !default_chord(&sc.keys));
    s.shortcuts[i] = sc;
    let stood_action = s.shortcuts[i].stands_for.and_then(default_on).map(|(_, a)| a);
    if stood_action.is_some_and(|a| !pairs_moved(&s.shortcuts, a)) {
        s.shortcuts[i].stands_for = None;
    }
}

/// Empty keys are fine: unassigned. `shown` names the keys in the reason.
pub fn check_program_keys(keys: &str, shown: &str) -> Result<(), String> {
    if keys.is_empty() {
        return Ok(());
    }
    repriseconf::keybind::check(keys)?;
    if repriseconf::keybind::mouse(keys).is_some() {
        return Err(tr!("model-shortcuts-program-mouse"));
    }
    if repriseconf::keybind::modifier_only(keys) {
        return Err(tr!("model-shortcuts-a-program-shortcut-ends-in-a"));
    }
    if repriseconf::keybind::reserved(keys) {
        return Err(tr!("model-shortcuts-kept-by-desktop", shown = shown.to_string()));
    }
    if repriseconf::keybind::types_text(keys) {
        return Err(tr!(
            "model-shortcuts-types-text",
            shown = shown.to_string(),
            ctrl = shown_chord("Ctrl"),
            alt = shown_chord("Alt"),
            super_key = shown_chord("Super")
        ));
    }
    Ok(())
}

/// An unknown action comes back as it is: the conflict note passes `taken_keys`' program texts
/// here.
pub fn action_text(action: &str, command: Option<&str>) -> String {
    match action {
        "spawn" => match command.filter(|c| !c.is_empty()) {
            Some(c) => tr!("model-shortcuts-run", command = c.to_string()),
            None => tr!("model-shortcuts-run-a-command"),
        },
        repriseconf::keybind::NONE => tr!("model-shortcuts-nothing"),
        a => repriseconf::keybind::describe(a).map_or_else(|| a.into(), |(_, what)| what),
    }
}

/// "A or B"; None when nothing binds it.
pub fn keys_for(binds: &[Shortcut], action: &str) -> Option<String> {
    (binds.iter().filter(|b| b.action == action))
        .map(|b| chord_text(&b.keys))
        .reduce(|init, last| tr!("model-shortcuts-or", init = init, last = last))
}

/// "A", "A and B" or "A, B and C"; None for no parts.
pub fn and_list(parts: &[String]) -> Option<String> {
    match parts {
        [] => None,
        [one] => Some(one.clone()),
        [init @ .., last] => {
            Some(tr!("model-shortcuts-and", init = init.join(", "), last = last.as_str()))
        }
    }
}

/// `keys` as the page shows them ([`Chord::shown`]); keys that do not parse as written.
pub fn chord_text(keys: &str) -> String {
    Chord::parse(keys).map_or_else(|| keys.to_string(), |c| c.shown())
}

pub fn program_text(p: &ProgramShortcut, name: &str) -> String {
    let what = if p.description.is_empty() { &p.id } else { &p.description };
    tr!("model-shortcuts-program-text", name = name.to_string(), what = what.to_string())
}

pub const KEYBINDS: Key = k("", "keybinds");

fn text(t: &dyn TableLike, name: &str) -> Option<String> {
    t.get(name).and_then(Item::as_str).map(str::to_string)
}

/// `[[keybinds]]` as shortcuts, None when it is no list. An entry without `keys` or `action` is
/// skipped, as the compositor does.
pub(super) fn read_shortcuts(item: &Item) -> Option<Vec<Shortcut>> {
    Some(tables(item)?.into_iter().filter_map(read_shortcut).collect())
}

fn read_shortcut(t: &dyn TableLike) -> Option<Shortcut> {
    Some(Shortcut {
        keys: text(t, "keys")?,
        action: repriseconf::keybind::current_name(&text(t, "action")?).into(),
        command: text(t, "command").unwrap_or_default(),
        stands_for: None,
    })
}

/// `have` is what the file reads as: a row on a chord that `want` leaves alone stays, one that
/// binds nothing or a default too. Err when the file holds something else than a list of tables.
pub(super) fn write_shortcuts(
    doc: &mut DocumentMut,
    want: &[Shortcut],
    have: &[Shortcut],
) -> Result<(), String> {
    use repriseconf::keybind;
    let listed = doc.get(KEYBINDS.name).and_then(|l| l.clone().into_array_of_tables().ok());
    let file: Vec<(Shortcut, bool)> = (listed.iter().flatten())
        .filter_map(|t| Some((read_shortcut(t)?, has_comment(t))))
        .collect();
    let rows: Vec<Shortcut> = file.iter().map(|(r, _)| r.clone()).collect();
    let (want, have) = (keybind_entries(want), keybind_entries(have));
    let does = |list: &[Shortcut], keys: &str| -> Vec<(String, String)> {
        (list.iter())
            .filter(|b| b.keys == keys || keybind::same(&b.keys, keys))
            .map(|b| (b.action.clone(), b.command.clone()))
            .collect()
    };
    let stays = |b: &&Shortcut| does(&want, &b.keys) == does(&have, &b.keys);
    // The comment on a row may tell of the ones below it, so a row back at its default stays with it.
    let back = (file.iter())
        .filter(|(r, noted)| *noted && !stays(&r) && does(&want, &r.keys).is_empty())
        .filter_map(|(r, _)| Some(Shortcut::new(&r.keys, default_on(&r.keys)?.1, "")));
    let entries: Vec<Shortcut> = (rows.iter().filter(stays).cloned())
        .chain(back)
        .chain(want.iter().filter(|b| !stays(b)).cloned())
        .collect();
    let mut placed: Vec<_> =
        paired(&rows, &entries, 3, one_bind).into_iter().zip(entries).collect();
    placed.sort_by_key(|(at, _)| at.unwrap_or(usize::MAX));
    let entries: Vec<Shortcut> = placed.into_iter().map(|(_, b)| b).collect();
    write_list(doc, &KEYBINDS, &entries, read_shortcut, one_bind, |sc| {
        let mut t = Table::new();
        t["keys"] = toml_edit::value(&sc.keys);
        t["action"] = toml_edit::value(&sc.action);
        if sc.action == "spawn" {
            t["command"] = toml_edit::value(&sc.command);
        }
        t
    })
}

/// As [`paired`] asks: the chord tells a bind before what it does.
fn one_bind(pass: usize, r: &Shortcut, w: &Shortcut) -> bool {
    match pass {
        0 => r == w,
        1 => repriseconf::keybind::same(&r.keys, &w.keys),
        _ => r.action == w.action && r.command == w.command,
    }
}

/// `want`'s edits since `base` over `have`, what the file holds now, as [`merged`]: the binds and
/// the programs' own. None too where both gave one chord something to do, in one list or in two.
pub(super) fn merge_shortcuts(
    want: &Settings,
    base: &Settings,
    have: &Settings,
) -> Option<(Vec<Shortcut>, Vec<ProgramShortcut>)> {
    let lists = [base, want, have].map(|s| s.shortcuts.as_slice());
    let mut binds = merged(lists, one_bind, |[b, w, h]| {
        // Another entry decides what one stands for, so that is no change to it.
        let bare = |s: &Shortcut| Shortcut::new(&s.keys, &s.action, &s.command);
        let met = one_side([&bare(b), &bare(w), &bare(h)])?;
        [h, w].into_iter().find(|s| bare(s) == met).cloned()
    })?;
    drop_void(&mut binds);
    let programs = merge_programs(&want.programs, &base.programs, &have.programs)?;
    let sides = [want, have].map(|s| bound(&s.shortcuts, &s.programs));
    let sides = sides.each_ref().map(Vec::as_slice);
    one_each(bound(&binds, &programs), sides, |a, b| repriseconf::keybind::same(a, b))?;
    Some((binds, programs))
}

/// The chord of each row that does something.
fn bound<'a>(binds: &'a [Shortcut], programs: &'a [ProgramShortcut]) -> Vec<&'a str> {
    let binds = binds.iter().filter(|b| b.action != repriseconf::keybind::NONE).map(|b| &b.keys);
    let programs = programs.iter().map(|p| &p.keys).filter(|keys| !keys.is_empty());
    binds.chain(programs).map(String::as_str).collect()
}

/// Whether a comment is above `t`'s header, beside it or among its keys.
fn has_comment(t: &Table) -> bool {
    let around = [t.decor().prefix(), t.decor().suffix()].into_iter().flatten();
    around.filter_map(|s| s.as_str()).any(|s| s.contains('#')) || t.to_string().contains('#')
}

/// Each default chord `binds` changes ("none" when nothing holds it), then the binds on no default
/// chord.
fn keybind_entries(binds: &[Shortcut]) -> Vec<Shortcut> {
    use repriseconf::keybind::{DEFAULTS, NONE, same};
    let mut out = Vec::new();
    for &(keys, action) in DEFAULTS {
        let mine: Vec<&Shortcut> = binds.iter().filter(|b| same(&b.keys, keys)).collect();
        match mine[..] {
            [] => out.push(Shortcut::new(keys, NONE, "")),
            [b] if *b == Shortcut::new(keys, action, "") => {}
            _ => out.extend(mine.into_iter().cloned()),
        }
    }
    let on_a_default = |b: &Shortcut| DEFAULTS.iter().any(|(k, _)| same(&b.keys, k));
    out.extend(binds.iter().filter(|b| !on_a_default(b)).cloned());
    // Only the entries around it say what a bind stands for.
    out.iter_mut().for_each(|b| b.stands_for = None);
    out
}

pub(super) const GLOBALS: Key = k("", "global_shortcuts");

pub(super) const DENIED: Key = k("portal", "shortcuts_denied");

pub(super) fn read_programs(item: &Item) -> Option<Vec<ProgramShortcut>> {
    Some(tables(item)?.into_iter().filter_map(read_program).collect())
}

fn read_program(t: &dyn TableLike) -> Option<ProgramShortcut> {
    Some(ProgramShortcut {
        app: text(t, "app")?,
        id: text(t, "id")?,
        description: text(t, "description").unwrap_or_default(),
        // The compositor gives a program no key that types text.
        keys: text(t, "keys").filter(|k| !repriseconf::keybind::types_text(k)).unwrap_or_default(),
    })
}

pub(super) fn write_programs(
    doc: &mut DocumentMut,
    list: &[ProgramShortcut],
) -> Result<(), String> {
    let same = |pass, r: &ProgramShortcut, w: &ProgramShortcut| match pass {
        0 => r == w,
        _ => r.app == w.app && r.id == w.id,
    };
    write_list(doc, &GLOBALS, list, read_program, same, |p| {
        let mut t = Table::new();
        t["app"] = toml_edit::value(&p.app);
        t["id"] = toml_edit::value(&p.id);
        t["description"] = toml_edit::value(&p.description);
        t["keys"] = toml_edit::value(&p.keys);
        t
    })
}

/// Applies `want`'s edits since `base` to `have`, what the file holds now: the portal may have
/// added programs while the sheet was open. None where both gave one other keys.
fn merge_programs(
    want: &[ProgramShortcut],
    base: &[ProgramShortcut],
    have: &[ProgramShortcut],
) -> Option<Vec<ProgramShortcut>> {
    let same = |a: &ProgramShortcut, b: &ProgramShortcut| a.app == b.app && a.id == b.id;
    have.iter()
        .filter(|h| !base.iter().any(|b| same(b, h)) || want.iter().any(|w| same(w, h)))
        .map(|h| match (want.iter().find(|w| same(w, h)), base.iter().find(|b| same(b, h))) {
            // The page sets the keys alone.
            (Some(w), Some(b)) => one_side([&b.keys, &w.keys, &h.keys])
                .map(|keys| ProgramShortcut { keys, ..h.clone() }),
            _ => Some(h.clone()),
        })
        .collect()
}

pub fn rows(s: &Settings) -> Vec<Row> {
    let binds =
        s.shortcuts.iter().map(|b| Row::Bind(Shortcut::new(&b.keys, &b.action, &b.command)));
    let programs = s.programs.iter().map(|p| Row::Program { app: p.app.clone(), id: p.id.clone() });
    binds.chain(programs).chain(s.denied.iter().cloned().map(Row::Denied)).collect()
}

/// A default becomes "none", a moved default leaves its old chord on "none" (the file cannot tell
/// it from a bind added after a removed default), and another row on a default's chord gives the
/// default back. Any other bind goes, as do these while another row holds the chord. A program
/// loses all its shortcuts, or its refusal, so it asks again.
pub fn forget(s: &mut Settings, i: usize) {
    use repriseconf::keybind::{NONE, same};
    match rows(s).into_iter().nth(i) {
        Some(Row::Bind(_)) => {
            let b = &s.shortcuts[i];
            let held = |keys: &str| {
                (s.shortcuts.iter().enumerate()).any(|(j, o)| j != i && same(&o.keys, keys))
            };
            match overridden(b) {
                Some((keys, action)) if *b == Shortcut::new(keys, action, "") => {
                    let sc = &mut s.shortcuts[i];
                    sc.action = NONE.into();
                    sc.command.clear();
                }
                Some((keys, _)) if b.stands_for.is_some() && !held(keys) => {
                    s.shortcuts[i] = Shortcut::new(keys, NONE, "");
                }
                Some((keys, action)) if !held(keys) => {
                    s.shortcuts[i] = Shortcut::new(keys, action, "");
                }
                _ => {
                    s.shortcuts.remove(i);
                }
            }
        }
        Some(Row::Program { app, .. }) => s.programs.retain(|p| p.app != app),
        Some(Row::Denied(app)) => s.denied.retain(|d| *d != app),
        None => {}
    }
}
