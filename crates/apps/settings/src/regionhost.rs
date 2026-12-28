//! The Region and Language page's host. Apply writes this account's locale.conf and tells
//! AccountsService; Apply to the System sets localed's locale at once.

use crate::regionpage::{self, System};
use crate::registry::{self, Page};
use crate::{Reply, SettingsApp};
use repriseapp::listjob::landed;
use reprisebus::polkit::{self, Told};
use reprisefs::region::{self, Choice};
use reprisekit::i18n::Translations;
use reprisekit::tr;
use std::path::{Path, PathBuf};

pub(crate) struct Region {
    /// (locale, name), sorted by name.
    pub(crate) locales: Vec<(String, String)>,
    pub(crate) loaded: Choice,
    pub(crate) want: Choice,
    pub(crate) system: System,
    pub(crate) texts: Translations,
    /// An Apply to the System waits for localed.
    pub(crate) setting: bool,
    /// The page opened while localed's last read had no answer.
    pub(crate) reread: Option<std::sync::mpsc::Receiver<System>>,
    /// Apply wrote locale.conf in this run.
    pub(crate) written: bool,
}

impl Region {
    pub(crate) fn dirty(&self) -> bool {
        self.want != self.loaded
    }
}

pub(crate) struct Reading {
    pub(crate) locales: Vec<(String, String)>,
    pub(crate) user: Choice,
    pub(crate) system: System,
    pub(crate) texts: Translations,
}

/// The system's locale after, or what to tell; None for a dismissed prompt.
pub(crate) type Set = Result<Vec<(String, String)>, Option<String>>;

/// The account's locale.conf at `conf`, else the environment this program started in.
pub(crate) fn user_choice(conf: &Path, env: impl Fn(&str) -> Option<String>) -> Choice {
    let file = std::fs::read_to_string(conf).unwrap_or_default();
    let mut pairs = region::parse(&file);
    if !pairs.iter().any(|(k, _)| k == "LANG") {
        pairs.extend(
            region::VARS
                .iter()
                .filter(|k| !pairs.iter().any(|(set, _)| set == *k))
                .filter_map(|&k| Some((k.to_string(), env(k)?)))
                .collect::<Vec<_>>(),
        );
    }
    Choice::of(&pairs).unwrap_or(Choice { language: "C.UTF-8".into(), formats: None })
}

/// Adds the `also` locales that `installed` lacks. One that does not load is named as not
/// installed, which is why its samples are blank.
pub(crate) fn with_names(installed: Vec<String>, also: &[&str]) -> Vec<(String, String)> {
    let mut named: Vec<(String, String)> = (installed.into_iter())
        .map(|c| {
            let name = region::name(&c);
            (c, name)
        })
        .collect();
    for c in also {
        if !named.iter().any(|(have, _)| have == c) {
            let name = match region::loads(c) {
                true => region::name(c),
                false => tr!("regionhost-not-installed", name = region::name(c)),
            };
            named.push((c.to_string(), name));
        }
    }
    regionpage::named(named)
}

fn read(conf: PathBuf) -> Reading {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let user = user_choice(&conf, env);
    let system = read_system();
    let mut also = vec![user.language.as_str()];
    also.extend(user.formats.as_deref());
    let sys_choice = match &system {
        System::Read { locale, .. } => Choice::of(locale),
        _ => None,
    };
    if let Some(c) = &sys_choice {
        also.push(&c.language);
        also.extend(c.formats.as_deref());
    }
    let texts = Translations::installed(&reprisekit::i18n::locale_dirs());
    Reading { locales: with_names(region::installed(), &also), user, system, texts }
}

fn read_system() -> System {
    let read = reprisebus::system().and_then(|conn| {
        reprisebus::wait(async {
            let locale = reprisebus::locale::system(&conn).await?;
            let may_set = polkit::may_ask(&conn, reprisebus::locale::SET_LOCALE).await;
            Ok((locale, may_set))
        })
    });
    match read {
        Ok((locale, may_set)) => System::Read { locale, may_set },
        Err(e) => {
            log::warn!("localed: {e}");
            System::Unread
        }
    }
}

/// localed answers `AccessDenied` for a dismissed prompt and a refused password alike.
fn set_system(pairs: Vec<(String, String)>) -> Set {
    reprisebus::locale::set_system_interactive(&pairs).map_err(|e| {
        let denied = |n: &str| n == "org.freedesktop.DBus.Error.AccessDenied";
        polkit::told(&e, denied, polkit::dismissed).map(|told| match told {
            Told::Text(why) => {
                log::warn!("SetLocale: {e}");
                tr!("regionhost-language-failed", why = why)
            }
            told => reprisebus::told_text!(told),
        })
    })
}

fn set_language(language: String) {
    let set = reprisebus::system()
        .and_then(|c| reprisebus::wait(reprisebus::locale::set_own_language(&c, &language)));
    if let Err(e) = set {
        log::warn!("AccountsService keeps the old language: {e}");
    }
}

/// localed keeps a variable left out and drops one equal to `LANG`, so formats that follow the
/// language go as its locale, and so does an old `LANGUAGE`, whose colons localed refuses.
pub(crate) fn localed_pairs(want: &Choice, locale: &[(String, String)]) -> Vec<(String, String)> {
    let every = Choice { formats: Some(want.formats_locale().to_string()), ..want.clone() };
    let mut pairs = every.merge(locale);
    for (_, v) in pairs.iter_mut().filter(|(k, _)| k == "LANGUAGE") {
        v.clone_from(&want.language);
    }
    pairs
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl SettingsApp {
    /// Reads localed again at a later opening while it has not answered.
    pub(crate) fn ensure_region(&mut self) {
        let open = registry::open(&self.sheet) == Page::RegionLanguage;
        let was = std::mem::replace(&mut self.region_open, open);
        let opened = open && !was;
        if !open || self.region_read.is_some() {
            return;
        }
        let Some(r) = &self.region else {
            let conf = self.region_conf.clone();
            self.region_read = self.spawn_outside(move || read(conf));
            return;
        };
        if opened && r.system == System::Unread && r.reread.is_none() {
            self.start_region_reread();
        }
    }

    /// True when the page changed.
    pub(crate) fn region_done(&mut self) -> bool {
        let mut changed = false;
        let lost = || Reading {
            locales: Vec::new(),
            user: user_choice(&self.region_conf, |_| None),
            system: System::Unread,
            texts: Translations::default(),
        };
        if let Some(r) = landed(&mut self.region_read, lost) {
            self.region = Some(Region {
                locales: r.locales,
                loaded: r.user.clone(),
                want: r.user,
                system: r.system,
                texts: r.texts,
                setting: false,
                reread: None,
                written: false,
            });
            self.show_region(true);
            changed = true;
        }
        if let Some(r) = &mut self.region
            && let Some(system) = landed(&mut r.reread, || System::Unread)
        {
            r.system = system;
            self.show_region(false);
            changed = true;
        }
        let lost = || Err(Some(tr!("regionhost-the-systems-language-could-not-be")));
        if let Some(set) = landed(&mut self.region_set, lost) {
            if let Some(r) = &mut self.region {
                r.setting = false;
                if let (Ok(locale), System::Read { may_set, .. }) = (&set, &r.system) {
                    r.system = System::Read { locale: locale.clone(), may_set: *may_set };
                }
            }
            if let Err(Some(why)) = set {
                self.fail(&why);
            }
            self.show_region(false);
            changed = true;
        }
        changed
    }

    /// `choice` refills the combos and the sample too.
    pub(crate) fn show_region(&mut self, choice: bool) {
        let Some(r) = &self.region else {
            return;
        };
        let page = &mut self.sheet.pages[Page::RegionLanguage.index()];
        if choice {
            regionpage::show_choice(page, &r.locales, &r.want, now());
        }
        regionpage::show_system(page, &r.system, &r.locales, Some(&r.want), r.setting);
        regionpage::show_note(page, r.written, r.texts.serve(&r.want.language));
        self.sync_apply();
    }

    pub(crate) fn region_changed(&mut self) {
        let Some(r) = &mut self.region else {
            return;
        };
        let page = &self.sheet.pages[Page::RegionLanguage.index()];
        if let Some(c) = regionpage::read_choice(page, &r.locales) {
            r.want = c;
        }
        self.show_region(true);
    }

    pub(crate) fn region_to_system(&mut self) -> Reply {
        let Some(r) = &mut self.region else {
            return Reply::redraw();
        };
        let System::Read { locale, .. } = &r.system else {
            return Reply::redraw();
        };
        if r.setting || Choice::of(locale).as_ref() == Some(&r.want) {
            return Reply::redraw();
        }
        r.setting = true;
        let pairs = localed_pairs(&r.want, locale);
        self.region_set = self.spawn_outside(move || set_system(pairs));
        self.show_region(false);
        Reply::redraw()
    }

    /// On success the language goes to AccountsService. Whether the file was written.
    pub(crate) fn region_written(&mut self, r: std::io::Result<()>, choice: Choice) -> bool {
        if let Err(e) = r {
            log::warn!("{}: {e}", self.region_conf.display());
            let why = reprisefs::ops::save_why(&self.region_conf, &e);
            self.fail(&tr!("regionhost-the-language-could-not-be-saved", why = why));
            return false;
        }
        let language = choice.language.clone();
        if let Some(r) = &mut self.region {
            r.loaded = choice;
            r.written = true;
        }
        self.show_region(false);
        self.start_set_language(move || set_language(language));
        true
    }

    pub(crate) fn revert_region(&mut self) {
        if let Some(r) = &mut self.region {
            r.want = r.loaded.clone();
        }
        self.show_region(true);
    }

    #[cfg(not(test))]
    fn start_region_reread(&mut self) {
        let rx = self.spawn(read_system);
        if let Some(r) = &mut self.region {
            r.reread = Some(rx);
        }
    }

    #[cfg(not(test))]
    fn start_set_language(&mut self, job: impl FnOnce() + Send + 'static) {
        self.language_set = Some(self.spawn(job));
    }

    /// A read that gets no answer, so a test sees it start and feeds its own.
    #[cfg(test)]
    fn start_region_reread(&mut self) {
        if let Some(r) = &mut self.region {
            r.reread = Some(std::sync::mpsc::channel().1);
        }
    }

    /// Tests take the call as ended at once, without the bus.
    #[cfg(test)]
    fn start_set_language(&mut self, _: impl FnOnce() + Send + 'static) {
        self.language_set = Some(self.spawn_or_run(|| ()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_choice_is_its_file_else_the_environment() {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("locale.conf");
        let env = |k: &str| match k {
            "LANG" => Some("en_US.UTF-8".to_string()),
            "LC_TIME" => Some("en_GB.utf8".to_string()),
            _ => None,
        };
        let from_env = user_choice(&conf, env);
        assert_eq!(
            from_env,
            Choice { language: "en_US.UTF-8".into(), formats: Some("en_GB.UTF-8".into()) }
        );
        std::fs::write(&conf, "LANG=de_DE.UTF-8\n").unwrap();
        assert_eq!(
            user_choice(&conf, env),
            Choice { language: "de_DE.UTF-8".into(), formats: None },
            "the file's LANG stands for the whole locale"
        );
        std::fs::write(&conf, "LC_TIME=de_DE.UTF-8\n").unwrap();
        assert_eq!(
            user_choice(&conf, env).formats.as_deref(),
            Some("de_DE.UTF-8"),
            "a file without LANG keeps the inherited one"
        );
        assert_eq!(user_choice(&dir.path().join("none"), |_| None).language, "C.UTF-8");
    }

    #[test]
    fn formats_that_follow_the_language_go_to_localed_as_its_locale() {
        let system = vec![
            ("LANG".to_string(), "en_US.UTF-8".to_string()),
            ("LC_TIME".into(), "hu_HU.UTF-8".into()),
            ("LC_NAME".into(), "hu_HU.UTF-8".into()),
            ("LANGUAGE".into(), "en_AU:en_GB".into()),
        ];
        let de = Choice { language: "de_DE.UTF-8".into(), formats: None };
        let sent = localed_pairs(&de, &system);
        let get = |k: &str| sent.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("LANG"), Some("de_DE.UTF-8"));
        for f in region::FORMATS {
            assert_eq!(get(f), Some("de_DE.UTF-8"), "{f}");
        }
        assert_eq!(get("LANGUAGE"), Some("de_DE.UTF-8"));
        assert_eq!(get("LC_NAME"), Some("hu_HU.UTF-8"), "the rest stays");
    }

    #[test]
    fn a_locale_in_use_is_offered_even_when_not_listed() {
        let l = with_names(vec!["en_US.UTF-8".into()], &["xx_NOPE.UTF-8", "en_US.UTF-8"]);
        let codes: Vec<&str> = l.iter().map(|(c, _)| c.as_str()).collect();
        assert_eq!(codes.len(), 2);
        let name = |code: &str| l.iter().find(|(c, _)| c == code).unwrap().1.clone();
        assert!(name("xx_NOPE.UTF-8").ends_with(" - not installed"));
        assert!(!name("en_US.UTF-8").contains("not installed"));
        let c = with_names(vec![], &["C.UTF-8"]);
        assert_eq!(c.len(), 1);
        assert!(!c[0].1.contains("not installed"), "the C library's own locale: {}", c[0].1);
    }
}
