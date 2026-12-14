use super::Settings;
use repriseconf::{Key, key as k};
use reprisekit::controls::hotkey::Chord;
use reprisekit::keycap::shown_chord;
use reprisekit::tr;
use toml_edit::{ArrayOfTables, Item, Table};

/// One `[[keybinds]]` entry as the sheet edits it: the key string the
/// compositor parses ("Super+Shift+b"), the action name and, for `spawn`,
/// the command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub keys: String,
    pub action: String,
    pub command: String,
    /// The default's chord this bind took the row of when its keys moved off it; the file holds
    /// that chord as a [`NONE`](repriseconf::keybind::NONE) entry.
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

/// One `[[global_shortcuts]]` entry: a key a program bound through the
/// portal; `keys` is empty when unassigned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramShortcut {
    pub app: String,
    pub id: String,
    pub description: String,
    pub keys: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Bind(usize),
    Program(usize),
    Denied(usize),
}

/// The compositor's action names: `spawn`, the one with a command, then every
/// [`ACTION_NAMES`](repriseconf::keybind::ACTION_NAMES) id in its order.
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

/// The compositor's default binds (`repriseconf::keybind::DEFAULTS`), which
/// a file's `[[keybinds]]` layer over.
pub fn default_shortcuts() -> Vec<Shortcut> {
    (repriseconf::keybind::DEFAULTS.iter())
        .map(|(k, a)| Shortcut::new(k, a, ""))
        .collect()
}

/// Whether `keys` is one of the default binds' chords, the only chords a
/// [`repriseconf::keybind::NONE`] row unbinds.
pub fn default_chord(keys: &str) -> bool {
    default_on(keys).is_some()
}

/// The default bind on chord `keys`, as (keys, action).
fn default_on(keys: &str) -> Option<(&'static str, &'static str)> {
    use repriseconf::keybind::{DEFAULTS, same};
    DEFAULTS.iter().find(|(k, _)| same(keys, k)).copied()
}

/// The default bind `b` overrides: the one on its chord, or the one it stands for.
fn overridden(b: &Shortcut) -> Option<(&'static str, &'static str)> {
    use repriseconf::keybind::DEFAULTS;
    let stood = |&&(k, _): &&(&str, &str)| b.stands_for == Some(k);
    default_on(&b.keys).or_else(|| DEFAULTS.iter().find(stood).copied())
}

/// Whether a reload puts `action`'s binds on no default chord in the rows of its unbound default
/// chords: only when they are as many, as the file does not say which bind was which default.
fn pairs_moved(binds: &[Shortcut], action: &str) -> bool {
    use repriseconf::keybind::{DEFAULTS, NONE, same};
    let held = |k: &str| (binds.iter()).any(|b| b.action != NONE && same(&b.keys, k));
    let unbound = (DEFAULTS.iter())
        .filter(|&&(k, a)| a == action && !held(k))
        .count();
    let off = (binds.iter())
        .filter(|b| b.action == action && !default_chord(&b.keys))
        .count();
    unbound == off
}

/// Puts each "none" row on a default's chord in the place of a bind on no default chord that
/// holds the default's action, pairing them in file order, as the file keeps a default given new
/// keys. An action pairs only under [`pairs_moved`].
pub(super) fn place_moved(binds: &mut Vec<Shortcut>) {
    let mut taken = Vec::new();
    for action in ACTIONS {
        if !pairs_moved(binds, action) {
            continue;
        }
        let nones = (binds.iter().enumerate()).filter_map(|(i, b)| {
            let def = (b.action == repriseconf::keybind::NONE).then(|| default_on(&b.keys));
            def.flatten()
                .filter(|&(_, a)| a == action)
                .map(|(k, _)| (i, k))
        });
        let off = (binds.iter().enumerate())
            .filter(|(_, b)| b.action == action && !default_chord(&b.keys))
            .map(|(j, _)| j);
        for ((i, k), j) in nones.zip(off).collect::<Vec<_>>() {
            binds[i] = Shortcut {
                stands_for: Some(k),
                ..binds[j].clone()
            };
            taken.push(j);
        }
    }
    taken.sort_unstable();
    for j in taken.into_iter().rev() {
        binds.remove(j);
    }
}

/// Row `i` edited to `sc`: a default's row given new keys on no default's chord stands for the
/// default's chord while no other row holds it and [`place_moved`] would pair it on a reload.
pub fn replace(s: &mut Settings, i: usize, mut sc: Shortcut) {
    use repriseconf::keybind::same;
    let old = &s.shortcuts[i];
    let others_on =
        |k: &str| (s.shortcuts.iter().enumerate()).any(|(j, o)| j != i && same(&o.keys, k));
    let stood = old.stands_for.or_else(|| {
        default_on(&old.keys)
            .map(|(k, _)| k)
            .filter(|k| !others_on(k))
    });
    sc.stands_for = stood.filter(|k| !same(k, &sc.keys) && !default_chord(&sc.keys));
    s.shortcuts[i] = sc;
    let stood_action = s.shortcuts[i]
        .stands_for
        .and_then(default_on)
        .map(|(_, a)| a);
    if stood_action.is_some_and(|a| !pairs_moved(&s.shortcuts, a)) {
        s.shortcuts[i].stands_for = None;
    }
}

pub fn check_keys(keys: &str) -> Result<(), String> {
    repriseconf::keybind::check(keys)
}

/// Why a program could not have `keys`, as `Err`: keys that would not
/// bind, or keys the compositor never gives a program (modifiers alone,
/// kept by the desktop, or typing text). Empty keys are fine: unassigned. `shown`
/// names the keys in the reason.
pub fn check_program_keys(keys: &str, shown: &str) -> Result<(), String> {
    if keys.is_empty() {
        return Ok(());
    }
    check_keys(keys)?;
    if repriseconf::keybind::mouse(keys).is_some() {
        return Err(tr!("model-shortcuts-program-mouse"));
    }
    if repriseconf::keybind::modifier_only(keys) {
        return Err(tr!("model-shortcuts-a-program-shortcut-ends-in-a"));
    }
    if repriseconf::keybind::reserved(keys) {
        return Err(tr!(
            "model-shortcuts-kept-by-desktop",
            shown = shown.to_string()
        ));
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

/// What a bind's row says it does: the plain name, "Run" and `command` for a spawn. An unknown
/// action comes back as-is, which the conflict note relies on for `taken_keys`' program texts.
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

/// Every chord bound to `action`, joined by " or ", each as its modifiers then the key's cap
/// ("Super+=", "Shift+Left Alt"); None when nothing binds it.
pub fn keys_for(binds: &[Shortcut], action: &str) -> Option<String> {
    let shown: Vec<String> = (binds.iter())
        .filter(|b| b.action == action)
        .map(|b| chord_text(&b.keys))
        .collect();
    (!shown.is_empty()).then(|| shown.join(" or "))
}

/// `parts` as one list, "A", "A and B" or "A, B and C"; None for no parts.
pub fn and_list(parts: &[String]) -> Option<String> {
    match parts {
        [] => None,
        [one] => Some(one.clone()),
        [init @ .., last] => Some(tr!(
            "model-shortcuts-and",
            init = init.join(", "),
            last = last.as_str()
        )),
    }
}

/// `keys` as the page shows them ([`Chord::shown`]); keys that do not parse as written.
pub fn chord_text(keys: &str) -> String {
    Chord::parse(keys).map_or_else(|| keys.to_string(), |c| c.shown())
}

pub fn program_text(p: &ProgramShortcut, name: &str) -> String {
    let what = if p.description.is_empty() {
        &p.id
    } else {
        &p.description
    };
    tr!(
        "model-shortcuts-program-text",
        name = name.to_string(),
        what = what.to_string()
    )
}

pub const KEYBINDS: Key = k("", "keybinds");

/// `[[keybinds]]` (or an inline `keybinds = [{...}]`) as shortcuts; None
/// when the item is neither. An entry without `keys` or `action` is
/// skipped (the compositor would reject the file).
pub(super) fn read_shortcuts(item: &Item) -> Option<Vec<Shortcut>> {
    let tables: Vec<&dyn toml_edit::TableLike> = if let Some(a) = item.as_array_of_tables() {
        a.iter().map(|t| t as &dyn toml_edit::TableLike).collect()
    } else {
        item.as_array()?
            .iter()
            .filter_map(|v| v.as_inline_table().map(|t| t as &dyn toml_edit::TableLike))
            .collect()
    };
    let text = |t: &dyn toml_edit::TableLike, name: &str| {
        t.get(name).and_then(Item::as_str).map(str::to_string)
    };
    Some(
        tables
            .iter()
            .filter_map(|t| {
                Some(Shortcut {
                    keys: text(*t, "keys")?,
                    action: repriseconf::keybind::current_name(&text(*t, "action")?).into(),
                    command: text(*t, "command").unwrap_or_default(),
                    stands_for: None,
                })
            })
            .collect(),
    )
}

/// The `[[keybinds]]` entries that layer over the defaults into `binds`:
/// each default chord `binds` holds otherwise (or "none" when it holds
/// nothing there), then the binds on no default chord.
pub(super) fn keybind_entries(binds: &[Shortcut]) -> Vec<Shortcut> {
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
    out
}

pub(super) fn shortcut_tables(list: &[Shortcut]) -> ArrayOfTables {
    let mut out = ArrayOfTables::new();
    for sc in list {
        let mut t = Table::new();
        t["keys"] = toml_edit::value(&sc.keys);
        t["action"] = toml_edit::value(&sc.action);
        if sc.action == "spawn" {
            t["command"] = toml_edit::value(&sc.command);
        }
        out.push(t);
    }
    out
}

pub(super) const GLOBALS: Key = k("", "global_shortcuts");

pub(super) const DENIED: Key = k("portal", "shortcuts_denied");

pub(super) fn read_programs(list: &ArrayOfTables) -> Vec<ProgramShortcut> {
    let text = |t: &Table, name: &str| t.get(name).and_then(Item::as_str).map(str::to_string);
    list.iter()
        .filter_map(|t| {
            Some(ProgramShortcut {
                app: text(t, "app")?,
                id: text(t, "id")?,
                description: text(t, "description").unwrap_or_default(),
                // The compositor gives a program no key that types text.
                keys: text(t, "keys")
                    .filter(|k| !repriseconf::keybind::types_text(k))
                    .unwrap_or_default(),
            })
        })
        .collect()
}

pub(super) fn program_tables(list: &[ProgramShortcut]) -> ArrayOfTables {
    let mut out = ArrayOfTables::new();
    for p in list {
        let mut t = Table::new();
        t["app"] = toml_edit::value(&p.app);
        t["id"] = toml_edit::value(&p.id);
        t["description"] = toml_edit::value(&p.description);
        t["keys"] = toml_edit::value(&p.keys);
        out.push(t);
    }
    out
}

/// `want`'s edits since `base`, applied to what the file holds now
/// (`have`): the portal may have added programs while the sheet was open.
/// The sheet only changes keys and removes entries.
pub(super) fn merge_programs(
    want: &[ProgramShortcut],
    base: &[ProgramShortcut],
    have: &[ProgramShortcut],
) -> Vec<ProgramShortcut> {
    let same = |a: &ProgramShortcut, b: &ProgramShortcut| a.app == b.app && a.id == b.id;
    have.iter()
        .filter(|h| !base.iter().any(|b| same(b, h)) || want.iter().any(|w| same(w, h)))
        .map(|h| {
            match (
                want.iter().find(|w| same(w, h)),
                base.iter().find(|b| same(b, h)),
            ) {
                (Some(w), Some(b)) if w != b => w.clone(),
                _ => h.clone(),
            }
        })
        .collect()
}

pub(super) fn merge_denied(want: &[String], base: &[String], have: &[String]) -> Vec<String> {
    have.iter()
        .filter(|h| !base.contains(h) || want.contains(h))
        .cloned()
        .collect()
}

/// What the Shortcuts list's row `i` is: the desktop binds, then each
/// program shortcut, then each denied program.
pub fn row(s: &Settings, i: usize) -> Option<Row> {
    let (b, p) = (s.shortcuts.len(), s.programs.len());
    if i < b {
        Some(Row::Bind(i))
    } else if i < b + p {
        Some(Row::Program(i - b))
    } else if i < b + p + s.denied.len() {
        Some(Row::Denied(i - b - p))
    } else {
        None
    }
}

/// Delete on a row: a default becomes "none", a bind standing for a default leaves the default's
/// chord on "none" (the file cannot tell a moved default from a bind added after a removed one),
/// another row overriding a default gives it back; each goes instead when another row holds the
/// default's chord, as does any other bind. A program forgets every shortcut of that program, or
/// its refusal, so it asks again.
pub fn forget(s: &mut Settings, r: Row) {
    use repriseconf::keybind::{NONE, same};
    match r {
        Row::Bind(i) => {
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
        Row::Program(i) => {
            let app = s.programs[i].app.clone();
            s.programs.retain(|p| p.app != app);
        }
        Row::Denied(i) => {
            s.denied.remove(i);
        }
    }
}
