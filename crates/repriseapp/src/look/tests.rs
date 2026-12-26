use super::*;
use std::time::Duration;

/// The look of the config file `text`.
fn look(text: &str) -> Look {
    Look::read(&format!("{{ {text} }}")).expect("a look")
}

#[test]
fn the_same_fonts_share_one_renderer_and_other_fonts_load_another() {
    let fonts = reprisekit::theme::FontConfig::default();
    assert!(Rc::ptr_eq(&text_for(&fonts), &text_for(&fonts)));
    let other =
        reprisekit::theme::FontConfig { family: vec!["DejaVu Sans".into()], ..fonts.clone() };
    let changed = text_for(&other);
    assert!(Rc::ptr_eq(&changed, &text_for(&other)));
    assert!(!Rc::ptr_eq(&changed, &text_for(&fonts)));
}

#[test]
fn a_font_landing_s_ping_runs_the_reload_on_the_loop() {
    use smithay_client_toolkit::reexports::calloop::EventLoop;
    let mut lp: EventLoop<'static, u32> = EventLoop::try_new().expect("event loop");
    let ping = landing_ping(&lp.handle(), |reloads: &mut u32| *reloads += 1).expect("a ping");
    let mut reloads = 0;
    lp.dispatch(Some(Duration::ZERO), &mut reloads).expect("dispatch");
    assert_eq!(reloads, 0, "nothing reloads before the wake");
    ping.ping();
    lp.dispatch(Some(Duration::from_secs(5)), &mut reloads).expect("dispatch");
    assert_eq!(reloads, 1, "the wake reloads once");
}

#[test]
fn a_font_that_landed_before_run_reaches_the_program_on_the_first_turn() {
    let mut seen = LANDED_AT_START;
    assert!(take_landing(&mut seen, 1), "a landing while main built the program is taken");
    assert!(!take_landing(&mut seen, 1), "and taken once");
}

#[test]
fn a_part_on_a_dark_or_pale_ground_takes_the_looks_other_mode_until_the_look_changes() {
    use reprisekit::blue::Variant;
    use reprisekit::interfaces::blue_theme_in;
    assert_eq!((dark_theme(), light_theme()), (None, None), "no look published yet");
    let olive = |mode: &str| {
        look(&format!(
            "appearance = {{ interface = \"blue\", color_scheme = \"Olive Green\", mode = {mode:?} }}, \
             colors = {{ hilight = \"#010203\" }}, accessibility = {{ text_size = 150 }}"
        ))
    };
    let (light, dark) = (blue_theme_in(Variant::Olive, false), blue_theme_in(Variant::Olive, true));
    publish_look(&olive("light"), false);
    assert_eq!((dark_theme(), light_theme()), (Some(dark.clone()), None));
    publish_look(&olive("dark"), true);
    assert_eq!(light_theme(), Some(light.with_text_size(150)), "as large as the program's");
    publish_look(&look("appearance = { mode = \"dark\" }"), false);
    assert_eq!(light_theme(), None, "Classic in a dark scheme keeps its own");
}

#[test]
fn a_dialog_is_sized_for_the_look_and_text_size_the_host_has_now() {
    for (interface, text_size, want) in [
        ("classic", 100, Interface::Classic),
        ("glass", 125, Interface::Glass),
        ("blue", 100, Interface::Blue),
        ("classic", 100, Interface::Classic),
    ] {
        let look = look(&format!(
            "appearance = {{ interface = {interface:?} }}, accessibility = {{ text_size = {text_size} }}"
        ));
        publish_look(&look, false);
        let forms = start_forms();
        assert_eq!(reprisekit::interfaces::interface_of(&forms), want);
        assert_eq!(forms.text, look.cfg.theme.with_form_text(text_size).text);
        assert_eq!(start_text_size(), text_size, "{want:?}");
        let text = start_text();
        assert!(Rc::ptr_eq(&text, &text_for(&look.cfg.theme.fonts)));
        assert!(!text.has_read_fonts(), "until a window measures text");
    }
}

#[test]
fn a_change_of_interface_text_size_or_font_moves_the_form_layout_and_one_of_colour_keeps_it() {
    let glass = "appearance = { interface = \"glass\" }";
    for (to, moves) in [
        ("appearance = { interface = \"blue\" }", true),
        (&format!("{glass}, accessibility = {{ text_size = 150 }}"), true),
        (&format!("{glass}, fonts = {{ family = [\"DejaVu Serif\"] }}"), true),
        (&format!("{glass}, glass = {{ material = \"smoked\" }}"), false),
    ] {
        assert_eq!(form_layout(&look(to)) != form_layout(&look(glass)), moves, "{to}");
    }
}
