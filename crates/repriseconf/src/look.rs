//! The look that the compositor hands its programs, at their start in [`ENV`] and after each change
//! on the bus: the keys of config.toml that they draw by, as one TOML value. Sandboxed programs read
//! it too, so it holds nothing else of the file.

use crate::config::{AccessibilityConfig, Config};
use toml::{Table, Value};

pub const ENV: &str = "REPRISE_LOOK";

/// These go whole, but for [`LEFT_OUT`].
const TABLES: [&str; 6] = ["appearance", "glass", "fonts", "colors", "metrics", "icons"];
const KEYS: [(&str, &str); 2] = [("effects", "reduce_motion"), ("accessibility", "text_size")];

const LEFT_OUT: [(&str, &str); 4] = [
    // The mode in force stands for the schedule.
    ("appearance", "dark_from"),
    ("appearance", "dark_to"),
    // The desktop's own text and frames; a program keeps the interface's.
    ("fonts", "size_px"),
    ("glass", "frame"),
];

/// Of `file`, a table that built a [`Config`], with `dark` in force.
pub fn text(file: &Table, dark: bool) -> String {
    Value::Table(table_of(file, dark)).to_string()
}

fn table_of(file: &Table, dark: bool) -> Table {
    // Serde takes a list for a table too, and nothing in one tells what to leave out.
    let whole = TABLES.iter().filter_map(|&t| {
        let table = file.get(t)?.as_table()?;
        Some((t.to_string(), Value::Table(table.clone())))
    });
    let single = KEYS.iter().filter_map(|&(t, key)| {
        let value = file.get(t)?.get(key)?.clone();
        Some((t.to_string(), Value::Table(Table::from_iter([(key.to_string(), value)]))))
    });
    let mut look: Table = whole.chain(single).collect();
    for (table, key) in LEFT_OUT {
        if let Some(Value::Table(t)) = look.get_mut(table) {
            t.remove(key);
        }
    }
    set_mode(&mut look, dark);
    let font = look.get_mut("fonts").and_then(|f| f.get_mut("shell_dlg"));
    if let Some(Value::String(font)) = font
        && let Some(name) = font.rfind('/')
    {
        // [`Look::of`] takes a font file's folder from config.toml.
        font.drain(..name);
    }
    look
}

/// Sets `[appearance] mode`.
pub fn set_mode(table: &mut Table, dark: bool) {
    let appearance = table.entry("appearance").or_insert_with(|| Value::Table(Table::new()));
    if let Some(a) = appearance.as_table_mut() {
        a.insert("mode".into(), Value::String(if dark { "dark" } else { "light" }.into()));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// At a text size of 100%, and at the default of each key that no look holds.
    pub cfg: Config,
    /// `[accessibility] text_size`, in percent.
    pub text_size: u32,
    table: Table,
}

impl Look {
    /// [`ENV`]'s, or config.toml's in a program that no session started.
    pub fn at_start() -> Look {
        let given = std::env::var(ENV).ok().and_then(|text| Look::read(&text).ok());
        given.unwrap_or_else(|| {
            let dark = crate::current().dark;
            Look::of(table_of(&crate::current_table(), dark)).expect("these keys were read before")
        })
    }

    pub fn read(text: &str) -> Result<Look, String> {
        match text.parse().map_err(|e: toml::de::Error| e.to_string())? {
            Value::Table(table) => Look::of(table),
            _ => Err("not a table".into()),
        }
    }

    fn of(table: Table) -> Result<Look, String> {
        fn built<T: serde::de::DeserializeOwned>(table: Table) -> Result<T, String> {
            table.try_into().map_err(|e| e.to_string())
        }
        let mut at_100 = table.clone();
        let access: AccessibilityConfig = match at_100.remove("accessibility") {
            Some(Value::Table(t)) => built(t)?,
            _ => AccessibilityConfig::default(),
        };
        let mut cfg = Config::from_file(built(at_100)?)?;
        let font = &mut cfg.theme.fonts.shell_dlg;
        if font.as_ref().is_some_and(|f| f.starts_with('/')) {
            font.clone_from(&crate::current().theme.fonts.shell_dlg);
        }
        Ok(Look { cfg, text_size: access.text_size, table })
    }

    /// In that mode's own colours, without `[colors]`.
    pub fn in_mode(&self, dark: bool) -> Look {
        let mut table = self.table.clone();
        set_mode(&mut table, dark);
        table.remove("colors");
        Look::of(table).expect("a look reads in either mode")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Table {
        toml::from_str(text).unwrap()
    }

    #[test]
    fn a_look_holds_only_what_a_program_draws_by() {
        let mut file = table(
            "startmenu = [{ label = \"Bank\", command = \"/home/ann/bank\" }]\n\
             keybinds = [{ keys = \"Super+b\", action = \"spawn\", command = \"/home/ann/bank\" }]\n\
             window_rules = [{ app_id = \"org.bank\", state = \"maximized\" }]\n",
        );
        for (_, _, line) in crate::config::tests::example_lines() {
            for (name, value) in table(&line) {
                match (file.remove(&name), value) {
                    (Some(Value::Table(mut all)), Value::Table(more)) => {
                        all.extend(more);
                        file.insert(name, Value::Table(all));
                    }
                    (_, value) => _ = file.insert(name, value),
                }
            }
        }
        file["fonts"]["shell_dlg"] = "/home/ann/Fonts/dialog.ttf".into();
        let keys = |t: &Value| {
            let mut keys: Vec<String> = t.as_table().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        };
        let text = text(&file, true);
        assert!(!text.contains("ann") && !text.to_lowercase().contains("bank"), "{text}");
        let look: Value = text.parse().unwrap();
        assert_eq!(
            keys(&look),
            [
                "accessibility",
                "appearance",
                "colors",
                "effects",
                "fonts",
                "glass",
                "icons",
                "metrics"
            ]
        );
        assert_eq!(keys(&look["accessibility"]), ["text_size"]);
        assert_eq!(keys(&look["effects"]), ["reduce_motion"]);
        assert_eq!(
            keys(&look["appearance"]),
            ["color_scheme", "dark_color_scheme", "interface", "mode"]
        );
        assert_eq!(look["appearance"]["mode"].as_str(), Some("dark"));
        assert_eq!(
            keys(&look["fonts"]),
            ["antialias", "contrast", "family", "shell_dlg", "subpixel"]
        );
        assert_eq!(look["fonts"]["shell_dlg"].as_str(), Some("/dialog.ttf"));
        assert_eq!(keys(&look["icons"]), ["theme"]);
        let lists = "appearance = [\"glass\"]\nfonts = [[\"Lato\"], 11, true, \"off\", \"off\", \"/home/ann/q.ttf\"]";
        assert_eq!(super::text(&table(lists), true), "{ appearance = { mode = \"dark\" } }");
    }

    #[test]
    fn a_program_draws_in_the_theme_of_the_desktop() {
        const OWN: &str = "[colors]\nwindow = \"#101010\"\n[icons]\ntheme = \"Papirus\"\n\
             [fonts]\nfamily = [\"DejaVu Sans\"]\nantialias = true\nsubpixel = \"bgr\"\n\
             [effects]\nreduce_motion = true\n[metrics]\nmenu_item_height = 40\n";
        for (interface, more) in [
            ("classic", ""),
            ("classic", "color_scheme = \"Nord\"\ndark_color_scheme = \"Dracula\"\n"),
            ("blue", "color_scheme = \"Silver\"\n"),
            ("glass", "[glass]\ntransparency = false\nmaterial = \"smoked\"\ncolor = \"ruby\"\n"),
            ("glass", "[glass]\nstyle = \"onyx\"\nintensity = 80\n"),
            ("glass", "color_scheme = \"High Contrast Black\"\n"),
        ] {
            for dark in [false, true] {
                for own in ["", OWN] {
                    let file = format!("[appearance]\ninterface = \"{interface}\"\n{more}{own}");
                    let mut desktop = table(&file);
                    set_mode(&mut desktop, dark);
                    let cfg = Config::parse(&desktop.to_string()).unwrap();
                    let look = Look::read(&text(&table(&file), dark)).unwrap();
                    assert_eq!(look.cfg, cfg, "{dark} {file}");
                }
            }
        }
        // The program grows the theme itself, and only where its forms do.
        let large = table("[accessibility]\ntext_size = 150\n[fonts]\nsize_px = 20\n");
        let look = Look::read(&text(&large, false)).unwrap();
        assert_eq!((look.cfg, look.text_size), (Config::default(), 150));
        assert!(Look::read("{ glass = { style = \"mist\" } }").is_err());
    }

    #[test]
    fn a_program_started_outside_a_session_takes_its_look_from_the_file() {
        let path = crate::config_path();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let font = "/home/ann/Fonts/dialog.ttf";
        let file = format!(
            "[appearance]\ninterface = \"glass\"\nmode = \"dark\"\n[fonts]\nshell_dlg = \"{font}\"\n"
        );
        std::fs::write(&path, &file).unwrap();
        let look = Look::at_start();
        assert_eq!(look.cfg, Config::parse(&file).unwrap());
        assert_eq!(Look::read(&text(&table(&file), true)).unwrap(), look, "and from a session");
        std::fs::remove_file(path).unwrap();
    }
}
