//! Whom a prompt's window is for, as the program that draws it tells the compositor in the
//! window's xdg-toplevel-tag.

/// The program that asked for a prompt, as far as it is known; the default is an unknown one.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Asker {
    pub pid: Option<u32>,
    /// The app id xdg-desktop-portal has for it, or from reprise-polkit the Flatpak app's; never
    /// empty.
    pub app_id: Option<String>,
    /// Its passphrase box waits for this prompt's answer.
    pub unlocks: bool,
}

const MARK: &str = "asked-by:";
const UNLOCKS: &str = "unlock";
/// The longest app id a tag carries; a longer one is left out.
const APP_ID_MAX: usize = 255;

impl Asker {
    pub fn process(pid: u32) -> Asker {
        Asker { pid: Some(pid), ..Asker::default() }
    }

    /// Window tag `tag` with this asker behind it: `TAG asked-by:PID:unlock:APP_ID`.
    pub fn onto(&self, tag: &str) -> String {
        let space = if tag.is_empty() { "" } else { " " };
        let pid = self.pid.map(|p| p.to_string()).unwrap_or_default();
        let app = (self.app_id.as_deref()).filter(|a| a.len() <= APP_ID_MAX).unwrap_or_default();
        let unlocks = if self.unlocks { UNLOCKS } else { "" };
        format!("{tag}{space}{MARK}{pid}:{unlocks}:{app}")
    }

    /// Splits [`Asker::onto`]'s tag; None for a tag without an asker.
    pub fn split(tag: &str) -> (&str, Option<Asker>) {
        let (own, rest) = match tag.strip_prefix(MARK) {
            Some(rest) => ("", rest),
            None => match tag.split_once(&format!(" {MARK}")) {
                Some(parts) => parts,
                None => return (tag, None),
            },
        };
        let (pid, rest) = rest.split_once(':').unwrap_or((rest, ""));
        let (unlocks, app) = rest.split_once(':').unwrap_or((rest, ""));
        let asker = Asker {
            pid: pid.parse().ok(),
            app_id: (!app.is_empty() && app.len() <= APP_ID_MAX).then(|| app.to_owned()),
            unlocks: unlocks == UNLOCKS,
        };
        (own, Some(asker))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_gives_back_its_asker() {
        let app = |pid, id: &str| Asker { pid, app_id: Some(id.into()), ..Asker::default() };
        for asker in [
            Asker::default(),
            Asker::process(41),
            Asker { unlocks: true, ..Asker::process(41) },
            app(None, "org.example.App"),
            app(Some(41), "2048"),
        ] {
            for tag in ["", "fixed-dialog"] {
                let sent = asker.onto(tag);
                assert_eq!(Asker::split(&sent), (tag, Some(asker.clone())), "{sent}");
            }
        }
        assert_eq!(Asker::split("fixed-dialog"), ("fixed-dialog", None));
        let long = app(None, &"a".repeat(APP_ID_MAX + 1)).onto("");
        assert_eq!(Asker::split(&long), ("", Some(Asker::default())));
    }
}
