//! `[[global_shortcuts]]` and `[portal] shortcuts_denied` in config.toml, as the
//! GlobalShortcuts portal reads and writes them. An app with entries is allowed; a denied
//! one is never asked again until taken off the list. `[portal] shortcuts_sandboxed` lists the
//! app ids whose entries a sandboxed app wrote last: a Flatpak shares its app id with a host
//! program of the same desktop id, and only its own Allow covers it. Keys are keybind text
//! ("Ctrl+Alt+space"), "" when unassigned. The compositor takes the same entries' chords
//! (`globalshortcuts`).

use reprisekit::controls::hotkey::Chord;
use reprisekit::tr;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, Value, value};

const LIST: &str = "global_shortcuts";
const DENIED: repriseconf::Key = repriseconf::key("portal", "shortcuts_denied");
const SANDBOXED: repriseconf::Key = repriseconf::key("portal", "shortcuts_sandboxed");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub description: String,
    pub keys: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub id: String,
    pub description: String,
    pub trigger: String,
}

fn str_of<'a>(t: &'a Table, k: &str) -> &'a str {
    t.get(k).and_then(Item::as_str).unwrap_or("")
}

fn tables(doc: &DocumentMut) -> impl Iterator<Item = &Table> {
    doc.get(LIST)
        .and_then(Item::as_array_of_tables)
        .into_iter()
        .flat_map(ArrayOfTables::iter)
}

pub fn entries(doc: &DocumentMut, app: &str) -> Vec<Entry> {
    tables(doc)
        .filter(|t| str_of(t, "app") == app)
        .map(|t| Entry {
            id: str_of(t, "id").into(),
            description: str_of(t, "description").into(),
            keys: keys_given(str_of(t, "keys")).into(),
        })
        .collect()
}

/// The stored `keys` as the compositor takes them: none for a key that types text.
fn keys_given(keys: &str) -> &str {
    if repriseconf::keybind::types_text(keys) {
        ""
    } else {
        keys
    }
}

fn denied_list(doc: &DocumentMut) -> Vec<String> {
    list(doc, &DENIED)
}

fn list(doc: &DocumentMut, key: &repriseconf::Key) -> Vec<String> {
    repriseconf::get(doc, key)
        .and_then(Item::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

pub fn is_denied(doc: &DocumentMut, app: &str) -> bool {
    denied_list(doc).iter().any(|a| a == app)
}

fn set_denied(doc: &mut DocumentMut, list: &[String]) {
    set_list(doc, &DENIED, list);
}

fn set_list(doc: &mut DocumentMut, key: &repriseconf::Key, list: &[String]) {
    if list.is_empty() {
        repriseconf::remove(doc, key);
    } else {
        let arr: Array = list.iter().map(String::as_str).collect();
        // A file holding only comments keeps them as trailing text, which
        // a new table would be written above; carry them along as its prefix.
        let lead = doc
            .as_table()
            .is_empty()
            .then(|| doc.trailing().as_str().unwrap_or("").to_string());
        // [portal] is a plain table this module owns; set() only fails on a non-table.
        let _ = repriseconf::set(doc, key, Value::Array(arr));
        if let Some(lead) = lead.filter(|l| !l.is_empty())
            && let Some(t) = doc.get_mut("portal").and_then(Item::as_table_mut)
        {
            t.decor_mut().set_prefix(lead);
            doc.set_trailing("");
        }
    }
}

/// Whether a sandboxed app wrote `app`'s entries last ([`set_sandboxed`]).
pub fn bound_sandboxed(doc: &DocumentMut, app: &str) -> bool {
    list(doc, &SANDBOXED).iter().any(|a| a == app)
}

/// Note whether the app writing `app`'s entries is `sandboxed`.
pub fn set_sandboxed(doc: &mut DocumentMut, app: &str, sandboxed: bool) {
    let mut l = list(doc, &SANDBOXED);
    if sandboxed == l.iter().any(|a| a == app) {
        return;
    }
    l.retain(|a| a != app);
    if sandboxed {
        l.push(app.into());
    }
    set_list(doc, &SANDBOXED, &l);
}

pub fn deny(doc: &mut DocumentMut, app: &str) {
    let mut list = denied_list(doc);
    if !list.iter().any(|a| a == app) {
        list.push(app.into());
        set_denied(doc, &list);
    }
}

/// `trigger` (the shortcuts spec's `CTRL+ALT+space`) as keybind text, or
/// None when it names Num Lock, an unknown key, only modifiers, or a key
/// that types or edits text without Ctrl, Alt or Super (`types_text`).
pub fn trigger_keys(trigger: &str) -> Option<String> {
    let parts: Vec<&str> = trigger.split('+').map(str::trim).collect();
    let (key, mods) = parts.split_last()?;
    let mut out = Vec::new();
    for m in mods {
        out.push(match m.to_ascii_uppercase().as_str() {
            "CTRL" => "Ctrl",
            "ALT" => "Alt",
            "SHIFT" => "Shift",
            "LOGO" => "Super",
            _ => return None,
        });
    }
    out.push(key);
    let keys = out.join("+");
    (repriseconf::keybind::check(&keys).is_ok()
        && !repriseconf::keybind::modifier_only(&keys)
        && !repriseconf::keybind::types_text(&keys))
    .then_some(keys)
}

/// Whether `keys` is free for a program: not the desktop's (reserved, or a
/// bind of `[[keybinds]]` layered over the defaults) and not another
/// entry's. Chords compare by keysym, as the compositor takes them.
fn free(doc: &DocumentMut, keys: &str) -> bool {
    if repriseconf::keybind::reserved(keys) {
        return false;
    }
    let file_binds: Vec<(String, String)> = (doc.get("keybinds"))
        .and_then(Item::as_array_of_tables)
        .map(|a| {
            a.iter()
                .map(|t| {
                    (
                        str_of(t, "keys").to_string(),
                        str_of(t, "action").to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let binds = repriseconf::keybind::layered(
        file_binds,
        |(k, a)| (k, a),
        |k, a| (k.to_string(), a.to_string()),
    );
    let same = |b: &str| repriseconf::keybind::same(b, keys);
    !binds.iter().any(|(b, _)| same(b)) && !tables(doc).any(|t| same(str_of(t, "keys")))
}

/// The most shortcuts an app keeps; a bind past it adds no new ids.
const MAX_PER_APP: usize = 64;
/// The longest id or description, in bytes.
const MAX_TEXT: usize = 256;

pub(crate) fn id_fits(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_TEXT && !id.chars().any(char::is_control)
}

/// `description` without control characters, cut to `MAX_TEXT` bytes.
fn clean(description: &str) -> String {
    let mut out = String::new();
    for c in description.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > MAX_TEXT {
            break;
        }
        out.push(c);
    }
    out
}

fn assign(doc: &DocumentMut, trigger: &str) -> String {
    trigger_keys(trigger)
        .filter(|k| free(doc, k))
        .unwrap_or_default()
}

/// "description: keys" for each id of `wanted` that `bind` would add for `app`, with the key
/// it would get; the permit prompt lists these: first the keys of a menu command most programs
/// have, then others they use themselves, then the rest. Ids the app already has are left out,
/// unless `all`, which lists every entry the app would have after the bind.
pub fn preview(doc: &DocumentMut, app: &str, wanted: &[Wanted], all: bool) -> Vec<String> {
    let had = entries(doc, app);
    let mut d = doc.clone();
    let mut seen = Vec::new();
    let bound = bind(&mut d, app, wanted);
    let mut listed = if all { entries(&d, app) } else { bound };
    listed.sort_by_key(
        |e| match Chord::parse(&e.keys).and_then(|c| programs_use(&c)) {
            Some("other") => 1,
            Some(_) => 0,
            None => 2,
        },
    );
    listed
        .into_iter()
        .filter(|e| all || !had.iter().any(|h| h.id == e.id))
        .filter(|e| {
            let new = !seen.contains(&e.id);
            if new {
                seen.push(e.id.clone());
            }
            new
        })
        .map(|e| {
            let what = if e.description.is_empty() {
                e.id
            } else {
                e.description
            };
            let Some(chord) = Chord::parse(&e.keys) else {
                return tr!("shortcut-line-no-key", what = what);
            };
            let keys = chord.shown();
            match programs_use(&chord) {
                Some(command) => tr!(
                    "shortcut-line-used",
                    command = command,
                    keys = keys,
                    what = what
                ),
                None => tr!("shortcut-line", keys = keys, what = what),
            }
        })
        .collect()
}

/// What most programs do on `chord`, as `shortcut-line-used` names it; None for keys they leave
/// alone.
fn programs_use(chord: &Chord) -> Option<&'static str> {
    let m = chord.mods;
    if m.logo || m.ctrl && m.alt {
        return None;
    }
    let key = chord.key.to_ascii_lowercase();
    let command = match key.as_str() {
        "a" => "select-all",
        "c" => "copy",
        "f" => "find",
        "n" => "new",
        "o" => "open",
        "p" => "print",
        "s" => "save",
        "v" => "paste",
        "w" => "close",
        "x" => "cut",
        "y" => "redo",
        "z" => "undo",
        _ => "other",
    };
    let edits = (m.ctrl || m.alt) && repriseconf::keybind::types_text(&chord.key);
    let f_key = (key.strip_prefix('f').and_then(|n| n.parse().ok()))
        .is_some_and(|n: u8| (1..=12).contains(&n));
    match m.ctrl && !m.shift && command != "other" {
        true => Some(command),
        false => (edits || f_key).then_some("other"),
    }
}

/// Allow `app` and give it `wanted`: a new id gets its trigger when free,
/// else no key; an existing one keeps its keys and takes a new
/// description. Ids not in `wanted` stay. An empty, long or control-character
/// id, or one past `MAX_PER_APP`, is not added. Returns `wanted`'s entries
/// in its order.
pub fn bind(doc: &mut DocumentMut, app: &str, wanted: &[Wanted]) -> Vec<Entry> {
    if is_denied(doc, app) {
        let list: Vec<String> = denied_list(doc).into_iter().filter(|a| a != app).collect();
        set_denied(doc, &list);
    }
    let mut kept = entries(doc, app).len();
    for w in wanted {
        let description = clean(&w.description);
        let found = doc
            .get_mut(LIST)
            .and_then(Item::as_array_of_tables_mut)
            .and_then(|a| {
                a.iter_mut()
                    .find(|t| str_of(t, "app") == app && str_of(t, "id") == w.id)
            });
        match found {
            Some(t) => {
                if !description.is_empty() && str_of(t, "description") != description {
                    t["description"] = value(&description);
                }
            }
            None if !id_fits(&w.id) || kept >= MAX_PER_APP => {
                log::warn!("GlobalShortcuts: not adding {:?} for {app:?}", w.id);
            }
            None => {
                kept += 1;
                let keys = assign(doc, &w.trigger);
                let mut t = Table::new();
                t["app"] = value(app);
                t["id"] = value(&w.id);
                t["description"] = value(&description);
                t["keys"] = value(keys);
                match doc.get_mut(LIST).and_then(Item::as_array_of_tables_mut) {
                    Some(a) => a.push(t),
                    None => {
                        let mut a = ArrayOfTables::new();
                        a.push(t);
                        doc[LIST] = Item::ArrayOfTables(a);
                    }
                }
            }
        }
    }
    let all = entries(doc, app);
    wanted
        .iter()
        .filter_map(|w| all.iter().find(|e| e.id == w.id).cloned())
        .collect()
}

pub fn read() -> DocumentMut {
    std::fs::read_to_string(repriseconf::config_path())
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or_default()
}

/// Apply `f` to the config under the shared edit lock and write it back
/// if it changed (`repriseconf::edit` skips an unchanged write). Err when
/// the file cannot be read, parsed or written; the file is then left as
/// it was.
pub fn update<T>(f: impl FnOnce(&mut DocumentMut) -> T) -> Result<T, String> {
    let mut out = None;
    repriseconf::edit(&repriseconf::config_path(), |text| {
        let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
        out = Some(f(&mut doc));
        Ok::<_, String>(doc.to_string())
    })
    .map_err(|e| e.to_string())??;
    out.ok_or_else(|| "config edit did not run".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> DocumentMut {
        s.parse().unwrap()
    }
    fn w(id: &str, trigger: &str) -> Wanted {
        Wanted {
            id: id.into(),
            description: format!("{id} desc"),
            trigger: trigger.into(),
        }
    }

    #[test]
    fn triggers_become_keybind_text() {
        assert_eq!(
            trigger_keys("CTRL+ALT+space").as_deref(),
            Some("Ctrl+Alt+space")
        );
        assert_eq!(trigger_keys("Pause").as_deref(), Some("Pause"));
        assert_eq!(
            trigger_keys("LOGO+SHIFT+k").as_deref(),
            Some("Super+Shift+k")
        );
        assert_eq!(
            trigger_keys("NUM+k"),
            None,
            "Num Lock is not a modifier binds use"
        );
        assert_eq!(trigger_keys("CTRL+Nope"), None);
        assert_eq!(trigger_keys("CTRL+Shift_L"), None, "modifier-only");
        assert_eq!(trigger_keys(""), None);
    }

    #[test]
    fn a_trigger_that_types_text_is_no_trigger() {
        for t in ["a", "Return", "space", "SHIFT+a", "Tab", "Left"] {
            assert_eq!(trigger_keys(t), None, "{t} is refused");
        }
        assert_eq!(trigger_keys("CTRL+a").as_deref(), Some("Ctrl+a"));
        assert_eq!(trigger_keys("F13").as_deref(), Some("F13"));
    }

    #[test]
    fn a_bind_adds_no_bad_ids_and_no_more_than_the_cap() {
        let mut d = doc("");
        let long = "x".repeat(MAX_TEXT + 1);
        let got = bind(&mut d, "t", &[w("", ""), w(&long, ""), w("a\nb", "")]);
        assert!(got.is_empty(), "{got:?}");
        let many: Vec<Wanted> = (0..MAX_PER_APP + 5)
            .map(|i| w(&i.to_string(), ""))
            .collect();
        assert_eq!(bind(&mut d, "t", &many).len(), MAX_PER_APP);
        assert_eq!(bind(&mut d, "t", &[w("late", "")]).len(), 0);
        assert_eq!(
            bind(&mut d, "t", &[w("0", "")]).len(),
            1,
            "a kept id still binds"
        );
    }

    #[test]
    fn a_description_loses_control_characters_and_is_cut() {
        let mut d = doc("");
        let mut x = w("x", "");
        x.description = format!("a\u{1b}[2Jb{}", "\u{e9}".repeat(MAX_TEXT));
        let got = bind(&mut d, "t", &[x]);
        assert!(got[0].description.starts_with("a[2Jb\u{e9}"));
        assert!(got[0].description.len() <= MAX_TEXT);
        assert!(!got[0].description.chars().any(char::is_control));
    }

    #[test]
    fn a_stored_typing_key_is_listed_as_no_key() {
        let mut d = doc("[[global_shortcuts]]\napp = \"t\"\nid = \"send\"\nkeys = \"Return\"\n");
        assert_eq!(entries(&d, "t")[0].keys, "");
        assert_eq!(bind(&mut d, "t", &[w("send", "Return")])[0].keys, "");
    }

    #[test]
    fn an_allowed_app_s_new_id_gets_no_typing_key() {
        let mut d = doc("");
        bind(&mut d, "t", &[w("talk", "Pause")]);
        let got = bind(&mut d, "t", &[w("send", "Return")]);
        assert_eq!(got[0].keys, "", "Return is not given");
        assert_eq!(entries(&d, "t").len(), 2);
    }

    #[test]
    fn a_first_bind_assigns_free_triggers_and_lifts_a_denial() {
        let mut d = doc("[portal]\nshortcuts_denied = [\"t\", \"o\"]\n");
        let got = bind(&mut d, "t", &[w("talk", "Pause"), w("mute", "")]);
        assert_eq!(
            got,
            [
                Entry {
                    id: "talk".into(),
                    description: "talk desc".into(),
                    keys: "Pause".into()
                },
                Entry {
                    id: "mute".into(),
                    description: "mute desc".into(),
                    keys: "".into()
                },
            ]
        );
        assert!(!is_denied(&d, "t"));
        assert!(is_denied(&d, "o"));
        assert_eq!(entries(&d, "t"), got);
    }

    #[test]
    fn a_taken_trigger_is_left_unassigned() {
        let mut d = doc("");
        bind(&mut d, "a", &[w("x", "F9")]);
        let got = bind(&mut d, "b", &[w("y", "F9"), w("z", "ALT+Tab")]);
        assert_eq!(got[0].keys, "", "F9 is a's");
        assert_eq!(got[1].keys, "", "Alt+Tab is a default bind");
        let mut d = doc("[[keybinds]]\nkeys = \"Alt+Tab\"\naction = \"none\"\n\n\
             [[keybinds]]\nkeys = \"Super+F9\"\naction = \"terminal\"\n");
        assert_eq!(
            bind(&mut d, "c", &[w("t", "ALT+Tab")])[0].keys,
            "Alt+Tab",
            "none frees a default chord"
        );
        assert_eq!(bind(&mut d, "c", &[w("u", "LOGO+F9")])[0].keys, "");
        assert_eq!(
            bind(&mut d, "c", &[w("v", "LOGO+t")])[0].keys,
            "",
            "the other defaults stay"
        );
    }

    #[test]
    fn a_trigger_naming_a_taken_keysym_another_way_is_left_unassigned() {
        let mut d = doc("[[keybinds]]\nkeys = \"Ctrl+Shift+Prior\"\naction = \"terminal\"\n");
        assert_eq!(
            bind(&mut d, "a", &[w("x", "CTRL+SHIFT+Page_Up")])[0].keys,
            "",
            "Page_Up is Prior"
        );
        bind(&mut d, "a", &[w("y", "CTRL+Next")]);
        assert_eq!(bind(&mut d, "b", &[w("z", "CTRL+Page_Down")])[0].keys, "");
        assert_eq!(
            bind(&mut d, "b", &[w("v", "CTRL+ALT+F2")])[0].keys,
            "",
            "Ctrl+Alt+F2 switches the VT"
        );
    }

    #[test]
    fn a_reserved_trigger_is_left_unassigned() {
        let mut d = doc("");
        let got = bind(
            &mut d,
            "a",
            &[w("x", "LOGO+SHIFT+Escape"), w("y", "XF86AudioPlay")],
        );
        assert!(got.iter().all(|e| e.keys.is_empty()), "{got:?}");
    }

    #[test]
    fn a_later_bind_keeps_keys_and_takes_new_descriptions() {
        let mut d = doc(
            "[[global_shortcuts]]\napp = \"t\"\nid = \"talk\"\ndescription = \"old\"\nkeys = \"F8\"\n",
        );
        let got = bind(&mut d, "t", &[w("talk", "Pause")]);
        assert_eq!(
            got,
            [Entry {
                id: "talk".into(),
                description: "talk desc".into(),
                keys: "F8".into()
            }]
        );
    }

    #[test]
    fn ids_a_session_did_not_send_stay_in_the_file() {
        let mut d = doc("");
        bind(&mut d, "t", &[w("a", "F5"), w("b", "F6")]);
        assert_eq!(bind(&mut d, "t", &[w("a", "F5")]).len(), 1);
        assert_eq!(entries(&d, "t").len(), 2);
    }

    #[test]
    fn a_bind_leaves_a_denied_list_without_the_app_untouched() {
        let denied = "[portal]\nshortcuts_denied = [\n  \"a\", # spammy\n  \"b\",\n]\n";
        let mut d = doc(denied);
        bind(&mut d, "t", &[w("x", "F5")]);
        assert!(d.to_string().starts_with(denied), "{d}");
    }

    /// A bind that asks for what the app already has leaves the text as
    /// it was, so `update` writes nothing.
    #[test]
    fn a_repeated_bind_leaves_the_text_unchanged() {
        let text = "# mine\n[[global_shortcuts]] # talk\napp = \"t\"\nid = \"talk\"\ndescription = \"talk desc\"\nkeys = \"F8\"\n";
        let mut d = doc(text);
        bind(&mut d, "t", &[w("talk", "Pause")]);
        assert_eq!(d.to_string(), text);
    }

    #[test]
    fn deny_records_the_app_once() {
        let mut d = doc("# mine\n");
        deny(&mut d, "n");
        deny(&mut d, "n");
        assert!(is_denied(&d, "n"));
        assert!(d.to_string().starts_with("# mine\n"), "{d}");
        assert_eq!(d.to_string().matches("\"n\"").count(), 1);
    }

    #[test]
    fn the_prompt_lists_what_bind_would_give() {
        let d = doc("");
        assert_eq!(
            preview(
                &d,
                "t",
                &[w("talk", "Pause"), w("x", "ALT+Tab"), w("talk", "F5")],
                false
            ),
            ["Pause: talk desc", "x desc (no key)"]
        );
    }

    #[test]
    fn the_prompt_says_which_keys_programs_use_themselves() {
        for (trigger, line) in [
            ("CTRL+p", "Ctrl+P (instead of Print): a desc"),
            ("CTRL+a", "Ctrl+A (instead of Select All): a desc"),
            ("CTRL+SHIFT+p", "Ctrl+Shift+P (programs use it too): a desc"),
            ("ALT+f", "Alt+F (programs use it too): a desc"),
            ("F5", "F5 (programs use it too): a desc"),
            ("CTRL+Left", "Ctrl+Left (programs use it too): a desc"),
            ("ALT+Left", "Alt+Left (programs use it too): a desc"),
            (
                "CTRL+SHIFT+End",
                "Ctrl+Shift+End (programs use it too): a desc",
            ),
            (
                "CTRL+BackSpace",
                "Ctrl+Backspace (programs use it too): a desc",
            ),
            ("CTRL+Tab", "Ctrl+Tab (programs use it too): a desc"),
            ("CTRL+plus", "Ctrl++ (programs use it too): a desc"),
            ("CTRL+Print", "Ctrl+Print: a desc"),
            ("CTRL+ALT+p", "Ctrl+Alt+P: a desc"),
            ("LOGO+F9", "Super+F9: a desc"),
            ("F13", "F13: a desc"),
        ] {
            assert_eq!(preview(&doc(""), "t", &[w("a", trigger)], false), [line]);
        }
    }

    #[test]
    fn the_prompt_lists_the_keys_programs_use_first() {
        let keys = ["F13", "F14", "F1", "F2", "F3", "F4", "F5", "F6", "CTRL+c"];
        let wanted = keys.map(|k| w(k, k));
        let lines = preview(&doc(""), "t", &wanted, false);
        assert_eq!(lines[0], "Ctrl+C (instead of Copy): CTRL+c desc");
        assert_eq!(lines[1], "F1 (programs use it too): F1 desc");
        assert_eq!(lines[6], "F6 (programs use it too): F6 desc");
        assert_eq!(lines[7..], ["F13: F13 desc", "F14: F14 desc"]);
    }

    #[test]
    fn the_prompt_lists_only_ids_the_app_does_not_have() {
        let mut d = doc("");
        bind(&mut d, "t", &[w("talk", "Pause")]);
        assert_eq!(
            preview(&d, "t", &[w("talk", "Pause"), w("mute", "CTRL+m")], false),
            ["Ctrl+M (programs use it too): mute desc"]
        );
        assert_eq!(
            preview(&d, "t", &[w("talk", "F5"), w("mute", "CTRL+m")], true),
            [
                "Ctrl+M (programs use it too): mute desc",
                "Pause: talk desc"
            ],
            "all of them, keys as they stand"
        );
        bind(&mut d, "t", &[w("record", "CTRL+r")]);
        assert_eq!(
            preview(&d, "t", &[w("mute", "CTRL+m")], true),
            [
                "Ctrl+R (programs use it too): record desc",
                "Ctrl+M (programs use it too): mute desc",
                "Pause: talk desc"
            ],
            "the entries the bind did not name are listed too"
        );
        assert!(preview(&d, "t", &[w("talk", "F5"), w("", "")], false).is_empty());
        let full: Vec<Wanted> = (1..MAX_PER_APP).map(|i| w(&i.to_string(), "")).collect();
        bind(&mut d, "t", &full);
        assert!(
            preview(&d, "t", &[w("late", "F6")], false).is_empty(),
            "an id past the cap is not offered"
        );
    }

    #[test]
    fn the_sandboxed_list_follows_the_last_writer_of_an_app_s_entries() {
        let mut d = doc("");
        assert!(!bound_sandboxed(&d, "t"));
        set_sandboxed(&mut d, "t", true);
        set_sandboxed(&mut d, "u", true);
        assert!(bound_sandboxed(&d, "t"));
        set_sandboxed(&mut d, "t", false);
        assert!(!bound_sandboxed(&d, "t"));
        assert!(bound_sandboxed(&d, "u"));
        set_sandboxed(&mut d, "u", false);
        assert!(!d.to_string().contains("shortcuts_sandboxed"), "{d}");
    }
}
