//! The last choice per app, so the picker starts on it; a preselection is never an answer.
//! Unsandboxed clients send an empty app id and share the "" slot.

use crate::wayland::Target;
use repriseconf::statefile;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn path() -> PathBuf {
    reprisexdg::state_home().unwrap_or_default().join("reprise-portal").join("lastpick.toml")
}

type Picks = BTreeMap<String, String>;

pub fn encode(t: &Target) -> String {
    match t {
        Target::Output(n) => format!("output:{n}"),
        Target::Toplevel(i) => format!("toplevel:{i}"),
    }
}

pub fn decode(s: &str) -> Option<Target> {
    if let Some(n) = s.strip_prefix("output:") {
        return Some(Target::Output(n.to_string()));
    }
    s.strip_prefix("toplevel:").map(|i| Target::Toplevel(i.to_string()))
}

pub fn load(app_id: &str) -> Option<Target> {
    let picks: Picks = statefile::load(&path()).unwrap_or_default();
    decode(picks.get(app_id)?)
}

pub fn save(app_id: &str, t: &Target) {
    save_to(&path(), app_id, t);
}

fn save_to(p: &Path, app_id: &str, t: &Target) {
    let pick = Picks::from([(app_id.to_string(), encode(t))]);
    statefile::save_changes(p, &Picks::new(), &pick);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_round_trip() {
        for t in [Target::Output("Virtual-1".into()), Target::Toplevel("abc:1".into())] {
            assert_eq!(decode(&encode(&t)), Some(t));
        }
        assert_eq!(decode("junk"), None);
    }

    #[test]
    fn concurrent_saves_keep_every_app() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("reprise-portal").join("lastpick.toml");
        std::thread::scope(|s| {
            for i in 0..16 {
                let p = &p;
                s.spawn(move || save_to(p, &format!("app{i}"), &Target::Output(format!("O-{i}"))));
            }
        });
        let map: Picks = statefile::load(&p).unwrap();
        for i in 0..16 {
            assert_eq!(
                map.get(&format!("app{i}")),
                Some(&format!("output:O-{i}")),
                "app{i} is kept"
            );
        }
    }
}
