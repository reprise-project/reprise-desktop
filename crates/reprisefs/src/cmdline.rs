//! What a process's arguments say of it in a few words, for a list or a title beside its name.

/// The longest text [`clean`] leaves, in characters.
const SHOWN_MAX: usize = 32;

/// `s` without control characters and cut to [`SHOWN_MAX`]; None when nothing is left.
pub fn clean(s: &str) -> Option<String> {
    let s: String = (s.chars().filter(|c| !c.is_control()))
        .take(SHOWN_MAX)
        .collect();
    (!s.trim().is_empty()).then_some(s)
}

/// What could tell `argv` from a sibling of the same name: its first positional argument (a
/// path's file name), or the start of the script or module a `-c` or `-m` runs. Only
/// `--flag=value` arguments may come before it. Of it only the words before the first
/// [`may_be_secret`] show, as it may be a whole command (`watch 'mysql -psecret'`).
pub fn hint(argv: &[&str]) -> Option<String> {
    let mut rest = (argv.iter().skip(1)).skip_while(|a| a.starts_with("--") && a.contains('='));
    let (script, text) = match *rest.next()? {
        "-c" | "-m" => (true, *rest.next()?),
        a => (false, a),
    };
    let words: Vec<&str> = (text.split_whitespace())
        .take_while(|w| !may_be_secret(w))
        .collect();
    let mut h = words.join(" ");
    if !script {
        let path = h.split(['?', '#']).next().unwrap_or(&h);
        let name = path.trim_end_matches('/').rsplit('/').next();
        h = name.unwrap_or(path).to_string();
    }
    if h.contains('@')
        || h.split_once(':')
            .is_some_and(|(_, after)| !after.is_empty())
    {
        return None;
    }
    clean(&h)
}

/// Whether `word` of a command may hold a password or a token, or say that the next one does: a
/// flag, an assignment or a web address, also one without its scheme.
fn may_be_secret(word: &str) -> bool {
    let word = word.trim_start_matches(['\'', '"']);
    let path_on_host = |word: &str| {
        let (first, path) = word.split_once('/')?;
        let user = first.split_once('@').is_some_and(|(u, _)| !u.is_empty());
        Some(!path.is_empty() && (user || is_host(first)))
    };
    // A password before the host may hold a slash itself.
    let after_users = word.match_indices('@').map(|(i, _)| &word[i + 1..]);
    word.starts_with('-')
        || word.contains('=')
        || word.contains("://")
        || std::iter::once(word)
            .chain(after_users)
            .any(|w| path_on_host(w) == Some(true))
}

/// Whether `s`, before the first slash of a word, reads as a host and not as a folder: an
/// address, a name with a port, or one that ends as a domain does.
fn is_host(s: &str) -> bool {
    let (name, port) = s.rsplit_once(':').unwrap_or((s, ""));
    let domain = || {
        let labels: Vec<&str> = name.split('.').collect();
        let ends = labels
            .last()
            .is_some_and(|l| l.len() > 1 && l.chars().all(char::is_alphabetic));
        labels.len() > 1 && ends && labels.iter().all(|l| !l.is_empty())
    };
    let digits = !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit());
    digits || name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok() || domain()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(line: &str) -> Vec<&str> {
        line.split(' ').collect()
    }

    #[test]
    fn a_hint_is_the_first_positional_argument_and_never_a_flags_value() {
        let hint_of = |line: &str| hint(&argv(line));
        assert_eq!(
            hint_of("/usr/bin/node --max-old-space-size=64 /srv/app/server.js"),
            Some("server.js".into())
        );
        assert_eq!(
            hint_of("/usr/bin/python3 -m http.server 8765"),
            Some("http.server".into())
        );
        assert_eq!(hint_of("/usr/bin/sh -c x"), Some("x".into()));
        assert_eq!(
            hint(&["sh", "-c", "mysql --password=x db"]),
            Some("mysql".into()),
            "a script is cut before its first flag"
        );
        assert_eq!(hint(&["sh", "-c", "TOKEN=x run"]), None);
        assert_eq!(
            hint(&["python3", "-c", "import time; time.sleep(3000)"]),
            Some("import time; time.sleep(3000)".into())
        );
        assert_eq!(hint(&["sh", "-c", &"y".repeat(50)]), Some("y".repeat(32)));
        assert_eq!(
            hint_of("/usr/bin/foot --server"),
            None,
            "a bare flag tells nothing"
        );
        assert_eq!(hint_of("bash"), None);
        assert_eq!(hint_of("/usr/bin/prog --password=hunter2"), None);
        assert_eq!(
            hint_of("/usr/bin/prog --token=8f3a00 build"),
            Some("build".into())
        );
        assert_eq!(hint_of("/usr/bin/sshpass -p secret ssh host"), None);
        assert_eq!(
            hint_of("/usr/bin/python3 -u serve.py"),
            None,
            "a short flag may take a value"
        );
        assert_eq!(hint_of("/usr/bin/curl user:pass@host"), None);
        assert_eq!(hint_of("/usr/bin/mysql root:secret"), None);
        assert_eq!(hint(&["prog", "a\u{1b}[31mb"]), Some("a[31mb".into()));
    }

    #[test]
    fn a_hint_ends_before_a_flag_an_assignment_or_a_web_address() {
        for (argv, shown) in [
            (&["make", "DEPLOY_TOKEN=abc", "deploy"][..], None),
            (&["sudo", "TOKEN=abc", "cmd"], None),
            (&["watch", "mysql -psecret -e status"], Some("mysql")),
            (&["watch", "mysql '-psecret'"], Some("mysql")),
            (&["watch", "run\n-psecret"], Some("run")),
            (&["watch", "deploy TOKEN=abc now"], Some("deploy")),
            (&["watch", "curl https://host.example/SECRET"], Some("curl")),
            (
                &["curl", "https://hooks.example/services/T0/B0/SECRET"],
                None,
            ),
            (&["wget", "https://host.example/get?token=abc"], None),
            (
                &["sh", "-c", "curl https://host.example/SECRET"],
                Some("curl"),
            ),
            (&["make", "deploy", "DEPLOY_TOKEN=abc"], Some("deploy")),
            (&["sleep", "300"], Some("300")),
            (&["less", "/srv/my notes/to do.txt"], Some("to do.txt")),
            (&["curl", "hooks.example/services/T0/SECRET"], None),
            (&["curl", "10.255.255.1/hooks/SECRET"], None),
            (&["curl", "nas:8080/hooks/SECRET"], None),
            (&["curl", "[::1]:80/SECRET"], None),
            (&["curl", "localhost/hooks/SECRET"], None),
            (&["curl", "user:pw@hooks.example/T0/SECRET"], None),
            (&["curl", "user:p/w@hooks.example/T0/SECRET"], None),
            (&["curl", "user@nas/hooks/SECRET"], None),
            (&["curl", "hooks.example/@user/SECRET"], None),
            (&["less", "@types/node/index.d.ts"], Some("index.d.ts")),
            (
                &["sh", "-c", "curl hooks.example/services/SECRET"],
                Some("curl"),
            ),
            (&["less", "../notes/to-do.txt"], Some("to-do.txt")),
            (&["less", ".config/reprise.conf"], Some("reprise.conf")),
            (&["less", "linux-6.1/README"], Some("README")),
            (&["ssh", "hooks.example"], Some("hooks.example")),
        ] {
            assert_eq!(hint(argv).as_deref(), shown, "{argv:?}");
        }
    }
}
