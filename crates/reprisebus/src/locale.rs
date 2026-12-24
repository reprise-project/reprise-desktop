//! The system locale and keyboard through systemd-localed, and a user's language in AccountsService.

use zbus::Connection;

pub const LOCALED: &str = "org.freedesktop.locale1";
const LOCALED_PATH: &str = "/org/freedesktop/locale1";
/// The polkit action behind localed's `SetLocale`.
pub const SET_LOCALE: &str = "org.freedesktop.locale1.set-locale";

const ACCOUNTS: &str = "org.freedesktop.Accounts";
const ACCOUNTS_PATH: &str = "/org/freedesktop/Accounts";
const USER_IFACE: &str = "org.freedesktop.Accounts.User";

/// The system locale's `LANG` and `LC_*` assignments.
pub async fn system(conn: &Connection) -> zbus::Result<Vec<(String, String)>> {
    let reply = conn
        .call_method(
            Some(LOCALED),
            LOCALED_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(LOCALED, "Locale"),
        )
        .await?;
    let v: zbus::OwnedVariant = reply.body().deserialize()?;
    let list = Vec::<String>::try_from(v)?;
    Ok(assignments(&list))
}

/// The keyboard localed names: XKB names, as in `[keyboard]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keyboard {
    pub layout: String,
    pub variant: String,
    pub options: String,
}

/// The most of an XKB name list that is taken.
const NAMES_MAX: usize = 256;

/// Whether `s` reads as an XKB name list: no path, no include, nothing that breaks a log line.
fn xkb_names(s: &str) -> bool {
    s.len() <= NAMES_MAX
        && (s.bytes()).all(|b| b.is_ascii_alphanumeric() || b"_-.,:()+ ".contains(&b))
}

/// The XKB options of `s` that read as such: xkb types without an option it does not know.
fn options(s: &str) -> String {
    let good: Vec<&str> = match s.len() <= NAMES_MAX {
        true => s.split(',').filter(|o| xkb_names(o)).collect(),
        false => Vec::new(),
    };
    let good = good.join(",");
    if good.len() != s.len() {
        log::warn!("localed's keyboard: left out options that are no XKB names");
    }
    good
}

/// The system's keyboard, None when localed names no layout. A layout or variant that is no XKB
/// name list is an error; such an option is left out.
pub async fn keyboard(conn: &Connection) -> zbus::Result<Option<Keyboard>> {
    let props: crate::Props = conn
        .call_method(
            Some(LOCALED),
            LOCALED_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(LOCALED,),
        )
        .await?
        .body()
        .deserialize()?;
    let read = |key: &str| match crate::prop::<String>(&props, key).unwrap_or_default() {
        v if xkb_names(&v) => Ok(v),
        v => Err(zbus::Error::Failure(format!(
            "{key} is no list of XKB names ({} bytes)",
            v.len()
        ))),
    };
    let keyboard = Keyboard {
        layout: read("X11Layout")?,
        variant: read("X11Variant")?,
        options: options(&crate::prop::<String>(&props, "X11Options").unwrap_or_default()),
    };
    Ok((!keyboard.layout.is_empty()).then_some(keyboard))
}

/// localed's `PropertiesChanged`, for [`crate::signals`] with [`LOCALED`].
pub fn changes() -> zbus::Result<zbus::OwnedMatchRule> {
    Ok(zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(LOCALED)
        .path(LOCALED_PATH)
        .interface("org.freedesktop.DBus.Properties")
        .member("PropertiesChanged")
        .build()?
        .into())
}

/// `KEY=value` strings as pairs; anything else is dropped.
pub fn assignments(list: &[String]) -> Vec<(String, String)> {
    list.iter()
        .filter_map(|s| s.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Replace the system locale with `pairs`. With `interactive`, polkit may ask for a password
/// first, and the call waits for the answer.
pub async fn set_system(
    conn: &Connection,
    pairs: &[(String, String)],
    interactive: bool,
) -> zbus::Result<()> {
    let list: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    conn.call_method(
        Some(LOCALED),
        LOCALED_PATH,
        Some(LOCALED),
        "SetLocale",
        &(list, interactive),
    )
    .await
    .map(|_| ())
}

/// [`set_system`] with interaction allowed, under [`crate::polkit::asking`], then the system locale
/// as it reads after. Blocks on a connection of its own with no method timeout, since a password
/// prompt may stay up a while.
pub fn set_system_interactive(pairs: &[(String, String)]) -> zbus::Result<Vec<(String, String)>> {
    let conn = crate::connect(zbus::connection::Builder::system())?;
    crate::wait(async {
        let set = set_system(&conn, pairs, true);
        crate::polkit::asking(crate::polkit::PROMPT_TIMEOUT, true, set).await?;
        system(&conn).await
    })
}

/// Set the language AccountsService keeps for this process's user, which display managers start
/// the user's sessions in.
pub async fn set_own_language(conn: &Connection, language: &str) -> zbus::Result<()> {
    // SAFETY: getuid cannot fail and touches no memory.
    let uid = unsafe { libc::getuid() };
    let path: zbus::OwnedObjectPath = conn
        .call_method(
            Some(ACCOUNTS),
            ACCOUNTS_PATH,
            Some(ACCOUNTS),
            "FindUserById",
            &(i64::from(uid),),
        )
        .await?
        .body()
        .deserialize()?;
    conn.call_method(
        Some(ACCOUNTS),
        path.as_str(),
        Some(USER_IFACE),
        "SetLanguage",
        &(language,),
    )
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Localed([&'static str; 3]);

    #[zbus::interface(name = "org.freedesktop.locale1")]
    impl Localed {
        #[zbus(property, name = "X11Layout")]
        fn layout(&self) -> &str {
            self.0[0]
        }
        #[zbus(property, name = "X11Variant")]
        fn variant(&self) -> &str {
            self.0[1]
        }
        #[zbus(property, name = "X11Options")]
        fn options(&self) -> &str {
            self.0[2]
        }
    }

    /// [`keyboard`] from a localed on a bus of its own that names `names`.
    fn read(names: [&'static str; 3]) -> Option<Result<Option<Keyboard>, String>> {
        let bus = crate::testbus::bus()?;
        Some(zbus::block_on(async {
            let _localed = zbus::connection::Builder::address(bus.1.as_str())
                .name(LOCALED)
                .serve_at(LOCALED_PATH, Localed(names))
                .build()
                .await
                .unwrap();
            let conn = crate::testbus::connect(&bus.1).await;
            keyboard(&conn).await.map_err(|e| e.to_string())
        }))
    }

    #[test]
    fn localeds_keyboard_is_read_whole_and_none_without_a_layout() {
        let options = "grp:alt_shift_toggle,terminate:ctrl_alt_bksp";
        let Some(got) = read(["de,us", "nodeadkeys,", options]) else {
            return;
        };
        let keyboard = Keyboard {
            layout: "de,us".into(),
            variant: "nodeadkeys,".into(),
            options: options.into(),
        };
        assert_eq!(got, Ok(Some(keyboard)));
        assert_eq!(read(["", "", options]).unwrap(), Ok(None));
    }

    #[test]
    fn a_value_that_is_no_xkb_name_list_is_refused() {
        assert!(!xkb_names("../../tmp/de"));
        assert!(!xkb_names("de\nroot"));
        assert!(!xkb_names("%H/de"));
        assert!(!xkb_names(&"de,".repeat(100)));
        assert!(xkb_names("pc+us(intl),hu:2"));
        assert!(xkb_names("us, hu"));
        if let Some(got) = read(["../de", "", ""]) {
            assert!(got.is_err());
        }
    }

    #[test]
    fn an_odd_option_goes_and_the_layout_and_the_other_options_stay() {
        let Some(got) = read(["us, hu", "", "caps:escape, a/b,ctrl:nocaps,compose:\u{e4}"]) else {
            return;
        };
        let keyboard = Keyboard {
            layout: "us, hu".into(),
            variant: String::new(),
            options: "caps:escape,ctrl:nocaps".into(),
        };
        assert_eq!(got, Ok(Some(keyboard)));
        assert_eq!(options(&"caps:escape,".repeat(100)), "", "too long");
    }

    #[test]
    fn localed_assignments_read_as_pairs() {
        let list = [
            "LANG=de_DE.UTF-8".to_string(),
            "junk".into(),
            "LC_TIME=C".into(),
        ];
        assert_eq!(
            assignments(&list),
            [
                ("LANG".to_string(), "de_DE.UTF-8".to_string()),
                ("LC_TIME".into(), "C".into())
            ]
        );
    }
}
