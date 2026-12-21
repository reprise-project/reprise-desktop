//! What the compositor writes back into `config.toml`: switches the desktop
//! flips (StickyKeys), the system icons after one is removed, the tray icons
//! turned off, the taskbar's edge and width after a drag, Always Open Here's window rules, and the Start menu's
//! rows edited in place, as Settings writes them. The rest of the file stays
//! byte-identical (`toml_edit` via `repriseconf`). The config watch reloads
//! the write; for a setting already live it finds nothing to apply.

use reprisekit::trayart::SystemIcon;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Value, value};

/// `text` with `[table] key = v`, the rest untouched. Err when `text` is not TOML or `table` is not a table.
pub fn set_value(text: &str, key: repriseconf::Key, v: Value) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    repriseconf::set(&mut doc, &key, v).map_err(|e| e.to_string())?;
    Ok(doc.to_string())
}

#[cfg(test)]
pub fn set_flag(text: &str, key: repriseconf::Key, on: bool) -> Result<String, String> {
    set_value(text, key, Value::from(on))
}

type Save = Box<dyn FnOnce() + Send>;

/// The one thread that writes saves, in queue order. None when it could not be spawned.
static WRITER: OnceLock<Option<Sender<Save>>> = OnceLock::new();

/// Queue `set_value` on `path` for the writer thread, under `repriseconf::edit`'s lock
/// (an absent file is an empty one). The lock and the fsync block, so not on the event loop.
/// Failures are logged; the live config already has the setting.
pub fn save_value(path: &Path, key: repriseconf::Key, v: Value) {
    let path = path.to_path_buf();
    queue(Box::new(move || {
        let shown = v.to_string();
        let saved = repriseconf::edit(&path, |text| set_value(text, key, v))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        let name = format!("{}.{}", key.table, key.name);
        match saved {
            Ok(_) => log::info!("config {}: saved {name} = {shown}", path.display()),
            Err(e) => log::error!("config {}: {e}; {name} not saved", path.display()),
        }
    }));
}

pub fn save_flag(path: &Path, key: repriseconf::Key, on: bool) {
    save_value(path, key, Value::from(on));
}

/// `text` with each key set to its value, or taken out for None. Err as [`set_value`].
pub fn set_values(
    text: &str,
    edits: &[(repriseconf::Key, Option<Value>)],
) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    for (key, v) in edits {
        match v {
            Some(v) => repriseconf::set(&mut doc, key, v.clone()).map_err(|e| e.to_string())?,
            None => repriseconf::remove(&mut doc, key),
        }
    }
    Ok(doc.to_string())
}

/// [`set_values`] on `path` in one write, queued as [`save_value`] queues, so the config watch
/// reads every key changed together.
pub fn save_values(path: &Path, edits: Vec<(repriseconf::Key, Option<Value>)>) {
    let path = path.to_path_buf();
    queue(Box::new(move || {
        let saved = repriseconf::edit(&path, |text| set_values(text, &edits))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        let names: Vec<String> = (edits.iter())
            .map(|(k, v)| match v {
                Some(v) => format!("{}.{} = {v}", k.table, k.name),
                None => format!("{}.{} removed", k.table, k.name),
            })
            .collect();
        match saved {
            Ok(_) => log::info!("config {}: saved {}", path.display(), names.join(", ")),
            Err(e) => log::error!(
                "config {}: {e}; {} not saved",
                path.display(),
                names.join(", ")
            ),
        }
    }));
}

/// `text` with `[taskbar] icons_off` naming `off`, then the names of the old array this build
/// does not know, so a later build's choices survive an OK here. Err when `text` is not TOML.
pub fn set_icons_off(text: &str, off: &[SystemIcon]) -> Result<String, String> {
    let doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let old = (doc.get("taskbar").and_then(|t| t.get("icons_off"))).and_then(Item::as_array);
    let mut unknown: Vec<&str> = Vec::new();
    for name in (old.into_iter().flatten()).filter_map(Value::as_str) {
        if SystemIcon::from_name(name).is_none() && !unknown.contains(&name) {
            unknown.push(name);
        }
    }
    let names: Array = off.iter().map(|i| i.name()).chain(unknown).collect();
    set_value(
        text,
        repriseconf::key("taskbar", "icons_off"),
        Value::Array(names),
    )
}

/// [`set_icons_off`] on `path`, queued as [`save_value`] queues.
pub fn save_icons_off(path: &Path, off: Vec<SystemIcon>) {
    let path = path.to_path_buf();
    queue(Box::new(move || {
        let saved = repriseconf::edit(&path, |text| set_icons_off(text, &off))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        match saved {
            Ok(_) => log::info!(
                "config {}: saved taskbar.icons_off = {off:?}",
                path.display()
            ),
            Err(e) => log::error!(
                "config {}: {e}; taskbar.icons_off not saved",
                path.display()
            ),
        }
    }));
}

/// `text` with the top-level `system_icons` set to `icons`, placed before the first table. Err when `text` is not TOML.
pub fn set_system_icons(text: &str, icons: &[String]) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    let mut new = value(icons.iter().map(String::as_str).collect::<Array>());
    // Keep the old value's spacing and trailing comment.
    if let (Some(old), Some(v)) = (
        doc.get("system_icons").and_then(|i| i.as_value()),
        new.as_value_mut(),
    ) {
        *v.decor_mut() = old.decor().clone();
    }
    doc["system_icons"] = new;
    Ok(doc.to_string())
}

pub fn save_system_icons(path: &Path, icons: Vec<String>) {
    let path = path.to_path_buf();
    queue(Box::new(move || {
        let saved = repriseconf::edit(&path, |text| set_system_icons(text, &icons))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        match saved {
            Ok(_) => log::info!("config {}: saved system_icons", path.display()),
            Err(e) => log::error!("config {}: {e}; system_icons not saved", path.display()),
        }
    }));
}

/// Queue `edit` to the Start menu in `path` ([`repriseconf::startmenu::edit_text`]).
pub fn save_start_edit(path: &Path, edit: repriseconf::startmenu::RowEdit) {
    let path = path.to_path_buf();
    queue(Box::new(move || {
        let saved = repriseconf::edit(&path, |text| repriseconf::startmenu::edit_text(text, &edit))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        match saved {
            Ok(_) => log::info!("config {}: saved the Start menu: {edit:?}", path.display()),
            Err(e) => log::warn!("config {}: {e}; {edit:?} not saved", path.display()),
        }
    }));
}

/// `text` with `[recycle_bin]` set to `policy` when it has no such table yet.
pub fn set_recycle_bin(text: &str, policy: &reprisefs::bincap::Policy) -> Result<String, String> {
    let has = text
        .parse::<DocumentMut>()
        .is_ok_and(|d| d.contains_key("recycle_bin"));
    match has {
        true => Ok(text.to_string()),
        false => policy.write(text),
    }
}

/// Queue `set_recycle_bin` on `path`: an older session's setting moves out of the state file.
pub fn save_recycle_bin(path: &Path, policy: reprisefs::bincap::Policy) {
    let path = path.to_path_buf();
    queue(Box::new(move || {
        let saved = repriseconf::edit(&path, |text| set_recycle_bin(text, &policy))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        match saved {
            Ok(_) => log::info!("config {}: saved recycle_bin", path.display()),
            Err(e) => log::error!("config {}: {e}; recycle_bin not saved", path.display()),
        }
    }));
}

/// `text` with Always Open Here's rule for `app_id` dropped and `rule` appended as the last
/// `[[window_rules]]`; hand-written rules stay. Err when `text` is not TOML or `window_rules` is
/// not an array of tables.
pub fn set_open_here(
    text: &str,
    app_id: &str,
    rule: Option<&crate::windowrules::WindowRule>,
) -> Result<String, String> {
    let mut doc: DocumentMut = text.parse().map_err(|e| format!("{e}"))?;
    if !doc.contains_key("window_rules") {
        if rule.is_none() {
            return Ok(text.to_string());
        }
        doc.insert("window_rules", Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let rules = (doc["window_rules"].as_array_of_tables_mut())
        .ok_or("window_rules is not an array of tables")?;
    rules.retain(|t| {
        !(t.get("from_menu").and_then(Item::as_bool) == Some(true)
            && t.get("app_id").and_then(Item::as_str) == Some(app_id))
    });
    if let Some(r) = rule {
        rules.push(r.to_table());
    }
    if rules.is_empty() {
        doc.remove("window_rules");
    }
    Ok(doc.to_string())
}

/// Queue `set_open_here` on `path`: Always Open Here ticked (`Some`) or unticked.
pub fn save_open_here(path: &Path, app_id: String, rule: Option<crate::windowrules::WindowRule>) {
    let path = path.to_path_buf();
    queue(Box::new(move || {
        let saved = repriseconf::edit(&path, |text| set_open_here(text, &app_id, rule.as_ref()))
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        match saved {
            Ok(_) => log::info!(
                "config {}: saved the window rule of {app_id:?}",
                path.display()
            ),
            Err(e) => log::error!(
                "config {}: {e}; the window rule of {app_id:?} not saved",
                path.display()
            ),
        }
    }));
}

/// Waits until every save queued before the call is written.
#[cfg(test)]
pub fn flush() {
    let (tx, rx) = channel();
    queue(Box::new(move || {
        let _ = tx.send(());
    }));
    let _ = rx.recv();
}

fn queue(save: Save) {
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = channel::<Save>();
        let spawned = std::thread::Builder::new()
            .name("configwrite".into())
            .spawn(move || {
                for save in rx {
                    save();
                }
            });
        match spawned {
            Ok(_) => Some(tx),
            Err(e) => {
                log::warn!("configwrite: cannot spawn a thread ({e}); saves run on the loop");
                None
            }
        }
    });
    match writer {
        // The send fails only once the writer has died; then the loop writes.
        Some(tx) => {
            if let Err(e) = tx.send(save) {
                (e.0)();
            }
        }
        None => save(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn a_drag_writes_position_and_side_width_as_the_live_config_has_them() {
        let text = "# mine\n[taskbar]\nbuttons = \"never\"\n";
        let position = repriseconf::key("taskbar", "position");
        let side_width = repriseconf::key("taskbar", "side_width");
        let out = set_value(text, position, Value::from("left")).unwrap();
        let out = set_value(&out, side_width, Value::from(150i64)).unwrap();
        assert!(out.starts_with(text), "{out}");
        assert_eq!(out.matches("position").count(), 1, "{out}");
        let mut live = Config::parse(text).unwrap();
        live.taskbar.position = reprisekit::taskbar::Edge::Left;
        live.taskbar.side_width = 150;
        // The reload the write brings finds what the drag applied.
        let parsed = Config::parse(&out).unwrap();
        assert_eq!(parsed, live);
        assert_eq!(
            crate::configwatch::diff(&live, &parsed),
            crate::configwatch::Changes::default()
        );
        let again = set_value(&out, position, Value::from("top")).unwrap();
        assert_eq!(again.matches("position").count(), 1, "{again}");
        assert_eq!(
            Config::parse(&again).unwrap().taskbar.position,
            reprisekit::taskbar::Edge::Top
        );
    }

    /// An older session's setting moves into `[recycle_bin]` only while the table is absent.
    #[test]
    fn the_recycle_bin_table_is_written_once_and_parses() {
        use reprisefs::bincap::Policy;
        let text = "# mine\nterminal = \"foot\"\n";
        let mut p = Policy::default();
        p.global.max_percent = 1;
        let out = set_recycle_bin(text, &p).unwrap();
        assert!(out.starts_with(text), "{out}");
        assert_eq!(Policy::parse(&out), p);
        Config::parse(&out).unwrap();
        let other = Policy {
            confirm: false,
            ..Policy::default()
        };
        assert_eq!(set_recycle_bin(&out, &other).unwrap(), out);
    }

    #[test]
    fn icons_off_keeps_the_names_this_build_does_not_know_after_the_picked_ones() {
        let text = "# mine\n[taskbar]\n\
                    icons_off = [\"clock\", \"futurething\", \"volume\", \"futurething\"]\n";
        let out = set_icons_off(text, &[SystemIcon::Network]).unwrap();
        assert!(out.starts_with("# mine\n[taskbar]\n"), "{out}");
        assert!(
            out.contains("icons_off = [\"network\", \"futurething\"]"),
            "{out}"
        );
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.taskbar.icons_off, [SystemIcon::Network]);
        let fresh = set_icons_off("", &[SystemIcon::Clock]).unwrap();
        assert_eq!(fresh, "[taskbar]\nicons_off = [\"clock\"]\n");
    }

    #[test]
    fn a_flag_is_set_in_its_table_and_the_rest_is_kept() {
        let key = repriseconf::key("accessibility", "sticky_keys");
        let text = "# mine\nterminal = \"foot\"\n";
        let out = set_flag(text, key, true).unwrap();
        assert!(out.starts_with(text), "{out}");
        let c = Config::parse(&out).unwrap();
        assert!(c.accessibility.sticky_keys);
        let out = set_flag(&out, key, false).unwrap();
        assert!(!Config::parse(&out).unwrap().accessibility.sticky_keys);
        assert_eq!(out.matches("sticky_keys").count(), 1, "{out}");
        assert!(set_flag("accessibility = 1\n", key, true).is_err());
    }

    #[test]
    fn saves_return_while_another_editor_holds_the_lock_and_land_in_order() {
        use std::os::fd::AsRawFd;
        use std::time::{Duration, Instant};
        let dir = std::env::temp_dir().join(format!("reprise-configwrite-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, "[idle]\nlock_after = 0\n").unwrap();
        let lock = std::fs::File::create(dir.join(".config.toml.lock")).unwrap();
        // SAFETY: a valid fd from the open file above.
        assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);

        let key = repriseconf::key("accessibility", "sticky_keys");
        let (tx, rx) = std::sync::mpsc::channel();
        let p = path.clone();
        std::thread::spawn(move || {
            for on in [true, false] {
                save_flag(&p, key, on);
            }
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "save_flag returns within 2 s while the lock is held"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "[idle]\nlock_after = 0\n"
        );

        drop(lock);
        let on = set_flag("[idle]\nlock_after = 0\n", key, true).unwrap();
        let want = set_flag(&on, key, false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while std::fs::read_to_string(&path).unwrap() != want && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(dir.join(".config.toml.lock"));
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn open_here_rules_round_trip_and_leave_comments_and_other_rules() {
        use crate::windowrules::{Remembered, WindowRule, put_open_here};
        let text = "# mine\nterminal = \"foot\"\n\n# shells\n[[window_rules]]\napp_id = \"foot\" # hand\n\
                    size = [300, 200]\n\n[idle]\nlock_after = 60 # a minute\n";
        let at = |x: i32, maximized: bool| Remembered {
            output: "DP-1".into(),
            x,
            y: 40,
            width: 800,
            height: 600,
            maximized,
            text_size: 100,
            client: false,
            picked: false,
            asked: None,
        };
        let mine = |x: i32, maximized: bool| {
            WindowRule::open_here(
                "foot",
                "Dell|U2720Q|ABC".into(),
                &at(x, maximized),
                true,
                false,
            )
        };
        let mut live = Config::parse(text).unwrap();
        let out = set_open_here(text, "foot", Some(&mine(10, false))).unwrap();
        put_open_here(&mut live.window_rules, "foot", Some(mine(10, false)));
        for kept in [
            "# mine\n",
            "# shells\n",
            "\"foot\" # hand\n",
            "60 # a minute\n",
        ] {
            assert!(out.contains(kept), "{kept:?} kept in {out}");
        }
        assert_eq!(Config::parse(&out).unwrap(), live, "{out}");
        assert_eq!(live.window_rules.len(), 2);

        let again = set_open_here(&out, "foot", Some(&mine(90, true))).unwrap();
        put_open_here(&mut live.window_rules, "foot", Some(mine(90, true)));
        assert_eq!(again.matches("from_menu").count(), 1, "{again}");
        assert_eq!(Config::parse(&again).unwrap(), live, "{again}");

        let off = set_open_here(&again, "foot", None).unwrap();
        assert_eq!(Config::parse(&off).unwrap(), Config::parse(text).unwrap());
        assert!(off.contains("app_id = \"foot\" # hand\n"), "{off}");
        assert!(!off.contains("from_menu"), "{off}");

        let none = "# mine\n";
        let only = set_open_here(none, "foot", Some(&mine(10, false))).unwrap();
        assert_eq!(set_open_here(&only, "foot", None).unwrap(), none);
        assert_eq!(set_open_here(none, "foot", None).unwrap(), none);
        assert!(set_open_here("window_rules = 1\n", "foot", None).is_err());
    }

    #[test]
    fn system_icons_are_written_top_level() {
        let out = set_system_icons(
            "terminal = \"foot\"\n\n[idle]\nlock_after = 60\n",
            &["recycle-bin".into()],
        )
        .unwrap();
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.system_icons, vec!["recycle-bin".to_string()]);
        assert_eq!(c.idle.lock_after, 60);
    }

    #[test]
    fn a_trailing_comment_on_system_icons_stays() {
        let out = set_system_icons(
            "system_icons = [\"recycle-bin\", \"computer\"] # desktop\n",
            &["recycle-bin".into()],
        )
        .unwrap();
        assert_eq!(out, "system_icons = [\"recycle-bin\"] # desktop\n");
    }
}
