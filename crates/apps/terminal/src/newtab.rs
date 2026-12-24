//! What the new-tab button's menu offers and what each row starts.

use reprisefs::program::{Held, held};
use reprisekit::{ioerr, tr};
use std::ffi::OsString;
use std::io;

use reprisekit::controls::menu::MenuItem;

use crate::settings::Settings;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Shell,
    Profile(usize),
    Ssh(String),
}

/// Whose program a tab runs, for the question before it closes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Runs {
    /// The tab's shell, or the wrapper around a host's session.
    #[default]
    Shell,
    /// The command after `-e`.
    Command,
    /// A profile's, under a wrapper that waits after a failure.
    Profile,
}

/// A tab's program and the label it wears until the program sets a title.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// `None` runs the login shell.
    pub argv: Option<Vec<OsString>>,
    pub name: Option<String>,
    pub runs: Runs,
}

impl Launch {
    /// Why it did not start.
    pub fn failed(&self, e: &io::Error) -> String {
        let program = match self.argv.as_ref().and_then(|a| a.first()) {
            Some(program) => program.to_string_lossy().into_owned(),
            None => std::env::var("SHELL").unwrap_or_else(|_| tr!("login-shell")),
        };
        let program = shown(&program);
        log::error!("cannot start {program}: {e}");
        if e.kind() == io::ErrorKind::NotFound {
            return tr!("start-missing", program = program);
        }
        // A failed exec comes with a text of its own around the error.
        let why = match e.get_ref() {
            Some(_) => ioerr::why(&e.kind().into()),
            None => ioerr::why(e),
        };
        tr!("start-failed", program = program, why = why)
    }
}

/// A program's name for a box.
pub fn shown(program: &str) -> String {
    reprisefs::names::shown_line(program, SHOWN_MAX)
}

/// The most of a program's name a box shows, in characters.
const SHOWN_MAX: usize = 120;

/// The rows and what each opens, `None` for the separator.
pub fn menu(s: &Settings, hosts: &[String]) -> (Vec<MenuItem>, Vec<Option<Choice>>) {
    let shell = match s.shell.is_empty() {
        true => tr!("login-shell"),
        false => file_name(&s.shell),
    };
    let mut rows = vec![(MenuItem::entry(shell), Some(Choice::Shell))];
    rows.extend(
        s.profiles
            .iter()
            .enumerate()
            .map(|(i, p)| (MenuItem::entry(&p.name), Some(Choice::Profile(i)))),
    );
    if !hosts.is_empty() {
        rows.push((MenuItem::Separator, None));
    }
    rows.extend(hosts.iter().map(|h| {
        (
            MenuItem::entry(format!("ssh {h}")),
            Some(Choice::Ssh(h.clone())),
        )
    }));
    rows.into_iter().unzip()
}

pub fn launch(choice: &Choice, s: &Settings) -> Launch {
    match choice {
        Choice::Shell => Launch {
            argv: Some(&s.shell)
                .filter(|sh| !sh.is_empty())
                .map(|sh| vec![sh.into()]),
            ..Launch::default()
        },
        Choice::Profile(i) => match s.profiles.get(*i) {
            // `exec` leaves the program as the wrapper's child, where [`crate::cwd::Leader`] looks.
            Some(p) => {
                let command = format!("exec {}", p.command);
                let argv = vec!["/bin/sh".into(), "-c".into(), command.into()];
                Launch {
                    argv: Some(held(&p.name, Held::Profile, argv)),
                    name: Some(p.name.clone()),
                    runs: Runs::Profile,
                }
            }
            None => launch(&Choice::Shell, s),
        },
        // Closing it asks while the session runs, as for one started in a shell.
        Choice::Ssh(h) => {
            let name = format!("ssh {h}");
            let argv = vec!["ssh".into(), "--".into(), h.into()];
            Launch {
                argv: Some(held(&name, Held::Ssh, argv)),
                name: Some(name),
                runs: Runs::Shell,
            }
        }
    }
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Profile;

    fn labels(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|i| match i {
                MenuItem::Entry { label, .. } => label.clone(),
                MenuItem::Separator | MenuItem::Heading(_) => "-".into(),
            })
            .collect()
    }

    fn settings() -> Settings {
        Settings {
            profiles: vec![Profile {
                name: "Top".into(),
                command: "htop -d 5".into(),
            }],
            ..Settings::default()
        }
    }

    #[test]
    fn menu_lists_shell_profiles_then_hosts() {
        let (items, choices) = menu(&settings(), &["box".into()]);
        assert_eq!(labels(&items), ["Login Shell", "Top", "-", "ssh box"]);
        assert_eq!(
            choices,
            [
                Some(Choice::Shell),
                Some(Choice::Profile(0)),
                None,
                Some(Choice::Ssh("box".into()))
            ]
        );
    }

    #[test]
    fn menu_without_hosts_has_no_separator() {
        let (items, _) = menu(&Settings::default(), &[]);
        assert_eq!(labels(&items), ["Login Shell"]);
    }

    #[test]
    fn a_set_shell_names_its_row_and_runs() {
        let s = Settings {
            shell: "/usr/bin/zsh".into(),
            ..Settings::default()
        };
        assert_eq!(labels(&menu(&s, &[]).0), ["zsh"]);
        assert_eq!(
            launch(&Choice::Shell, &s).argv,
            Some(vec!["/usr/bin/zsh".into()])
        );
        assert_eq!(
            launch(&Choice::Shell, &Settings::default()),
            Launch::default()
        );
    }

    fn ends_with(l: &Launch, words: &[&str]) -> bool {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        l.argv.as_ref().is_some_and(|a| a.ends_with(&words))
    }

    #[test]
    fn a_profile_runs_through_sh_named_for_the_profile() {
        let l = launch(&Choice::Profile(0), &settings());
        assert!(ends_with(&l, &["/bin/sh", "-c", "exec htop -d 5"]), "{l:?}");
        assert_eq!(l.name.as_deref(), Some("Top"));
    }

    #[test]
    fn a_host_runs_ssh() {
        let l = launch(&Choice::Ssh("box".into()), &Settings::default());
        assert!(
            ends_with(&l, &["ssh", "--", "box"]),
            "the host is never read as an option: {l:?}"
        );
        assert_eq!(l.name.as_deref(), Some("ssh box"));
    }
}
