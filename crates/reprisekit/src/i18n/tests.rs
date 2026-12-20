use super::*;

fn lang(s: &str) -> LanguageIdentifier {
    s.parse().unwrap()
}

fn env_of<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |n| {
        vars.iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.to_string())
    }
}

const EN: &str = "
greeting = Hello, { $name }
file-menu = &File
cores = { $n ->
    [one] { $n } core
   *[other] { $n } cores
}
memory = { NUMBER($kb) } KB
ghz = up to { NUMBER($ghz, minimumFractionDigits: 2, maximumFractionDigits: 2) } GHz
";

const DE: &str = "
file-menu = &Datei
cores = { $n ->
    [one] { $n } Kern
   *[other] { $n } Kerne
}
broken = { $missing
";

#[test]
fn a_translation_wins_and_a_missing_id_falls_back_to_english() {
    let c = Catalog::from_texts(&[(lang("de"), DE), (lang("en"), EN)]);
    assert_eq!(c.tr_args("file-menu", &[]), "&Datei", "the & survives");
    assert_eq!(c.tr_args("greeting", &[("name", "Jo".into())]), "Hello, Jo");
    assert_eq!(c.tr_args("no-such-id", &[]), "no-such-id");
}

/// A message words a locale's text when the bundle answering it speaks that locale's language:
/// a fallen-through English id does not word a German date.
#[test]
fn a_message_words_in_the_language_of_the_bundle_that_answers_it() {
    let c = Catalog::from_texts(&[(lang("de"), DE), (lang("en"), EN)]);
    assert!(c.words_in("file-menu", "de_AT.UTF-8"));
    assert!(!c.words_in("file-menu", "en_US.UTF-8"));
    assert!(!c.words_in("greeting", "de_DE.UTF-8"), "English fills in");
    assert!(c.words_in("greeting", "en_GB.UTF-8"));
    assert!(c.words_in("greeting", "C.UTF-8"), "C writes English");
    assert!(!c.words_in("no-such-id", "en_US.UTF-8"));
}

#[test]
fn plurals_follow_the_language_and_no_isolation_marks_are_added() {
    let c = Catalog::from_texts(&[(lang("de"), DE), (lang("en"), EN)]);
    assert_eq!(c.tr_args("cores", &[("n", 1.into())]), "1 Kern");
    assert_eq!(c.tr_args("cores", &[("n", 14.into())]), "14 Kerne");
    let en = Catalog::english(EN);
    assert_eq!(en.tr_args("cores", &[("n", 1.into())]), "1 core");
}

#[test]
fn numbers_group_and_take_their_fraction_digits() {
    let en = Separators {
        group: ",".into(),
        decimal: ".".into(),
    };
    let de = Separators {
        group: ".".into(),
        decimal: ",".into(),
    };
    let opts = FluentNumberOptions::default();
    assert_eq!(format_number(16_777_216.0, &opts, &en), "16,777,216");
    assert_eq!(format_number(16_777_216.0, &opts, &de), "16.777.216");
    assert_eq!(format_number(999.0, &opts, &en), "999");
    assert_eq!(format_number(-1234.5, &opts, &en), "-1,234.5");
    let two = FluentNumberOptions {
        minimum_fraction_digits: Some(2),
        maximum_fraction_digits: Some(2),
        ..Default::default()
    };
    assert_eq!(format_number(4.9, &two, &de), "4,90");
    let flat = FluentNumberOptions {
        use_grouping: false,
        ..Default::default()
    };
    assert_eq!(format_number(2026.0, &flat, &en), "2026");
}

#[test]
fn number_placeables_use_reprisekits_english_separators() {
    let c = Catalog::english(EN);
    assert_eq!(
        c.tr_args("memory", &[("kb", 16_384_000u64.into())]),
        "16,384,000 KB"
    );
    assert_eq!(c.tr_args("ghz", &[("ghz", 4.9.into())]), "up to 4.90 GHz");
}

#[test]
fn sizes_keep_three_figures_rounded_up() {
    assert_eq!(short_size(1), "1 byte");
    assert_eq!(short_size(512), "512 bytes");
    assert_eq!(short_size(1024), "1.00 KB");
    assert_eq!(short_size(1260), "1.24 KB");
    assert_eq!(short_size(12_900_000), "12.4 MB");
    assert_eq!(short_size(1_280_000_000), "1.20 GB");
    assert_eq!(short_size(1_048_064), "1.00 MB", "1023.5 KB goes up a unit");
}

#[test]
fn floor_sizes_keep_three_figures_cut() {
    assert_eq!(short_size_floor(512), "512 bytes");
    assert_eq!(short_size_floor(1260), "1.23 KB");
    assert_eq!(short_size_floor(12_900_000), "12.3 MB");
    assert_eq!(short_size_floor(1_280_000_000), "1.19 GB");
    let free = 1_073_322_393;
    assert_eq!(short_size_floor(free), "0.99 GB", "1023.6 MB free");
    assert_eq!(short_size(free), "1.00 GB", "1023.6 MB as an item's size");
}

#[test]
fn short_sizes_in_whole_kb_read_as_the_size_column() {
    for bytes in [102_400, 760_320, 760_321, 1_022_976] {
        assert_eq!(
            short_size(bytes),
            crate::controls::shellview::size_text(bytes),
            "{bytes} bytes"
        );
    }
}

#[test]
fn numbers_follow_lc_numeric_then_lang() {
    let got = numeric_locale(env_of(&[
        ("LC_NUMERIC", "hu_HU.UTF-8"),
        ("LANG", "en_US.UTF-8"),
    ]));
    assert_eq!(got.as_deref(), Some("hu_HU.UTF-8"));
    let got = numeric_locale(env_of(&[
        ("LC_ALL", "de_DE.UTF-8"),
        ("LC_NUMERIC", "hu_HU.UTF-8"),
    ]));
    assert_eq!(got.as_deref(), Some("de_DE.UTF-8"));
    assert_eq!(
        numeric_locale(env_of(&[("LANG", "en_US.UTF-8")])).as_deref(),
        Some("en_US.UTF-8")
    );
    assert_eq!(numeric_locale(env_of(&[])), None);
}

#[test]
fn the_c_locale_and_an_unknown_one_leave_the_separators_to_the_strings() {
    assert_eq!(locale_separators("C.UTF-8"), None);
    assert_eq!(locale_separators("POSIX"), None);
    assert_eq!(locale_separators("xx_NOWHERE.UTF-8"), None);
}

#[test]
fn an_installed_locale_gives_its_own_separators() {
    // Runs only where hu_HU is installed.
    let Some(hu) = locale_separators("hu_HU.UTF-8") else {
        return;
    };
    assert_eq!(hu.decimal, ",");
    assert_ne!(hu.group, ",");
    if let Some(en) = locale_separators("en_US.UTF-8") {
        assert_eq!((en.group.as_str(), en.decimal.as_str()), (",", "."));
    }
}

#[test]
fn a_number_in_the_separator_strings_formats_without_the_separators() {
    let c = Catalog::english(
        "number-group-separator = { 1000 }\nnumber-decimal-separator = { \"\\u202F\" }",
    );
    let Separators { group, decimal } = separators_from(|| {
        [
            c.tr_args("number-group-separator", &[]),
            c.tr_args("number-decimal-separator", &[]),
        ]
    });
    assert_eq!(group, "1000");
    assert_eq!(decimal, "\u{202F}");
}

#[test]
fn a_translation_that_fails_to_format_falls_back_to_english() {
    let c = Catalog::from_texts(&[
        (lang("de"), "greeting = Hallo, { $nobody }"),
        (lang("en"), EN),
    ]);
    assert_eq!(c.tr_args("greeting", &[("name", "Jo".into())]), "Hello, Jo");
}

#[test]
fn the_locale_comes_from_language_then_the_message_locale() {
    let got = requested(env_of(&[("LANGUAGE", "fr:de"), ("LANG", "pt_BR.UTF-8")]));
    assert_eq!(got, [lang("fr"), lang("de"), lang("pt-BR")]);
    let got = requested(env_of(&[
        ("LC_MESSAGES", "de_AT@euro"),
        ("LANG", "en_US.UTF-8"),
    ]));
    assert_eq!(got, [lang("de-AT")]);
    let got = requested(env_of(&[("LC_ALL", "C.UTF-8"), ("LANGUAGE", "de")]));
    assert_eq!(got, [lang("en")], "a C locale silences LANGUAGE");
    assert!(requested(env_of(&[])).is_empty());
}

#[test]
fn a_script_modifier_becomes_the_script() {
    let got = requested(env_of(&[
        ("LANGUAGE", "sr@latin:uz_UZ@cyrillic"),
        ("LANG", "sr_RS.UTF-8@latin"),
    ]));
    assert_eq!(
        got,
        [lang("sr-Latn"), lang("uz-Cyrl-UZ"), lang("sr-Latn-RS")]
    );
    let installed = [lang("sr-Latn")];
    let picked = negotiate(&got[2..], |l| installed.contains(l));
    assert_eq!(
        picked,
        [lang("sr-Latn")],
        "sr_RS@latin reaches an installed sr-Latn"
    );
}

#[test]
fn the_message_locales_keep_their_country_and_modifier() {
    let got = requested_locales(env_of(&[
        ("LANGUAGE", "sr@latin::de"),
        ("LC_MESSAGES", "de_AT.UTF-8@euro"),
    ]));
    assert_eq!(got, ["sr@latin", "de", "de_AT.UTF-8@euro"]);
    let got = requested_locales(env_of(&[("LANG", "POSIX"), ("LANGUAGE", "de")]));
    assert_eq!(got, ["POSIX"], "a POSIX locale silences LANGUAGE");
    assert!(requested_locales(env_of(&[])).is_empty());
}

#[test]
fn installed_files_load_for_the_negotiated_language_user_dir_first() {
    let root = std::env::temp_dir().join(format!("reprise-i18n-{}", std::process::id()));
    let user = root.join("user");
    let system = root.join("system");
    for (dir, text) in [(&user, "file-menu = &Benutzer\n"), (&system, DE)] {
        std::fs::create_dir_all(dir.join("de")).unwrap();
        std::fs::write(dir.join("de/demo.ftl"), text).unwrap();
    }
    std::fs::create_dir_all(system.join("fr")).unwrap();
    std::fs::write(system.join("fr/other.ftl"), "file-menu = &Fichier\n").unwrap();
    let dirs = [user, system];

    let c = Catalog::load("demo", EN, &[lang("de-DE")], &dirs);
    assert_eq!(c.tr_args("file-menu", &[]), "&Benutzer");
    assert_eq!(c.tr_args("cores", &[("n", 2.into())]), "2 Kerne");
    let c = Catalog::load("demo", EN, &[lang("fr")], &dirs);
    assert_eq!(c.tr_args("file-menu", &[]), "&File", "fr has no demo.ftl");
    std::fs::remove_dir_all(&root).unwrap();
}

/// Stand-ins for locale dirs on a network mount that stopped answering: [`domain_files`] waits
/// on one until it is let go.
pub(super) mod dead {
    use std::path::{Path, PathBuf};
    use std::sync::{Condvar, Mutex};

    static DEAD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static ANSWERED: Condvar = Condvar::new();

    pub fn stop(dir: &Path) {
        DEAD.lock().unwrap().push(dir.to_path_buf());
    }

    pub fn resume(dir: &Path) {
        DEAD.lock().unwrap().retain(|d| d != dir);
        ANSWERED.notify_all();
    }

    pub fn stall(dir: &Path) {
        let mut dead = DEAD.lock().unwrap();
        while dead.iter().any(|d| d == dir) {
            dead = ANSWERED.wait(dead).unwrap();
        }
    }
}

#[test]
fn a_locale_dir_that_does_not_answer_is_left_out_after_the_wait() {
    let root = std::env::temp_dir().join(format!("reprise-i18n-dead-{}", std::process::id()));
    let (user, system) = (root.join("user"), root.join("system"));
    for (dir, text) in [(&user, "file-menu = &Benutzer\n"), (&system, DE)] {
        std::fs::create_dir_all(dir.join("de")).unwrap();
        std::fs::write(dir.join("de/demo.ftl"), text).unwrap();
    }
    dead::stop(&user);
    let dirs = [user.clone(), system];
    let user_dir = user.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let worker = reprisexdg::worker::Worker::new("test");
        let waited = |d: &Path| (d == user_dir).then_some((&worker, Duration::from_millis(50)));
        let c = Catalog::load_from("demo", EN, &[lang("de")], &dirs, waited);
        tx.send(c.tr_args("file-menu", &[]))
    });
    let shown = rx.recv_timeout(Duration::from_secs(30));
    dead::resume(&user);
    assert_eq!(
        shown.as_deref(),
        Ok("&Datei"),
        "the system translation loads without the user's"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn only_a_locale_dir_under_home_is_read_against_the_wait() {
    assert!(home_wait(Path::new("/usr/share/reprise/locale")).is_none());
    if let Some(data) = reprisexdg::data_home() {
        assert!(home_wait(&data.join("reprise/locale")).is_some());
    }
}

#[test]
fn a_region_matches_its_own_tag_or_the_bare_language_and_english_stops_the_list() {
    let installed = [
        lang("en-XA"),
        lang("en-GB"),
        lang("de"),
        lang("pt-BR"),
        lang("sr-Latn"),
    ];
    let pick = |req: &[&str]| -> Vec<String> {
        let req: Vec<LanguageIdentifier> = req.iter().map(|r| lang(r)).collect();
        (negotiate(&req, |l| installed.contains(l)).iter())
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(pick(&["en-US"]), [""; 0], "en-XA is not en-US");
    assert_eq!(pick(&["en-XA"]), ["en-XA"]);
    assert_eq!(
        pick(&["en-GB", "de"]),
        ["en-GB"],
        "English answers before German"
    );
    assert_eq!(pick(&["de-AT", "pt-PT"]), ["de"], "pt-BR is not pt-PT");
    assert_eq!(pick(&["sr-Latn-RS"]), ["sr-Latn"]);
    assert_eq!(pick(&["fr", "pt-BR"]), ["pt-BR"]);
}

#[test]
fn a_tag_without_a_script_reaches_the_installed_likely_script() {
    let installed = [
        lang("zh-Hans"),
        lang("zh-Hant"),
        lang("sr-Cyrl"),
        lang("de"),
    ];
    let pick = |req: &str| -> Vec<String> {
        (negotiate(&[lang(req)], |l| installed.contains(l)).iter())
            .map(ToString::to_string)
            .collect()
    };
    assert_eq!(pick("zh-CN"), ["zh-Hans"]);
    assert_eq!(pick("zh-SG"), ["zh-Hans"]);
    assert_eq!(pick("zh"), ["zh-Hans"]);
    assert_eq!(pick("zh-TW"), ["zh-Hant"]);
    assert_eq!(pick("zh-HK"), ["zh-Hant"]);
    assert_eq!(pick("zh-Hant-TW"), ["zh-Hant"]);
    assert_eq!(pick("sr-RS"), ["sr-Cyrl"]);
    assert_eq!(pick("de-DE"), ["de"]);
    let only_hant = [lang("zh-Hant")];
    let got = negotiate(&[lang("zh-CN")], |l| only_hant.contains(l));
    assert!(got.is_empty(), "zh-CN does not take zh-Hant");
}

#[test]
fn reprisekits_strings_resolve_in_english_under_test() {
    assert_eq!(tr!("ok"), "OK");
    assert_eq!(tr!("edit-select-all"), "Select &All");
}
