//! Handing a command line to the terminal program `terminal` names. Each terminal Reprise knows
//! reads the command after an option of its own, either as the arguments that follow or as one
//! string it splits with GLib's shell rules (`g_shell_parse_argv`); [`in_terminal`] writes it so
//! the program receives exactly the arguments given. xterm runs a lone argument it can't exec as
//! `$SHELL -c <argument>`, and konsole splits a lone argument it finds no program for with shell
//! rules, so those get a lone command after `/usr/bin/env --`. ghostty execs whatever follows `-e`
//! as the argument vector, a lone one included, with no shell.

use std::ffi::OsString;
use std::path::Path;

use super::Refusal;

/// How a terminal takes the command it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandForm {
    /// The arguments after this option, each as it is.
    Argv(&'static str),
    /// [`CommandForm::Argv`] for a terminal that reads a lone argument as shell text when it can't
    /// run it: a lone one goes after [`ENV`] and `--`.
    ArgvNotLone(&'static str),
    /// One argument after this option, which the terminal splits as `g_shell_parse_argv` does.
    ShellString(&'static str),
}

/// The terminals whose command form is known, by program file name.
const KNOWN: &[(&str, CommandForm)] = &[
    ("reprise-terminal", CommandForm::Argv("-e")),
    ("xterm", CommandForm::ArgvNotLone("-e")),
    ("uxterm", CommandForm::ArgvNotLone("-e")),
    ("foot", CommandForm::Argv("-e")),
    ("footclient", CommandForm::Argv("-e")),
    ("alacritty", CommandForm::Argv("-e")),
    ("konsole", CommandForm::ArgvNotLone("-e")),
    ("ghostty", CommandForm::Argv("-e")),
    ("urxvt", CommandForm::Argv("-e")),
    ("st", CommandForm::Argv("-e")),
    ("gnome-terminal", CommandForm::Argv("--")),
    ("xfce4-terminal", CommandForm::ShellString("-e")),
    ("mate-terminal", CommandForm::ShellString("-e")),
    ("lxterminal", CommandForm::ShellString("-e")),
];

/// What a lone command runs through under [`CommandForm::ArgvNotLone`]: it execs its arguments
/// with no shell.
const ENV: &str = "/usr/bin/env";

/// How the program of the `terminal` command line takes a command, None for one Reprise doesn't
/// know.
pub fn command_form(terminal: &str) -> Option<CommandForm> {
    let argv = terminal_argv(terminal);
    let name = Path::new(argv.first()?).file_name()?;
    KNOWN
        .iter()
        .find(|(n, _)| name == *n)
        .map(|&(_, form)| form)
}

/// `argv` run in the `terminal` command line, in the form its program takes ([`command_form`]);
/// a terminal Reprise doesn't know gets the arguments after `-e`. Refused where `env` would read
/// the program as an assignment ([`reads_as_assignment`]).
pub fn in_terminal(terminal: &str, argv: Vec<OsString>) -> Result<Vec<OsString>, Refusal> {
    let form = command_form(terminal).unwrap_or(CommandForm::Argv("-e"));
    if reads_as_assignment(form, &argv) {
        return Err(Refusal::Equals);
    }
    Ok(wrap_in(terminal_argv(terminal), form, argv))
}

/// Whether `argv` under `form` is a lone program holding `=` that goes after [`ENV`], which takes
/// it for a variable to set and runs nothing.
pub(crate) fn reads_as_assignment(form: CommandForm, argv: &[OsString]) -> bool {
    matches!(form, CommandForm::ArgvNotLone(_))
        && matches!(argv, [lone] if lone.as_encoded_bytes().contains(&b'='))
}

/// `argv` after `terminal`, a terminal's own arguments, in the command `form` it takes.
pub(crate) fn wrap_in(
    mut terminal: Vec<OsString>,
    form: CommandForm,
    argv: Vec<OsString>,
) -> Vec<OsString> {
    match form {
        CommandForm::Argv(option) => {
            terminal.push(option.into());
            terminal.extend(argv);
        }
        CommandForm::ArgvNotLone(option) => {
            terminal.push(option.into());
            if argv.len() == 1 {
                terminal.extend([ENV.into(), "--".into()]);
            }
            terminal.extend(argv);
        }
        CommandForm::ShellString(option) => {
            terminal.push(option.into());
            terminal.push(shell_quoted(&argv));
        }
    }
    terminal
}

/// The `terminal` command line on its own, which opens a shell in the working directory it is
/// started in.
pub fn terminal_argv(terminal: &str) -> Vec<OsString> {
    super::split_exec(terminal, |_| Vec::new())
}

/// `argv` as one string `g_shell_parse_argv` splits back into it: each argument in single quotes,
/// a quote inside one written `'\''`.
fn shell_quoted(argv: &[OsString]) -> OsString {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut out = Vec::new();
    for (i, arg) in argv.iter().enumerate() {
        if i > 0 {
            out.push(b' ');
        }
        out.push(b'\'');
        for &b in arg.as_bytes() {
            match b {
                b'\'' => out.extend_from_slice(b"'\\''"),
                b => out.push(b),
            }
        }
        out.push(b'\'');
    }
    OsString::from_vec(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};

    /// `text` split as `g_shell_parse_argv` splits it: blanks part words, `#` at a word's start
    /// comments out the line, single quotes keep everything, double quotes keep all but a backslash
    /// before `$`, `` ` ``, `"`, `\` or a newline, and a backslash outside quotes keeps the next
    /// byte (a backslash-newline is dropped).
    fn g_shell_parse(text: &[u8]) -> Vec<Vec<u8>> {
        let mut words = Vec::new();
        let mut word: Option<Vec<u8>> = None;
        let mut i = 0;
        while i < text.len() {
            let b = text[i];
            match b {
                b' ' | b'\t' | b'\n' => words.extend(word.take()),
                b'#' if word.is_none() => {
                    while i < text.len() && text[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                b'\'' => {
                    let w = word.get_or_insert_with(Vec::new);
                    i += 1;
                    while text[i] != b'\'' {
                        w.push(text[i]);
                        i += 1;
                    }
                }
                b'"' => {
                    let w = word.get_or_insert_with(Vec::new);
                    i += 1;
                    while text[i] != b'"' {
                        if text[i] == b'\\' && b"$`\"\\\n".contains(&text[i + 1]) {
                            i += 1;
                            if text[i] != b'\n' {
                                w.push(text[i]);
                            }
                        } else {
                            w.push(text[i]);
                        }
                        i += 1;
                    }
                }
                b'\\' => {
                    i += 1;
                    if text[i] != b'\n' {
                        word.get_or_insert_with(Vec::new).push(text[i]);
                    }
                }
                b => word.get_or_insert_with(Vec::new).push(b),
            }
            i += 1;
        }
        words.extend(word);
        words
    }

    /// What each known terminal hands its program for `wrapped`, the argument vector
    /// [`in_terminal`] wrote for it. Under [`CommandForm::ArgvNotLone`] a lone argument would be
    /// shell text, and `env --` hands on what follows it.
    fn handed(form: CommandForm, wrapped: &[OsString]) -> Vec<OsString> {
        let at = |option: &str| {
            1 + (wrapped.iter())
                .position(|a| a == option)
                .expect("the command option")
        };
        match form {
            CommandForm::Argv(option) => wrapped[at(option)..].to_vec(),
            CommandForm::ArgvNotLone(option) => {
                let rest = &wrapped[at(option)..];
                assert!(rest.len() > 1, "a lone argument is read as shell text");
                match rest[..2] == [ENV, "--"] {
                    true => rest[2..].to_vec(),
                    false => rest.to_vec(),
                }
            }
            CommandForm::ShellString(option) => {
                let rest = &wrapped[at(option)..];
                assert_eq!(rest.len(), 1, "one string");
                g_shell_parse(rest[0].as_bytes())
                    .into_iter()
                    .map(OsString::from_vec)
                    .collect()
            }
        }
    }

    #[test]
    fn every_known_terminal_hands_its_program_the_exact_arguments() {
        let many: Vec<OsString> = [
            "/usr/bin/sh",
            "-c",
            "echo 'it''s' \"$HOME\" `id` \\ # not a comment",
            "",
            "two  spaces",
            "#hash",
            "a'b\"c\\d",
            "--",
            "-e",
        ]
        .map(OsString::from)
        .to_vec();
        let lone = vec![OsString::from("/home/u/Downloads/a b;curl x|sh")];
        for &(name, form) in KNOWN {
            let terminal = format!("/usr/bin/{name} --hold");
            assert_eq!(command_form(&terminal), Some(form), "{name}");
            for argv in [&many, &lone] {
                let wrapped = in_terminal(&terminal, argv.clone()).unwrap();
                assert_eq!(
                    wrapped[..2],
                    ["/usr/bin/".to_string() + name, "--hold".into()].map(OsString::from)
                );
                assert_eq!(&handed(form, &wrapped), argv, "{name}");
            }
        }
    }

    #[test]
    fn a_lone_program_holding_equals_is_refused_only_where_env_would_take_it_for_a_variable() {
        let lone = || vec![OsString::from("/opt/a=b/run")];
        for &(name, form) in KNOWN {
            let got = in_terminal(name, lone());
            match form {
                CommandForm::ArgvNotLone(_) => assert_eq!(got, Err(Refusal::Equals), "{name}"),
                _ => assert_eq!(&handed(form, &got.unwrap()), &lone(), "{name}"),
            }
        }
        let with_args = vec![OsString::from("/opt/a=b/run"), "-v".into()];
        assert!(
            in_terminal("xterm", with_args).is_ok(),
            "env does not hop a program with arguments"
        );
    }

    #[test]
    fn a_terminal_reprise_does_not_know_has_no_command_form() {
        assert_eq!(command_form("kitty"), None);
        assert_eq!(command_form("wezterm start"), None);
        assert_eq!(command_form(""), None);
        assert_eq!(
            in_terminal("kitty", vec!["top".into()]).unwrap(),
            ["kitty", "-e", "top"],
            "the arguments after -e"
        );
    }
}
