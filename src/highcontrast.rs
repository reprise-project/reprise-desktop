//! The High Contrast shortcut, Super+Alt+H (`[accessibility]
//! high_contrast_shortcut`; `keyfilter` hears it and asks first).
//!
//! On, it writes what Appearance writes to pick High Contrast: `[appearance] color_scheme` named
//! as the last High Contrast scheme it turned on or off (`high_contrast_scheme`, else the first),
//! and under Blue, which has no High Contrast schemes, `interface = "classic"` as well. The
//! interface and `color_scheme` it replaced go into `high_contrast_restore` and
//! `high_contrast_restore_scheme`; off puts them back, or without them takes `color_scheme` out.
//! An interface or scheme picked since then stays, and off only takes `color_scheme` out.
//! The config watch applies the write. On the login screen reprise-login keeps the switch
//! instead (`greeter::worn`).

use reprisekit::glass::contrast::Contrast;
use reprisekit::interface::Interface;
use toml_edit::Value;

use crate::compositor::State;
use crate::config::Config;

/// The argv that opens Settings with the shortcut's check box focused.
pub const SETTINGS_ARGV: [&str; 5] = [
    "reprise-settings",
    "--page",
    "text-and-keys",
    "--focus",
    "high_contrast_shortcut",
];

const INTERFACE: repriseconf::Key = repriseconf::key("appearance", "interface");
const SCHEME: repriseconf::Key = repriseconf::key("appearance", "color_scheme");
const LAST: repriseconf::Key = repriseconf::key("accessibility", "high_contrast_scheme");
const RESTORE: repriseconf::Key = repriseconf::key("accessibility", "high_contrast_restore");
const RESTORE_SCHEME: repriseconf::Key =
    repriseconf::key("accessibility", "high_contrast_restore_scheme");

/// Whether `cfg` wears a High Contrast scheme: Classic or Glass with one as `color_scheme`.
pub fn is_on(cfg: &Config) -> bool {
    cfg.interface != Interface::Blue && worn(cfg).is_some()
}

fn worn(cfg: &Config) -> Option<Contrast> {
    cfg.color_scheme.as_deref().and_then(Contrast::named)
}

/// The interface that wears High Contrast for `interface`.
fn worn_by(interface: Interface) -> Interface {
    match interface {
        Interface::Blue => Interface::Classic,
        other => other,
    }
}

/// The keys to write (None: take out) that switch `cfg` to High Contrast (`on`) or back.
pub fn edits(cfg: &Config, on: bool) -> Vec<(repriseconf::Key, Option<Value>)> {
    let text = |s: &str| Some(Value::from(s));
    let a = &cfg.accessibility;
    if on {
        let scheme = a.high_contrast_scheme.unwrap_or(Contrast::ALL[0]);
        let mut out = vec![
            (LAST, text(scheme.name())),
            (RESTORE, text(cfg.interface.as_str())),
            (RESTORE_SCHEME, cfg.color_scheme.as_deref().and_then(text)),
        ];
        if worn_by(cfg.interface) != cfg.interface {
            out.push((INTERFACE, text(worn_by(cfg.interface).as_str())));
        }
        out.push((SCHEME, text(scheme.name())));
        return out;
    }
    let mut out = vec![(LAST, worn(cfg).and_then(|c| text(c.name())))];
    out.retain(|e| e.1.is_some());
    let still_worn = worn(cfg) == Some(a.high_contrast_scheme.unwrap_or(Contrast::ALL[0]));
    match &a.high_contrast_restore {
        Some((interface, scheme)) if still_worn && worn_by(*interface) == cfg.interface => {
            if *interface != cfg.interface {
                out.push((INTERFACE, text(interface.as_str())));
            }
            out.push((SCHEME, scheme.as_deref().and_then(text)));
        }
        _ => out.push((SCHEME, None)),
    }
    out.push((RESTORE, None));
    out.push((RESTORE_SCHEME, None));
    out
}

impl State {
    /// Switch High Contrast on or off in config.toml, which the config watch then applies. The
    /// login screen asks reprise-login instead, which greets it again in the new look.
    pub fn set_high_contrast(&mut self, on: bool) {
        if is_on(&self.config) == on {
            return;
        }
        if self.host == crate::compositor::Host::Greeter {
            let req = repriselogin::greeter::GreeterRequest::HighContrast { on };
            return crate::greeterlink::send(self, &req);
        }
        log::info!(
            "High Contrast turned {} from the keyboard",
            if on { "on" } else { "off" }
        );
        crate::configwrite::save_values(&self.config_path, edits(&self.config, on));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cfg` with `edits(cfg, on)` written over its own text.
    fn switched(text: &str, on: bool) -> (String, Config) {
        let cfg = Config::parse(text).expect("the config");
        let out = crate::configwrite::set_values(text, &edits(&cfg, on)).unwrap();
        let parsed = Config::parse(&out).expect("the written config");
        (out, parsed)
    }

    #[test]
    fn on_from_classic_wears_the_first_high_contrast_scheme_and_off_puts_the_scheme_back() {
        let start = "[appearance]\ncolor_scheme = \"Brick\"\n";
        let (text, on) = switched(start, true);
        assert!(is_on(&on));
        assert_eq!(on.interface, Interface::Classic);
        assert_eq!(on.color_scheme.as_deref(), Some("High Contrast #1"));
        assert_eq!(
            on.accessibility.high_contrast_restore,
            Some((Interface::Classic, Some("Brick".into())))
        );
        let (text, off) = switched(&text, false);
        assert!(!is_on(&off));
        assert_eq!(off.color_scheme.as_deref(), Some("Brick"));
        assert_eq!(off.accessibility.high_contrast_restore, None);
        assert!(!text.contains("high_contrast_restore"), "{text}");
    }

    #[test]
    fn the_default_classic_scheme_comes_back_as_no_color_scheme() {
        let (text, on) = switched("", true);
        assert_eq!(
            on.accessibility.high_contrast_restore,
            Some((Interface::Classic, None))
        );
        let (text, off) = switched(&text, false);
        assert_eq!(off.color_scheme, None);
        assert!(!text.contains("color_scheme ="), "{text}");
    }

    #[test]
    fn blue_switches_to_classic_high_contrast_and_back() {
        let start = "[appearance]\ninterface = \"blue\"\n";
        let (text, on) = switched(start, true);
        assert!(is_on(&on));
        assert_eq!(on.interface, Interface::Classic);
        assert_eq!(on.color_scheme.as_deref(), Some("High Contrast #1"));
        let (_, off) = switched(&text, false);
        assert_eq!(off.interface, Interface::Blue);
        assert_eq!(off.color_scheme, None);
        assert!(!is_on(&off));
    }

    #[test]
    fn glass_wears_high_contrast_itself() {
        let (text, on) = switched("[appearance]\ninterface = \"glass\"\n", true);
        assert_eq!(on.interface, Interface::Glass);
        assert!(on.glass.contrast.is_some());
        let (_, off) = switched(&text, false);
        assert_eq!(
            (off.interface, off.glass.contrast),
            (Interface::Glass, None)
        );
    }

    #[test]
    fn off_remembers_the_scheme_worn_and_on_wears_it_again() {
        let picked = "[appearance]\ncolor_scheme = \"High Contrast Black\"\n";
        let (text, off) = switched(picked, false);
        assert_eq!(
            off.accessibility.high_contrast_scheme,
            Some(Contrast::Black)
        );
        assert_eq!(
            off.color_scheme, None,
            "nothing to restore: the default scheme"
        );
        let (_, on) = switched(&text, true);
        assert_eq!(on.color_scheme.as_deref(), Some("High Contrast Black"));
    }

    #[test]
    fn blue_gets_its_own_scheme_back() {
        let start = "[appearance]\ninterface = \"blue\"\ncolor_scheme = \"Olive Green\"\n";
        let (text, _) = switched(start, true);
        let (_, off) = switched(&text, false);
        assert_eq!(off.interface, Interface::Blue);
        assert_eq!(off.blue_variant, reprisekit::blue::Variant::Olive);
    }

    #[test]
    fn off_keeps_an_interface_picked_while_high_contrast_was_on() {
        let start = "[appearance]\ninterface = \"blue\"\ncolor_scheme = \"Olive Green\"\n";
        let (text, _) = switched(start, true);
        let picked = text.replace("interface = \"classic\"", "interface = \"glass\"");
        let (text, off) = switched(&picked, false);
        assert_eq!(
            (off.interface, off.color_scheme.as_deref()),
            (Interface::Glass, None)
        );
        assert!(!text.contains("high_contrast_restore"), "{text}");
    }

    #[test]
    fn off_keeps_a_scheme_picked_while_high_contrast_was_on() {
        let start = "[appearance]\ninterface = \"blue\"\ncolor_scheme = \"Olive Green\"\n";
        let (text, _) = switched(start, true);
        let picked = text.replace(
            "color_scheme = \"High Contrast #1\"",
            "color_scheme = \"High Contrast Black\"",
        );
        let cfg = Config::parse(&picked).unwrap();
        assert!(is_on(&cfg), "{picked}");
        assert_eq!(
            cfg.accessibility.high_contrast_restore,
            Some((Interface::Blue, Some("Olive Green".into())))
        );
        let (text, off) = switched(&picked, false);
        assert_eq!(
            (off.interface, off.color_scheme.as_deref()),
            (Interface::Classic, None),
            "a scheme picked since keeps Classic, and off only takes color_scheme out"
        );
        assert_eq!(
            off.accessibility.high_contrast_scheme,
            Some(Contrast::Black)
        );
        assert!(!text.contains("high_contrast_restore"), "{text}");
    }

    /// Evdev codes, as `Harness::key` takes them.
    const EV_LEFTMETA: u32 = 125;
    const EV_LEFTALT: u32 = 56;
    const EV_LEFTSHIFT: u32 = 42;
    const EV_H: u32 = 35;
    const EV_ENTER: u32 = 28;

    /// A session on `config` writing its own config.toml under `name`.
    fn session(name: &str, config: &str) -> crate::harness::Harness {
        let mut h = crate::harness::Harness::with_config(Config::parse(config).unwrap());
        h.output("TEST-1", 1024, 768);
        h.state.aids_configured();
        let dir = crate::harness::scratch().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        h.state.config_path = dir.join("config.toml");
        std::fs::write(&h.state.config_path, config).unwrap();
        h
    }

    /// Press `held` in order, tap H, and let them go.
    fn press_h(h: &mut crate::harness::Harness, held: &[u32]) {
        for &code in held {
            h.key(code, true);
        }
        h.key(EV_H, true);
        h.key(EV_H, false);
        for &code in held.iter().rev() {
            h.key(code, false);
        }
    }

    fn chord(h: &mut crate::harness::Harness) {
        press_h(h, &[EV_LEFTMETA, EV_LEFTALT]);
    }

    /// Answer the question with Enter (Yes), then reload config.toml as the config watch does.
    fn yes(h: &mut crate::harness::Harness, asks: &str) {
        let top = h
            .state
            .dialogs
            .views
            .last()
            .expect("the High Contrast question");
        assert_eq!(top.dialog.title, "High Contrast");
        assert!(top.dialog.text.contains(asks), "{}", top.dialog.text);
        h.key(EV_ENTER, true);
        h.key(EV_ENTER, false);
        assert!(h.state.dialogs.views.is_empty(), "Yes closes the question");
        crate::configwrite::flush();
        let text = std::fs::read_to_string(&h.state.config_path).unwrap();
        crate::configwatch::reload(&mut h.state, Config::parse(&text).unwrap());
    }

    #[test]
    fn the_shortcut_answered_yes_turns_high_contrast_on_and_again_turns_it_off() {
        let mut h = session("hc-classic", "[appearance]\ncolor_scheme = \"Brick\"\n");
        chord(&mut h);
        yes(&mut h, "Turn on High Contrast?");
        assert!(is_on(&h.state.config));
        assert_eq!(
            h.state.config.accessibility.high_contrast_restore,
            Some((Interface::Classic, Some("Brick".into()))),
            "the look before is kept"
        );
        chord(&mut h);
        yes(&mut h, "Turn off High Contrast?");
        assert!(!is_on(&h.state.config));
        assert_eq!(h.state.config.color_scheme.as_deref(), Some("Brick"));
        assert_eq!(
            h.state.config.accessibility.high_contrast_scheme,
            Some(Contrast::One)
        );
    }

    #[test]
    fn the_shortcut_takes_blue_to_classic_high_contrast_and_back() {
        let mut h = session("hc-blue", "[appearance]\ninterface = \"blue\"\n");
        chord(&mut h);
        yes(&mut h, "Turn on High Contrast?");
        assert_eq!(h.state.config.interface, Interface::Classic);
        assert!(is_on(&h.state.config));
        chord(&mut h);
        yes(&mut h, "Turn off High Contrast?");
        assert_eq!(h.state.config.interface, Interface::Blue);
        assert!(!is_on(&h.state.config));
    }

    #[test]
    fn the_shortcut_asks_nothing_while_its_box_is_unticked() {
        let mut h = session(
            "hc-off",
            "[accessibility]\nhigh_contrast_shortcut = false\n",
        );
        chord(&mut h);
        assert!(h.state.dialogs.views.is_empty());
    }

    #[test]
    fn the_shortcut_goes_to_a_window_holding_the_desktops_shortcuts() {
        let mut h = session("hc-inhibit", "");
        let mut c = h.connect();
        let game = h.map_toplevel(&mut c, "test.game", 300, 200);
        let w = h.state.win(game.id).expect("the window");
        let (x, y) = (w.x + w.geom.client.x + 8, w.y + w.geom.client.y + 8);
        h.click(f64::from(x), f64::from(y));
        h.roundtrip(&mut c);
        let _inhibitor = c.inhibit_shortcuts(game);
        h.roundtrip(&mut c);
        assert!(h.state.key_input.inhibit.active(), "the game takes them");
        chord(&mut h);
        assert!(h.state.dialogs.views.is_empty(), "the game gets the H");
    }

    #[test]
    fn the_shortcut_is_super_alt_h_and_nothing_else() {
        let mut h = session("hc-chord", "");
        for held in [
            &[][..],
            &[EV_LEFTALT],
            &[EV_LEFTMETA],
            &[EV_LEFTMETA, EV_LEFTALT, EV_LEFTSHIFT],
        ] {
            press_h(&mut h, held);
            assert!(h.state.dialogs.views.is_empty(), "{held:?} asks nothing");
        }
        press_h(&mut h, &[EV_LEFTALT, EV_LEFTMETA]);
        assert_eq!(h.state.dialogs.views.len(), 1, "Alt first asks too");
    }
}
