use super::*;

#[test]
fn global_shortcuts_parse_with_their_chord() {
    let cfg = Config::parse(
        "[[global_shortcuts]]\napp = \"hu.taltos.Taltos\"\nid = \"talk\"\ndescription = \"Hold to talk\"\nkeys = \"Pause\"\n\
         [[global_shortcuts]]\napp = \"hu.taltos.Taltos\"\nid = \"mute\"\nkeys = \"\"\n",
    )
    .unwrap();
    let g = &cfg.global_shortcuts;
    assert_eq!(g.len(), 2);
    assert_eq!(g[0].chord, Some(parse_keybind("Pause").unwrap()));
    assert_eq!(g[0].description, "Hold to talk");
    assert_eq!(g[1].chord, None, "empty keys are unassigned");
    assert_eq!(g[1].description, "", "description is optional");
}

#[test]
fn a_global_shortcut_with_unusable_keys_is_unassigned_and_the_file_still_loads() {
    for (keys, why_not) in [
        ("Ctrl+Nope", Some("no such key")),
        ("Shift_L", Some("a modifier-only chord takes no key")),
        ("Return", Some("a bare Return types text")),
        ("Shift+a", Some("Shift+a types text")),
        ("Ctrl+Return", None),
    ] {
        let file = format!("[[global_shortcuts]]\napp = \"a\"\nid = \"x\"\nkeys = \"{keys}\"\n");
        let shortcut = &Config::parse(&file).unwrap().global_shortcuts[0];
        let chord = why_not.is_none().then(|| parse_keybind(keys).unwrap());
        assert_eq!(shortcut.chord, chord, "{keys}: {why_not:?}");
        assert_eq!(shortcut.keys, keys, "the text is kept");
    }
}

#[test]
fn a_repeated_global_shortcut_keeps_the_first() {
    let cfg = Config::parse(
        "[[global_shortcuts]]\napp = \"a\"\nid = \"x\"\nkeys = \"F9\"\n\
         [[global_shortcuts]]\napp = \"a\"\nid = \"x\"\nkeys = \"F10\"\n",
    )
    .unwrap();
    assert_eq!(cfg.global_shortcuts.len(), 1);
    assert_eq!(cfg.global_shortcuts[0].keys, "F9");
}

#[test]
fn a_keybinds_list_layers_over_the_defaults() {
    let defaults = Config::default().keybinds;
    let c = Config::parse("[[keybinds]]\nkeys = \"Super+F9\"\naction = \"lock\"\n").unwrap();
    assert_eq!(c.keybinds[..defaults.len()], defaults[..]);
    assert_eq!(action_on(&c, "Super+F9"), Some(Action::Lock));

    let c = Config::parse("[[keybinds]]\nkeys = \"super+Q\"\naction = \"minimize\"\n").unwrap();
    assert_eq!(c.keybinds.len(), defaults.len());
    assert_eq!(action_on(&c, "Super+q"), Some(Action::Minimize));

    let c = Config::parse("[[keybinds]]\nkeys = \"Super+Tab\"\naction = \"none\"\n").unwrap();
    assert_eq!(c.keybinds.len(), defaults.len() - 1);
    assert_eq!(action_on(&c, "Super+Tab"), None);
    assert!(
        Config::parse("[[keybinds]]\nkeys = \"Super+Nope\"\naction = \"none\"\n").is_err(),
        "a none entry's keys still have to parse"
    );
}

#[test]
fn keybind_parsing() {
    let (mods, sym) = parse_keybind("Super+Shift+E").unwrap();
    assert_eq!(mods, MOD_LOGO | MOD_SHIFT);
    assert_eq!(sym, KEY_e);
    let (mods, sym) = parse_keybind("Ctrl+Alt+F3").unwrap();
    assert_eq!(mods, MOD_CTRL | MOD_ALT);
    assert_eq!(sym, KEY_F3);
    let (mods, sym) = parse_keybind("Super+Return").unwrap();
    assert_eq!(mods, MOD_LOGO);
    assert_eq!(sym, KEY_Return);
    assert!(parse_keybind("Bogus+x").is_err());
    assert_eq!(
        parse_keybind("Win+x").unwrap(),
        parse_keybind("Super+x").unwrap(),
        "win is Super, as the settings sheet and its key field take it"
    );
    // The settings sheet's check trims too.
    assert_eq!(parse_keybind("Super + t").unwrap(), parse_keybind("Super+t").unwrap());
    assert!(parse_keybind("Super+NoSuchKey").is_err());
    assert!(parse_keybind("Super+").is_err());
}

#[test]
fn every_listed_action_parses_and_names_itself() {
    use repriseconf::keybind::{ACTION_NAMES, DESKTOP_CARRY_ITEMS, DESKTOP_ITEMS, TASKBAR_ITEMS};
    for (id, ..) in ACTION_NAMES {
        let a = Action::from_parts(id, None).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(a.name(), Some(*id));
    }
    let numbered = TASKBAR_ITEMS.len() + DESKTOP_ITEMS.len() + DESKTOP_CARRY_ITEMS.len();
    assert_eq!(
        NAMED_ACTIONS.len() + numbered,
        ACTION_NAMES.len(),
        "ACTION_NAMES lists every action once"
    );
    assert_eq!(Action::Spawn("x".into()).name(), None);
}

#[test]
fn numbered_actions_name_a_button_or_desktop_counted_from_one() {
    use crate::desktops::Step;
    for (name, action) in [
        ("taskbar-item-1", Action::TaskItem(0)),
        ("taskbar-item-10", Action::TaskItem(9)),
        ("desktop-3", Action::Desktop(Step::To(2))),
        ("desktop-carry-9", Action::CarryToDesktop(Step::To(8))),
    ] {
        assert_eq!(Action::from_parts(name, None), Ok(action.clone()));
        assert_eq!(action.name(), Some(name));
    }
    assert!(Action::from_parts("taskbar-item-0", None).is_err());
    assert!(Action::from_parts("taskbar-item-11", None).is_err());
    assert!(Action::from_parts("desktop-10", None).is_err());
}

#[test]
fn the_old_screen_order_names_carry_left_and_right() {
    use crate::snap::Dir;
    assert_eq!(Action::from_parts("move-output-prev", None), Ok(Action::MoveToOutput(Dir::Left)));
    assert_eq!(Action::from_parts("move-output-next", None), Ok(Action::MoveToOutput(Dir::Right)));
}
