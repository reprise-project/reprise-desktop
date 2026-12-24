//! What a Flatpak app may do outside its sandbox, read from its own metadata as Flatpak reads it.
//! Only access that amounts to running outside the sandbox is told: docs/security.md lists it. What
//! this does not know, or cannot read, counts as such access.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use reprisekit::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    /// Its metadata, or a part of it, could not be read.
    Unread,
    /// Starts programs outside the sandbox, or writes what starts them.
    Outside,
    Files,
    FilesRead,
    Devices,
    SessionBus,
    SystemBus,
    /// Those of X11 programs, which nothing keeps apart.
    Windows,
}

impl Access {
    #[cfg(test)]
    pub const ALL: [Access; 8] = [
        Access::Unread,
        Access::Outside,
        Access::Files,
        Access::FilesRead,
        Access::Devices,
        Access::SessionBus,
        Access::SystemBus,
        Access::Windows,
    ];

    fn told(self) -> String {
        match self {
            Access::Unread => tr!("access-unread"),
            Access::Outside => tr!("access-outside"),
            Access::Files => tr!("access-files"),
            Access::FilesRead => tr!("access-files-read"),
            Access::Devices => tr!("access-devices"),
            Access::SessionBus => tr!("access-session-bus"),
            Access::SystemBus => tr!("access-system-bus"),
            Access::Windows => tr!("access-windows"),
        }
    }
}

/// A sentence for each.
pub fn told<'a>(access: impl IntoIterator<Item = &'a Access>) -> String {
    let told: Vec<String> = access.into_iter().map(|a| a.told()).collect();
    told.join(" ")
}

/// Each app's id with the wide access it gets.
pub type Wide = BTreeMap<String, BTreeSet<Access>>;

/// What an app with the metadata `new` may do that it could not with `old`; `None` is metadata that
/// could not be got. Both as `flatpak` prints them.
pub fn gained(old: Option<&str>, new: Option<&str>, home: &Path) -> BTreeSet<Access> {
    if new.is_some() && new == old {
        return BTreeSet::new();
    }
    let read = |text| wide(text, home).unwrap_or_else(|| [Access::Unread].into());
    let had = old.map(read).unwrap_or_default();
    let mut gets = new.map_or([Access::Unread].into(), read);
    gets.retain(|a| *a == Access::Unread || !takes_in(&had, *a));
    gets
}

/// Whether `access` is in `had`, where changing all files takes in reading them.
pub fn takes_in(had: &BTreeSet<Access>, access: Access) -> bool {
    had.contains(&access) || access == Access::FilesRead && had.contains(&Access::Files)
}

fn wide(printed: &str, home: &Path) -> Option<BTreeSet<Access>> {
    let groups = key_file(&unescaped(printed)?)?;
    if !groups.contains_key("Application") {
        // A runtime and an extension run nothing, and an app inherits no access from them.
        return groups.contains_key("Runtime").then(BTreeSet::new);
    }
    let mut out = BTreeSet::new();
    let empty = BTreeMap::new();
    let context = groups.get("Context").unwrap_or(&empty);
    for (key, value) in context {
        let words = list(value)?;
        match key.as_str() {
            "sockets" => sockets(&words, &mut out),
            "devices" => {
                let words = Words::of(&words);
                out.extend(words.may("all").then_some(Access::Devices));
                words.known(&["all", "dri", "kvm", "shm", "input", "usb"], &mut out);
            }
            "filesystems" => {
                let granted = words.iter().filter(|w| !w.starts_with('!'));
                out.extend(granted.filter_map(|w| place(w, home)));
            }
            "shared" | "features" | "persistent" | "unset-environment" => {}
            _ => {
                out.insert(Access::Unread);
            }
        }
    }
    for (group, service, access) in [
        (
            "Session Bus Policy",
            "org.freedesktop.Flatpak",
            Access::Outside,
        ),
        (
            "Session Bus Policy",
            "org.freedesktop.systemd1",
            Access::Outside,
        ),
        (
            "System Bus Policy",
            "org.freedesktop.systemd1",
            Access::SystemBus,
        ),
    ] {
        for (name, policy) in groups.get(group).unwrap_or(&empty) {
            match string(policy)?.as_str() {
                "none" | "see" => {}
                // Who owns a name may talk to it too.
                "talk" | "own" => {
                    // One service of the system bus asks polkit itself.
                    let one = access == Access::SystemBus && !name.ends_with('*');
                    out.extend((covers(name, service) && !one).then_some(access));
                }
                _ => {
                    out.insert(Access::Unread);
                }
            }
        }
    }
    if out.contains(&Access::Files) {
        out.remove(&Access::FilesRead);
    }
    Some(out)
}

struct Words<'a> {
    /// Those that stand after each `!word` took its own away.
    on: BTreeSet<&'a str>,
    /// Each `if:NAME:CONDITION`, which no `!NAME` takes away. What holds the condition is not
    /// known here.
    maybe: BTreeSet<&'a str>,
}

impl<'a> Words<'a> {
    fn of(words: &'a [String]) -> Words<'a> {
        let (mut on, mut maybe) = (BTreeSet::<&str>::new(), BTreeSet::new());
        for word in words {
            if let Some(rest) = word.strip_prefix("if:") {
                maybe.insert(rest.split(':').next().unwrap_or(rest));
            } else if let Some(off) = word.strip_prefix('!') {
                on.remove(off);
            } else {
                on.insert(word);
            }
        }
        Words { on, maybe }
    }

    fn may(&self, word: &str) -> bool {
        self.on.contains(word) || self.maybe.contains(word)
    }

    fn known(&self, words: &[&str], out: &mut BTreeSet<Access>) {
        if self.on.union(&self.maybe).any(|w| !words.contains(w)) {
            out.insert(Access::Unread);
        }
    }
}

fn sockets(words: &[String], out: &mut BTreeSet<Access>) {
    let words = Words::of(words);
    // With the fallback a plain `x11` counts only where the app gets no Wayland.
    let x11 = match words.on.contains("fallback-x11") {
        true => !words.on.contains("wayland"),
        false => words.on.contains("x11"),
    };
    out.extend((x11 || words.maybe.contains("x11")).then_some(Access::Windows));
    out.extend(words.may("session-bus").then_some(Access::SessionBus));
    out.extend(words.may("system-bus").then_some(Access::SystemBus));
    let all = [
        "x11",
        "wayland",
        "pulseaudio",
        "session-bus",
        "system-bus",
        "fallback-x11",
        "ssh-auth",
        "pcsc",
        "cups",
        "gpg-agent",
        "inherit-wayland-socket",
    ];
    words.known(&all, out);
}

/// Whether the bus name `name`, or its `prefix.*`, takes in `service`.
fn covers(name: &str, service: &str) -> bool {
    let Some(prefix) = name.strip_suffix('*') else {
        return name == service;
    };
    prefix.is_empty() || format!("{service}.").starts_with(prefix)
}

/// Whoever writes there, or in a folder that holds it, starts programs outside the sandbox, or
/// changes what a Flatpak may do. Below the home folder.
const STARTS: [&str; 29] = [
    ".bash_aliases",
    ".bash_login",
    ".bash_logout",
    ".bash_profile",
    ".bashrc",
    ".config/autostart",
    ".config/environment.d",
    ".config/fish",
    ".config/reprise",
    ".config/systemd",
    ".local/bin",
    ".local/share/applications",
    ".local/share/dbus-1",
    ".local/share/flatpak",
    ".local/share/reprise",
    ".local/share/systemd",
    ".pam_environment",
    ".profile",
    ".ssh",
    ".var",
    ".xinitrc",
    ".xprofile",
    ".xsession",
    ".xsessionrc",
    ".zlogin",
    ".zprofile",
    ".zshenv",
    ".zshrc",
    "bin",
];

/// Sockets in the runtime folder that start programs, which a mount without write access does not
/// keep anyone from.
const SERVICES: [&str; 9] = [
    "bus",
    "containerd",
    "docker",
    "docker.sock",
    "libvirt",
    "podman",
    "screen",
    "screens",
    "systemd",
];

const USER_DIRS: [&str; 8] = [
    "xdg-desktop",
    "xdg-documents",
    "xdg-download",
    "xdg-music",
    "xdg-pictures",
    "xdg-public-share",
    "xdg-templates",
    "xdg-videos",
];

/// What the entry `word` of `filesystems` opens; `None` when that is narrow.
fn place(word: &str, home: &Path) -> Option<Access> {
    let (path, read) = path_and_mode(word);
    let parts: Vec<&str> = (path.split('/').enumerate())
        .filter(|(i, part)| *i == 0 || !matches!(*part, "" | "."))
        .map(|(_, part)| part)
        .collect();
    let unread = Some(Access::Unread);
    // Flatpak refuses both.
    if path.contains(char::is_control) || parts.contains(&"..") {
        return unread;
    }
    match (parts[0], &parts[1..]) {
        ("", []) => unread,
        ("", rest) => absolute(rest, home, read),
        ("host" | "host-root", []) => files(read),
        ("home" | "~", rest) => below_home(rest, read),
        ("xdg-config", rest) => below_home(&[&[".config"], rest].concat(), read),
        ("xdg-data", rest) => below_home(&[&[".local", "share"], rest].concat(), read),
        ("xdg-cache", rest) => below_home(&[&[".cache"], rest].concat(), read),
        ("xdg-run", rest) => service(rest),
        ("host-os" | "host-etc", []) => None,
        (dir, _) if USER_DIRS.contains(&dir) => None,
        _ => unread,
    }
}

/// `path:mode` without its backslashes, and whether it opens for reading alone.
fn path_and_mode(word: &str) -> (String, bool) {
    let mut path = String::new();
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => path.extend(chars.next()),
            ':' => return (path, chars.as_str() == "ro"),
            c => path.push(c),
        }
    }
    (path, false)
}

fn files(read: bool) -> Option<Access> {
    Some(if read {
        Access::FilesRead
    } else {
        Access::Files
    })
}

fn absolute(place: &[&str], home: &Path, read: bool) -> Option<Access> {
    let home: Vec<&str> = home.iter().skip(1).filter_map(|p| p.to_str()).collect();
    if home.starts_with(place) {
        return files(read);
    }
    match place {
        ["var"] => files(read),
        // Also the same folder by another name.
        ["home", rest @ ..] | ["var", "home", rest @ ..] => {
            below_home(rest.get(1..).unwrap_or_default(), read)
        }
        ["var", "lib"] | ["var", "lib", "flatpak", ..] => (!read).then_some(Access::Outside),
        ["run", "user", rest @ ..] | ["var", "run", "user", rest @ ..] => {
            service(rest.get(1..).unwrap_or_default())
        }
        ["run", "dbus", ..] | ["var", "run", "dbus", ..] => Some(Access::SystemBus),
        ["run", rest @ ..] | ["var", "run", rest @ ..] => service(rest),
        // tmux keeps its sockets there.
        ["tmp"] => Some(Access::Outside),
        ["tmp", name, ..] => name.starts_with("tmux-").then_some(Access::Outside),
        _ => None,
    }
}

fn below_home(place: &[&str], read: bool) -> Option<Access> {
    if place.is_empty() {
        return files(read);
    }
    let holds = |starts: &&str| (starts.split('/').zip(place)).all(|(a, b)| a == *b);
    (!read && STARTS.iter().any(holds)).then_some(Access::Outside)
}

fn service(place: &[&str]) -> Option<Access> {
    let starts = place.first().is_none_or(|name| SERVICES.contains(name));
    starts.then_some(Access::Outside)
}

/// Undoes what `flatpak` does to a text that it prints: a backslash is doubled, and what does not
/// print is written `\x1B`, `\u2028` or `\U000E0001`.
fn unescaped(printed: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = printed.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let digits = match chars.next()? {
            '\\' => {
                out.push('\\');
                continue;
            }
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => return None,
        };
        let code: String = chars.by_ref().take(digits).collect();
        out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
    }
    Some(out)
}

/// What GLib takes for a space, a line's end aside. Any other one is part of a name.
const SPACES: [char; 4] = [' ', '\t', '\r', '\x0c'];

type Groups = BTreeMap<String, BTreeMap<String, String>>;

/// As GLib reads it: a group may come again, and the last of two equal keys counts. `None` for a
/// line that GLib refuses the file over.
fn key_file(text: &str) -> Option<Groups> {
    let mut groups = Groups::new();
    let mut group: Option<String> = None;
    for line in text.split('\n') {
        let line = (line.strip_suffix('\r').unwrap_or(line)).trim_start_matches(SPACES);
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            let name = name.trim_end_matches([' ', '\t']).strip_suffix(']')?;
            groups.entry(name.into()).or_default();
            group = Some(name.into());
            continue;
        }
        let (key, value) = line.split_once('=')?;
        let keys = groups.get_mut(group.as_ref()?)?;
        let key = key.trim_end_matches(SPACES);
        keys.insert(key.into(), value.trim_start_matches(SPACES).into());
    }
    Some(groups)
}

/// A key's value as GLib reads a string; `None` for an escape that it refuses.
fn string(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { escape(chars.next()?)? } else { c });
    }
    Some(out)
}

fn list(value: &str) -> Option<Vec<String>> {
    let mut words = vec![String::new()];
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == ';' {
            words.push(String::new());
            continue;
        }
        let c = match c {
            '\\' => match chars.next()? {
                ';' => ';',
                c => escape(c)?,
            },
            c => c,
        };
        words.last_mut()?.push(c);
    }
    words.retain(|w| !w.is_empty());
    Some(words)
}

fn escape(c: char) -> Option<char> {
    Some(match c {
        's' => ' ',
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '\\' => '\\',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Access::*;

    /// What an app whose `metadata` follows its first group gets.
    fn gets(metadata: &str) -> Vec<Access> {
        let text = format!("[Application]\nname=a.b.C\n{metadata}\n");
        let gets = gained(None, Some(&text), Path::new("/home/ann"));
        gets.into_iter().collect()
    }

    #[test]
    fn what_undoes_the_sandbox_is_told() {
        for (metadata, want) in [
            ("[Context]\ndevices=all;", &[Devices][..]),
            ("[Context]\ndevices=dri;input;", &[]),
            ("[Context]\ndevices=all;!all;", &[]),
            ("[Context]\ndevices=if:all:has-usb-device;", &[Devices]),
            ("[Context]\ndevices=if:all:true;!all;", &[Devices]),
            ("[Context]\nsockets=if:session-bus:true;", &[SessionBus]),
            (
                "[Context]\nsockets=wayland;fallback-x11;if:x11:true;",
                &[Windows],
            ),
            (
                "[Context]\nsockets=session-bus;system-bus;",
                &[SessionBus, SystemBus],
            ),
            ("[Context]\nsockets=x11;wayland;", &[Windows]),
            ("[Context]\nsockets=x11;wayland;fallback-x11;", &[]),
            (
                "[Context]\nsockets=wayland;fallback-x11;!wayland;",
                &[Windows],
            ),
            ("[Context]\nshared=network;ipc;\nfeatures=devel;", &[]),
            (
                "[Session Bus Policy]\norg.freedesktop.Flatpak=talk",
                &[Outside],
            ),
            (
                "[Session Bus Policy]\norg.freedesktop.Flatpak=own",
                &[Outside],
            ),
            (
                "[Session Bus Policy]\norg.freedesktop.systemd1=talk",
                &[Outside],
            ),
            ("[Session Bus Policy]\norg.freedesktop.*=talk", &[Outside]),
            ("[Session Bus Policy]\norg.freedesktop.Flatpak=see", &[]),
            (
                "[Session Bus Policy]\norg.freedesktop.FlatpakX=own\norg.gnome.*=talk",
                &[],
            ),
            ("[System Bus Policy]\norg.freedesktop.systemd1=talk", &[]),
            ("[System Bus Policy]\norg.freedesktop.*=talk", &[SystemBus]),
        ] {
            assert_eq!(gets(metadata), want, "{metadata}");
        }
    }

    #[test]
    fn a_place_reads_as_the_folder_that_flatpak_opens_for_it() {
        for (places, want) in [
            (
                "home host host-root ~ home/. host/. ~/. ~// h\\\\\\\\ome /home /home/ann",
                &[Files][..],
            ),
            (
                "/home/ /home/./ann/ /var/home/ann /var ~:rw home:create home:odd",
                &[Files],
            ),
            ("home:ro host:ro ~/.:ro /home/ann:ro", &[FilesRead]),
            (
                "~/.bashrc ~/.bash_aliases ~/.config xdg-config xdg-config/autostart ~/.local xdg-data",
                &[Outside],
            ),
            (
                "xdg-data/flatpak/overrides:create xdg-data/applications/x ~/.var/app",
                &[Outside],
            ),
            (
                "/home/ann/.config/./systemd/user /home/bob/.ssh /var/lib/flatpak",
                &[Outside],
            ),
            (
                "xdg-run/docker.sock:ro /run/docker.sock /var/run/podman /run/user/1000",
                &[Outside],
            ),
            ("xdg-run/systemd/private:ro xdg-run", &[Outside]),
            (
                "/run/libvirt xdg-run/libvirt:ro /var/run/libvirt/libvirt-sock /run/screens",
                &[Outside],
            ),
            ("/tmp /tmp/ /tmp:ro /tmp/tmux-1000/default", &[Outside]),
            ("/run/dbus:ro", &[SystemBus]),
            ("~/../ann / /a/.. odd xdg-odd/x ./home host/x", &[Unread]),
            (
                "xdg-download xdg-desktop/x:ro host-os:ro host-etc !home !host:reset",
                &[],
            ),
            (
                "~/Games ~/.config/kdeglobals ~/.config:ro xdg-config/gtk-3.0 ~/.bashrc:ro",
                &[],
            ),
            (
                "/media /run/media /mnt /opt /tmp/.X11-unix xdg-run/pipewire-0 xdg-cache",
                &[],
            ),
        ] {
            for place in places.split(' ') {
                let metadata = format!("[Context]\nfilesystems={place};");
                assert_eq!(gets(&metadata), want, "{place}");
            }
        }
    }

    #[test]
    fn nothing_in_the_file_hides_access() {
        for (metadata, want) in [
            ("[Context]\nshared=a\\\\nb;\nfilesystems=host;", Files),
            (
                "[Context]\nfilesystems=xdg-music;\n[X]\na=b\n[Context]\nfilesystems=host;",
                Files,
            ),
            ("[Context]\ndevices=all;\ndevices=odd\\\\sword;", Unread),
            ("  [Context]  \n  devices = all", Devices),
            ("[Context]\nsockets=x11\\\\qy;", Unread),
            ("[Context]\nsockets=teleport;", Unread),
            ("[Context]\ndoors=all;", Unread),
            ("[Session Bus Policy]\na.b=rule", Unread),
            ("not a key", Unread),
            ("[Context]\u{a0}\nfilesystems=host;", Unread),
            ("[Context]\ndevices=dri\\q;", Unread),
        ] {
            assert_eq!(gets(metadata), [want], "{metadata}");
        }
        for key in ["filesystems\u{a0}", "\u{a0}filesystems"] {
            let metadata = format!("[Context]\nfilesystems=host;\n{key}=xdg-music;");
            assert_eq!(gets(&metadata), [Unread, Files], "{key:?} is another key");
        }
    }

    #[test]
    fn an_update_tells_only_what_the_installed_app_had_not() {
        let app = |context: &str| format!("[Application]\nname=a.b.C\n[Context]\n{context}\n");
        let home = Path::new("/home/ann");
        let (narrow, files) = (app("shared=ipc;"), app("filesystems=home;"));
        let read = app("filesystems=home:ro;");
        let odd = app("doors=all;");
        for (old, new, want) in [
            (Some(&narrow), Some(&files), &[Files][..]),
            (Some(&files), Some(&files), &[]),
            (Some(&files), Some(&read), &[]),
            (Some(&read), Some(&files), &[Files]),
            (Some(&odd), Some(&odd), &[]),
            (Some(&narrow), Some(&odd), &[Unread]),
            (Some(&files), None, &[Unread]),
            (None, Some(&files), &[Files]),
        ] {
            let (old, new) = (old.map(String::as_str), new.map(String::as_str));
            let gets: Vec<_> = gained(old, new, home).into_iter().collect();
            assert_eq!(gets, want, "{old:?} to {new:?}");
        }
        let runtime = "[Runtime]\nname=a.b.P\n[Context]\nfilesystems=host;\n";
        assert_eq!(gained(None, Some(runtime), home), BTreeSet::new());
        assert_eq!(gained(None, Some(""), home), [Unread].into());
    }

    #[test]
    fn metadata_that_flatpak_prints_is_read() {
        // Of flatpak 1.16.1's test app, a tab written as `info --show-metadata` does.
        let hello = "[Application]\nname=org.test.Hello\n\
            runtime=org.test.Platform/x86_64/master\nsdk=org.test.Platform/x86_64/master\n\
            [Environment]\nA=x\\x09y\n[Extension org.test.Hello.Locale]\n\
            directory=share/runtime/locale\nautodelete=true\nlocale-subset=true\n";
        assert_eq!(
            gained(None, Some(hello), Path::new("/home/ann")),
            BTreeSet::new()
        );
    }
}
