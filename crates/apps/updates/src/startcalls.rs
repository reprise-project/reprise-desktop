//! What the settings of this computer and of its packages call without anybody starting it: as the
//! computer starts or somebody signs in, by the clock, for a device, over D-Bus or when packages
//! change. A package that holds such a command must stay, though no other package names it. One with
//! a program in Start can go, and its question names the settings.

use std::collections::{BTreeSet, HashMap};
use std::io::{ErrorKind, Read};
use std::path::Path;

use crate::programs::command;

/// How the files of a place name the commands they call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// Shell, or a list: any word may be a command.
    Words,
    /// Units, D-Bus services, hooks and desktop entries: by path, or by name in an `Exec...` or
    /// `TryExec` line.
    Exec,
    /// udev's rules: by path, or by name in what a shell runs. udev looks for any other name in a
    /// folder of its own.
    Rules,
}
use Form::{Exec, Rules, Words};

/// The files and folders below the root that are read, those for the boot image among them.
const PLACES: [(&str, Form); 39] = [
    ("etc/fstab", Words),
    ("etc/crypttab", Words),
    ("etc/greetd", Words),
    ("etc/pam.d", Words),
    ("etc/systemd/system", Exec),
    ("etc/systemd/user", Exec),
    ("etc/udev/rules.d", Rules),
    ("etc/profile", Words),
    ("etc/profile.d", Words),
    ("etc/xdg/autostart", Exec),
    ("etc/crontab", Words),
    ("etc/cron.d", Words),
    ("etc/cron.hourly", Words),
    ("etc/cron.daily", Words),
    ("etc/cron.weekly", Words),
    ("etc/cron.monthly", Words),
    ("etc/cron.yearly", Words),
    ("etc/pacman.d/hooks", Exec),
    ("etc/apt/apt.conf.d", Words),
    ("etc/NetworkManager/dispatcher.d", Words),
    ("usr/lib/udev/rules.d", Rules),
    ("usr/lib/systemd/system", Exec),
    ("usr/lib/systemd/user", Exec),
    ("usr/lib/NetworkManager/dispatcher.d", Words),
    ("usr/share/dbus-1/services", Exec),
    ("usr/share/dbus-1/system-services", Exec),
    ("usr/share/libalpm/hooks", Exec),
    ("etc/dracut.conf", Words),
    ("etc/dracut.conf.d", Words),
    ("etc/initcpio", Words),
    ("etc/initramfs-tools", Words),
    ("etc/kernel", Words),
    ("etc/mkinitcpio.conf", Words),
    ("etc/mkinitcpio.conf.d", Words),
    ("usr/lib/dracut", Words),
    ("usr/lib/initcpio", Words),
    ("usr/lib/kernel/install.d", Words),
    ("usr/share/initramfs-tools", Words),
    ("usr/lib/systemd/profile.d", Words),
];

/// Only root reads this one on most computers. It names keys and devices, and a command only as
/// Debian's `keyscript=`, so nothing says that it could not be read.
const PRIVATE: &str = "etc/crypttab";

/// The most that is read: of one file in bytes, of one place in files and folders, and folders deep.
const FILE_MAX: u64 = 256 << 10;
const ITEMS_MAX: usize = 2000;
const DEPTH_MAX: usize = 4;

/// Whether `at`, which a link in `/etc` leads to, comes with a package or is the empty file that
/// turns a unit off: no setting of this computer's own.
fn is_packaged(at: &Path) -> bool {
    ["/usr", "/lib", "/dev/null"]
        .iter()
        .any(|p| at.starts_with(p))
        && !at.starts_with("/usr/local")
}

#[derive(Debug, Default)]
pub struct Called {
    /// The files that were read, by their paths.
    files: Vec<String>,
    /// Which of the files each word is in.
    words: HashMap<String, Vec<usize>>,
    /// The places that could not be read whole, but for [`PRIVATE`].
    pub unread: Vec<String>,
}

impl Called {
    /// Reads the settings below `root`.
    pub fn read(root: &Path) -> Called {
        let mut called = Called::default();
        let root = root.canonicalize().unwrap_or_else(|_| root.into());
        for (place, form) in PLACES {
            let mut left = ITEMS_MAX;
            let whole = called.take(&root.join(place), &root, (place, form), 0, &mut left);
            if !whole && place != PRIVATE {
                called.unread.push(format!("/{place}"));
            }
        }
        called
    }

    /// The settings other than the package's own that call one of its `files` (`usr/bin/x`): by its
    /// path, also the one it has without a merged `/usr`, and a command by its name or as the type
    /// of a drive too.
    pub fn naming(&self, files: &[String]) -> BTreeSet<&str> {
        let spelled = |file: &String| {
            let mut words = vec![format!("/{file}")];
            words.extend(file.strip_prefix("usr/").map(|f| format!("/{f}")));
            for before in ["", "/usr/sbin/", "/sbin/", "fuse."] {
                words.extend(command(file).map(|c| format!("{before}{c}")));
            }
            words
        };
        let own = |at: &str| files.iter().any(|f| at.strip_prefix('/') == Some(f));
        (files.iter().flat_map(spelled))
            .filter_map(|word| self.words.get(&word))
            .flatten()
            .map(|&i| self.files[i].as_str())
            .filter(|at| !own(at))
            .collect()
    }

    /// Takes the words of `path` in `place`, a file or a folder of them; false when some could not be
    /// read. What a link in `/etc` leads to in a package is left to the places of packages.
    fn take(
        &mut self,
        path: &Path,
        root: &Path,
        place: (&str, Form),
        depth: usize,
        left: &mut usize,
    ) -> bool {
        if *left == 0 || depth > DEPTH_MAX {
            return false;
        }
        *left -= 1;
        let real = match path.canonicalize() {
            Ok(real) => real,
            Err(e) => return e.kind() == ErrorKind::NotFound,
        };
        let at = match real.strip_prefix(root) {
            Ok(below) => Path::new("/").join(below),
            Err(_) => real.clone(),
        };
        if at == Path::new("/dev/null") || place.0.starts_with("etc/") && !at.starts_with("/etc") {
            return is_packaged(&at);
        }
        if real.is_dir() {
            let Ok(items) = std::fs::read_dir(&real) else {
                return false;
            };
            // Every one is looked at, also after one that can't be read.
            let mut whole = true;
            for item in items {
                whole &= item.is_ok_and(|i| self.take(&i.path(), root, place, depth + 1, left));
            }
            return whole;
        }
        if at
            .file_name()
            .is_some_and(|n| n.as_encoded_bytes().starts_with(b"README"))
        {
            return true;
        }
        let mut text = Vec::new();
        let read = real.is_file()
            && std::fs::File::open(&real)
                .and_then(|f| f.take(FILE_MAX + 1).read_to_end(&mut text))
                .is_ok();
        // A program beside the hooks that call it, as the boot image's busybox.
        if text.starts_with(b"\x7fELF") {
            return true;
        }
        let file = self.files.len();
        self.files.push(at.to_string_lossy().into_owned());
        for word in words(&String::from_utf8_lossy(&text), place.1) {
            let files = self.words.entry(word).or_default();
            if files.last() != Some(&file) {
                files.push(file);
            }
        }
        read && text.len() as u64 <= FILE_MAX
    }
}

/// Whether `line` is a comment, but for the one that names a script's interpreter.
fn is_remark(line: &str) -> bool {
    let start = line.trim_start();
    start.starts_with("//") || start.starts_with('#') && !line.starts_with("#!")
}

/// The lines of `text` without its comments, each with those that a `\` at its end continues it by.
fn whole_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut goes_on = false;
    for line in text.lines().filter(|l| !is_remark(l)) {
        let part = line.strip_suffix('\\');
        let (more, line) = (part.is_some(), part.unwrap_or(line));
        match lines.last_mut() {
            Some(last) if goes_on => *last += &format!(" {line}"),
            _ => lines.push(line.into()),
        }
        goes_on = more;
    }
    lines
}

impl Form {
    /// What of `line` may call a command by its name.
    fn by_name(self, line: &str) -> String {
        match self {
            Words => line.into(),
            Exec => (line.split_once('='))
                .filter(|(key, _)| key.starts_with("Exec") || key.trim_end() == "TryExec")
                .map_or(String::new(), |(_, value)| value.into()),
            Rules => (line.replace("\\\"", " ").split('"'))
                .filter(|value| value.contains("sh -c"))
                .collect(),
        }
    }
}

/// The words of a settings file that may call a command: a path, the type of a drive, or a name
/// where `form` has one.
fn words(text: &str, form: Form) -> Vec<String> {
    let by_path = |w: &&str| w.starts_with('/') || w.starts_with("fuse.");
    let mut out = Vec::new();
    for line in whole_lines(text) {
        out.extend(split(&line).filter(by_path).map(String::from));
        out.extend(split(&form.by_name(&line)).map(String::from));
    }
    out
}

/// The words of `line`. A path is one word; the signs systemd allows before a command are dropped.
fn split(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_alphanumeric() || "/._+-@".contains(c)))
        .map(|w| match w.starts_with("--") {
            true => w,
            false => w.trim_start_matches(['-', '+', '@']),
        })
        .map(|w| w.trim_end_matches('.'))
        .filter(|w| !w.is_empty())
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    use super::*;

    /// A root in the test's own folder with these files.
    pub fn root(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("reprise-root-{name}-{}", std::process::id()));
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn names(called: &Called, command: &str) -> bool {
        !called.naming(&[format!("usr/bin/{command}")]).is_empty()
    }

    #[test]
    fn a_command_that_a_setting_of_the_system_calls_is_known() {
        let dir = root(
            "called",
            &[
                (
                    "etc/fstab",
                    "# duf is only a remark\n/src /dst fuse.bindfs defaults 0 0\n\
                     sshfs#me@host:/x /mnt/x fuse defaults 0 0\n",
                ),
                (
                    "etc/greetd/config.toml",
                    "[default_session]\ncommand = \"cage -s -- gtkgreet\"\n",
                ),
                (
                    "etc/systemd/system/mine.service.d/start.conf",
                    "[Service]\nExecStart=\nExecStart=-/usr/bin/hexyl --plain /x\n",
                ),
                (
                    "etc/udev/rules.d/9.rules",
                    "ACTION==\"add\", RUN+=\"/bin/pv %k\"\n",
                ),
                (
                    "etc/pam.d/login",
                    "auth optional pam_exec.so /usr/bin/told\n",
                ),
                ("etc/profile.d/x.sh", "eval \"$(starship init bash)\"\n"),
                ("etc/greetd/start.sh", "#!/usr/bin/dash\n #!tilix\n"),
                ("etc/hosts", "tmux\n"),
                (
                    "usr/lib/udev/rules.d/69-disk.rules",
                    "ACTION==\"add\", RUN+=\"/usr/bin/hdparm -B 254 /dev/%k\"\n",
                ),
                (
                    "usr/lib/NetworkManager/dispatcher.d/no-wait.d/x",
                    "#!/bin/sh\nethtool -s \"$1\" wol g\n",
                ),
                (
                    "usr/lib/systemd/user/x.service",
                    "[Unit]\nDescription=Shows progress\n[Service]\nExecStart=foot --server\n",
                ),
                (
                    "usr/share/dbus-1/services/x.service",
                    "[D-BUS Service]\nName=mako\nExec=/usr/bin/dunst\n",
                ),
                (
                    "etc/xdg/autostart/x.desktop",
                    "[Desktop Entry]\nName[de]=wev\nComment = Runs grim\nExec=slurp\n",
                ),
                ("etc/cron.daily/x", "#!/bin/sh\nfstrim -a\n"),
                (
                    "usr/share/libalpm/hooks/x.hook",
                    "[Action]\nDescription = Counts with wc\nExec = /usr/bin/fc-cache -s\n",
                ),
                (
                    "etc/apt/apt.conf.d/50x",
                    "// uses jq\nDPkg::Post-Invoke {\"needrestart\";};\n",
                ),
            ],
        );
        let called = Called::read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        for command in [
            "bindfs",
            "sshfs",
            "cage",
            "gtkgreet",
            "hexyl",
            "pv",
            "told",
            "starship",
            "dash",
            "hdparm",
            "ethtool",
            "foot",
            "dunst",
            "slurp",
            "fstrim",
            "fc-cache",
            "needrestart",
        ] {
            assert!(names(&called, command), "{command}");
        }
        for command in [
            "duf", "tmux", "plain", "hex", "greetd", "tilix", "progress", "mako", "wev", "grim",
            "wc", "jq",
        ] {
            assert!(!names(&called, command), "{command}");
        }
        assert_eq!(called.unread, [""; 0]);
    }

    #[test]
    fn a_word_that_calls_nothing_hides_no_command() {
        let dir = root(
            "nothing",
            &[
                (
                    "usr/lib/udev/rules.d/80-udisks2.rules",
                    "KERNEL==\"fd*\", ENV{ID_DRIVE_FLOPPY}=\"1\"\n\
                     KERNEL==\"sd*[!0-9]|sr*\", SUBSYSTEMS==\"scsi\", IMPORT{program}=\"ata_id $devnode\"\n\
                     SUBSYSTEMS==\"acpi\", ENV{ID_BUS}==\"\", ENV{ID_BUS}=\"acpi\"\n\
                     KERNEL==\"sd*\", PROGRAM=\"/bin/sh -c 'ethtool -i $$1 | sed -n \\\"p\\\" | cut -c1'\"\n\
                     ACTION==\"add\", \\\n    RUN+=\"/usr/bin/hdparm -B 254 /dev/%k\"\n",
                ),
                (
                    "usr/lib/systemd/system/x.service",
                    "[Service]\nSystemCallFilter=~@resources @privileged\n\
                     ExecStart=/bin/sh -c \\\n# grim\n    \"foot | \\\n    slurp\"\nType=notify\n",
                ),
                ("usr/lib/systemd/system/x.mount", "Type=fuse.bindfs\n"),
                ("usr/lib/udev/rules.d/README", "See /usr/bin/duf\n"),
            ],
        );
        let called = Called::read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        for command in [
            "fd",
            "sd",
            "acpi",
            "ata_id",
            "resources",
            "grim",
            "notify",
            "duf",
        ] {
            assert!(!names(&called, command), "{command}");
        }
        for command in ["ethtool", "cut", "hdparm", "foot", "slurp", "bindfs"] {
            assert!(names(&called, command), "{command}");
        }
    }

    #[test]
    fn a_hook_for_the_boot_image_calls_its_commands() {
        let hooks = [
            "etc/initcpio/post/sign",
            "etc/mkinitcpio.conf",
            "etc/kernel/postinst.d/sign",
            "etc/initramfs-tools/hooks/sign",
            "etc/dracut.conf.d/sign.conf",
            "usr/lib/initcpio/install/sign",
            "usr/lib/kernel/install.d/90-sign.install",
            "usr/share/initramfs-tools/scripts/local-top/sign",
            "usr/lib/dracut/modules.d/90sign/module-setup.sh",
            "usr/lib/systemd/profile.d/sign.sh",
        ];
        for hook in hooks {
            let text = "#!/usr/bin/env bash\n[[ -n $1 ]] || exit 0\nsbsign --key db.key \"$1\"\n";
            let dir = root("image", &[(hook, text)]);
            let called = Called::read(&dir);
            std::fs::remove_dir_all(&dir).unwrap();
            let sbsign = "usr/bin/sbsign".to_string();
            let naming = called.naming(std::slice::from_ref(&sbsign));
            assert_eq!(naming, [&*format!("/{hook}")].into());
            assert!(called.naming(&[sbsign, hook.into()]).is_empty(), "its own");
        }
    }

    #[test]
    fn a_packages_own_files_do_not_count() {
        let rule = "usr/lib/udev/rules.d/60-disk.rules";
        let dir = root("own", &[(rule, "RUN+=\"/usr/bin/hdparm\"\n")]);
        let called = Called::read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let hdparm = "usr/bin/hdparm".to_string();
        let naming = called.naming(std::slice::from_ref(&hdparm));
        assert_eq!(naming, [&*format!("/{rule}")].into());
        assert!(called.naming(&[hdparm, rule.into()]).is_empty());
    }

    #[test]
    fn a_setting_that_cannot_be_read_whole_is_told() {
        let dir = root(
            "unread",
            &[
                ("etc/fstab", &"x ".repeat(FILE_MAX as usize)),
                ("etc/profile", "hexyl\n"),
                (
                    "usr/lib/initcpio/busybox",
                    &format!("\x7fELF{}", "x ".repeat(FILE_MAX as usize)),
                ),
                ("mine/greeter.toml", "gtkgreet\n"),
                ("etc/pam.d/a/b/c/d/e/f", "deep\n"),
            ],
        );
        let etc = dir.join("etc");
        let link = |to: &str, at: &str| {
            std::fs::create_dir_all(etc.join(at).parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(to, etc.join(at)).unwrap();
        };
        link("../../mine/greeter.toml", "greetd/config.toml");
        link("/dev/null", "systemd/system/masked.service");
        link("/usr/bin/env", "systemd/system/packaged.service");
        link("nowhere", "systemd/system/gone.service");
        link("../profile", "profile.d/again.sh");
        let called = Called::read(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(called.unread, ["/etc/fstab", "/etc/greetd", "/etc/pam.d"]);
        assert!(names(&called, "hexyl") && !names(&called, "gtkgreet"));
    }
}
