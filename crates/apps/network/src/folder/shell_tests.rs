use super::*;
use repriseapp::{BTN_LEFT, Mods};
use reprisekit::controls::commandbar::Hit as BarHit;
use reprisekit::controls::navrow::Focus;
use reprisekit::glass::Mode;
use reprisekit::pins::fnv;

fn theme(mode: Mode) -> reprisekit::theme::Theme {
    let g = reprisekit::glass::Settings {
        mode,
        ..Default::default()
    };
    let i = reprisekit::interface::Interface::Glass;
    reprisekit::interfaces::theme_with(i, reprisekit::blue::Variant::Blue, false, &g)
}

fn glass(mode: Mode) -> Ctx {
    let mut ctx = crate::tests::test_ctx(CLIENT);
    ctx.theme = theme(mode);
    ctx.text = reprisekit::text::TextRenderer::load(&ctx.theme.fonts).into();
    ctx
}

fn blue() -> Ctx {
    let mut ctx = crate::tests::test_ctx(CLIENT);
    ctx.theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    ctx
}

fn wired() -> nm::Device {
    nm::Device {
        path: "/dev/1".into(),
        iface: "enp3s0".into(),
        kind: nm::Kind::Wired,
        shell_name: "Local Area Connection".into(),
        product: "e1000e (enp3s0)".into(),
        state: nm::State::Connected,
        managed: true,
        carrier: true,
        ..Default::default()
    }
}

fn wireless() -> nm::Device {
    nm::Device {
        path: "/dev/2".into(),
        iface: "wlan0".into(),
        kind: nm::Kind::Wifi,
        shell_name: "Wireless Network Connection".into(),
        product: "iwlwifi (wlan0)".into(),
        state: nm::State::Disconnected,
        managed: true,
        carrier: true,
        ..Default::default()
    }
}

fn vpn(name: &str) -> nm::Vpn {
    nm::Vpn {
        conn_path: "/settings/7".into(),
        name: name.into(),
        kind: "openvpn".into(),
        state: nm::VpnState::Down,
    }
}

fn snapshot() -> nm::Snapshot {
    nm::Snapshot {
        devices: vec![wired(), wireless()],
        vpns: vec![vpn("Work VPN")],
        primary: Some("/dev/1".into()),
        nm_running: true,
        ..Default::default()
    }
}

fn folder(ctx: &Ctx) -> Folder {
    let s = snapshot();
    let mut f = Folder::new();
    f.interface = reprisekit::interfaces::interface_of(&ctx.theme);
    f.follow_look(&s, ctx);
    f.refresh(&s, None);
    f
}

fn labels(f: &Folder) -> Vec<String> {
    (f.shell.cmdbar.bar.left.iter())
        .map(|i| i.label.clone())
        .collect()
}

fn select(f: &mut Folder, i: Option<usize>) {
    f.list.view.selection.set_only(i);
    f.set_details(&snapshot());
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn press(x: i32, y: i32) -> PointerInput {
    PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods::default(),
    }
}

fn release(x: i32, y: i32) -> PointerInput {
    PointerInput::Release {
        x,
        y,
        button: BTN_LEFT,
        mods: Mods::default(),
    }
}

fn key(sym: u32, mods: Mods, utf8: Option<&str>) -> KeyInput {
    KeyInput {
        sym,
        utf8: utf8.map(str::to_string),
        mods,
        edit: reprisekit::textedit::key_for(sym, mods.ctrl, mods.shift, utf8),
    }
}

fn plain(sym: u32) -> KeyInput {
    key(sym, Mods::default(), None)
}

fn ctrl(ch: char) -> KeyInput {
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    key(ch as u32, mods, None)
}

fn typed(ch: char) -> KeyInput {
    let s = ch.to_string();
    key(ch as u32, Mods::default(), Some(&s))
}

#[test]
fn glass_stacks_the_nav_row_the_command_bar_the_list_and_the_details_pane() {
    let ctx = glass(Mode::Light);
    let f = folder(&ctx);
    let sl = f.shell_layout(&ctx).expect("Glass takes the shell layout");
    assert_eq!(sl.nav.row.y, 0);
    assert!(
        sl.command.y > sl.nav.row.bottom(),
        "the closing line between"
    );
    assert_eq!(sl.list.y, sl.command.bottom());
    assert_eq!(sl.details.bottom(), CLIENT.1);
    assert_eq!(sl.list.bottom(), sl.details.y);
    let (pane, list) = f.layout(&ctx);
    assert_eq!((pane.width, list), (0, sl.list), "no task pane");
    assert!(Folder::bare_caption(&ctx.theme));
    assert!(
        f.shell_layout(&blue()).is_none(),
        "Blue keeps the task pane"
    );
    assert!(!Folder::bare_caption(&blue().theme));
}

#[test]
fn the_commands_follow_the_selection() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    assert_eq!(
        labels(&f),
        [
            "Organize",
            "Create a WireGuard connection",
            "Import a VPN connection",
            "Create a hotspot"
        ]
    );
    select(&mut f, Some(1));
    assert_eq!(
        labels(&f),
        [
            "Organize",
            "Disable this network device",
            "View status of this connection",
            "Repair this connection",
            "View available wireless networks",
            "Create a hotspot"
        ]
    );
    select(&mut f, Some(2));
    assert_eq!(labels(&f), ["Organize", "Connect this VPN"]);
    assert_eq!(f.shell.details.facts.title, "Work VPN");
    assert_eq!(f.shell.details.facts.subtitle, "Virtual Private Network");
}

#[test]
fn a_command_runs_its_row_and_organize_lists_delete_and_properties() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(0));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[1].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    let (out, _) = f.shell_pointer(&release(x, y), &s, &ctx);
    assert_eq!(out, Some(Outcome::Toggle("/dev/1".into())));
    select(&mut f, Some(2));
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[0].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some(), "Organize opens on the press");
    let d = key('d' as u32, Mods::default(), Some("d"));
    let step = f.popup.as_mut().unwrap().key(&d, &ctx);
    assert_eq!(
        f.popup_step(step, &s),
        Outcome::VpnDelete("/settings/7".into())
    );
    assert_eq!(f.shell.cmdbar.bar.pressed, None, "Organize lets go");
}

#[test]
fn organize_properties_on_a_managed_device_opens_its_status() {
    let mut s = snapshot();
    let outs = |row: &Row, s: &nm::Snapshot| -> Vec<Option<Outcome>> {
        organize(Some(row), s)
            .into_iter()
            .take(3)
            .map(|(_, o)| o)
            .collect()
    };
    let lan = Row::Device("/dev/1".into());
    assert_eq!(
        organize(Some(&lan), &s).pop().map(|(_, o)| o),
        Some(Some(Outcome::SavedKeys)),
        "Saved Network Keys is the last row"
    );
    assert_eq!(
        outs(&lan, &s),
        [None, None, Some(Outcome::OpenStatus("/dev/1".into()))]
    );
    s.devices[0].managed = false;
    assert_eq!(
        outs(&lan, &s),
        [None, None, None],
        "an unmanaged device greys it"
    );
}

#[test]
fn organize_renames_a_device_that_has_a_profile() {
    let mut s = snapshot();
    s.devices[0].profile = Some(nm::Profile {
        path: "/settings/3".into(),
        id: "Wired connection 1".into(),
        transient: false,
        ..Default::default()
    });
    let labels: Vec<String> = organize(Some(&Row::Device("/dev/1".into())), &s)
        .into_iter()
        .map(|(m, o)| match m {
            MenuItem::Entry { label, .. } => format!("{label} {}", o.is_some()),
            _ => "-".into(),
        })
        .collect();
    assert_eq!(
        labels,
        [
            "Rename true",
            "Delete false",
            "Properties true",
            "-",
            "Saved Network Keys... true"
        ]
    );
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    f.refresh(&s, None);
    select(&mut f, Some(0));
    f.key(&alt('o'), &s, &ctx);
    let m = key('m' as u32, Mods::default(), Some("m"));
    assert_eq!(f.key(&m, &s, &ctx), Outcome::Redraw);
    let (_, ed) = f.list.view.edit.as_ref().expect("Rename opens the name");
    assert_eq!(ed.text(), "Wired connection 1");
    s.devices[0].profile.as_mut().unwrap().transient = true;
    let rename = organize(Some(&Row::Device("/dev/1".into())), &s).remove(0);
    assert!(rename.1.is_none(), "an external profile's Rename is greyed");
}

#[test]
fn control_panel_opens_settings_and_its_chevron_lists_the_headings() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let sl = f.shell_layout(&ctx).unwrap();
    let bl = f.shell.nav.row.crumbs_layout(
        &sl.nav,
        &ctx.text,
        ctx.theme.fonts.size_px,
        &ctx.theme.controls(),
    );
    let (x, y) = mid(bl.segments[0].button);
    f.shell_pointer(&press(x, y), &s, &ctx);
    let (out, _) = f.shell_pointer(&release(x, y), &s, &ctx);
    assert_eq!(out, Some(Outcome::Spawn(vec!["reprise-settings".into()])));
    let (x, y) = mid(bl.segments[1].button);
    f.shell_pointer(&press(x, y), &s, &ctx);
    let (out, _) = f.shell_pointer(&release(x, y), &s, &ctx);
    let page: Vec<OsString> = vec![
        "reprise-settings".into(),
        "--page".into(),
        "airplane-and-proxy".into(),
    ];
    assert_eq!(out, Some(Outcome::Spawn(page)));
    let (x, y) = mid(bl.segments[2].button);
    f.shell_pointer(&press(x, y), &s, &ctx);
    let (out, _) = f.shell_pointer(&release(x, y), &s, &ctx);
    assert_eq!(out, Some(Outcome::Redraw), "this window stays");
    let (x, y) = mid(bl.segments[0].chevron);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some(), "the headings");
    f.popup_step(Step::Closed, &s);
    assert_eq!(f.shell.nav.row.crumbs.open_menu, None);
}

#[test]
fn the_search_keeps_the_rows_named_by_its_text_and_esc_brings_them_back() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(1));
    assert_eq!(f.key(&ctrl('e'), &s, &ctx), Outcome::Redraw);
    assert_eq!(f.shell.nav.focus(), Some(Focus::Search));
    for ch in "WIRE".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    assert_eq!(f.rows, [Row::Device("/dev/2".into())]);
    assert_eq!(f.list.selected(), Some(0), "the selection keeps its row");
    assert_eq!(f.list.view.groups.len(), 1);
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(f.rows.len(), 3);
    assert_eq!(f.list.selected(), Some(1));
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(
        f.shell.focus,
        Part::List,
        "the list takes the keyboard back"
    );
}

#[test]
fn a_search_with_no_hits_says_so_until_it_finds_one() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    f.key(&ctrl('e'), &s, &ctx);
    for ch in "ZZ".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    assert!(f.rows.is_empty());
    let note = f.list.view.note.as_deref();
    assert_eq!(note, Some("No items match your search."));
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(f.list.view.note, None);
    let down = nm::Snapshot {
        nm_running: false,
        ..snapshot()
    };
    f.key(&ctrl('e'), &down, &ctx);
    f.key(&typed('Z'), &down, &ctx);
    assert_eq!(
        f.list.view.note, None,
        "no note while NetworkManager is down"
    );
}

#[test]
fn tab_walks_the_nav_row_the_command_bar_and_the_list() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let tab = plain(keysym::TAB);
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.nav.focus(), Some(Focus::Address));
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.nav.focus(), Some(Focus::Search));
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.focus, Part::Commands);
    assert_eq!(f.shell.cmdbar.bar.focus, Some(BarHit::Item(0)));
    f.key(&tab, &s, &ctx);
    assert_eq!(f.shell.focus, Part::List);
    assert!(!f.shell.cmdbar.focused());
    let mut back = plain(keysym::ISO_LEFT_TAB);
    back.mods.shift = true;
    f.key(&back, &s, &ctx);
    assert_eq!(f.shell.focus, Part::Commands);
}

#[test]
fn a_refresh_keeps_an_open_menu_on_its_row_and_closes_it_when_the_row_goes() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let mut s = snapshot();
    select(&mut f, Some(2));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[0].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    s.devices[0].state = nm::State::Disconnected;
    f.refresh(&s, None);
    assert!(f.popup.is_some(), "the VPN is still there");
    s.vpns.clear();
    f.refresh(&s, None);
    assert!(f.popup.is_none(), "its row went");
    assert_eq!(f.shell.cmdbar.bar.pressed, None);
}

#[test]
fn glass_to_blue_and_back_closes_menus_and_keeps_the_selection_and_the_list_focus() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(2));
    f.key(&plain(keysym::F4), &s, &ctx);
    assert!(f.shell.nav.row.crumbs.editing());
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[0].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some());
    let blue = blue();
    assert!(f.follow_look(&s, &blue));
    assert!(f.popup.is_none(), "the menu closes");
    assert!(!f.shell.nav.row.crumbs.editing(), "the edit ends");
    assert_eq!(f.list.selected(), Some(2));
    assert_eq!(f.shell.focus, Part::List);
    assert!(f.follow_look(&s, &ctx));
    assert_eq!(f.list.selected(), Some(2));
    assert_eq!(f.shell.cmdbar.bar.pressed, None);
}

#[test]
fn a_name_with_a_newline_and_a_direction_override_stays_in_its_row_and_pane() {
    let ctx = glass(Mode::Light);
    let mut s = snapshot();
    s.vpns = vec![vpn("Work\nVPN \u{202E}nip")];
    let mut f = Folder::new();
    f.follow_look(&s, &ctx);
    f.refresh(&s, None);
    f.list.view.selection.set_only(Some(2));
    f.set_details(&s);
    assert_eq!(f.shell.details.facts.title, "Work\nVPN \u{202E}nip");
    let crumbs: Vec<&str> = (f.shell.nav.row.crumbs.crumbs.iter())
        .map(|c| c.label.as_str())
        .collect();
    assert!(
        crumbs.iter().all(|c| !c.contains("Work")),
        "crumbs never show it"
    );
    let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
    f.draw(&mut c, &ctx);
    f.shell.nav.row.search.edit = reprisekit::textedit::TextEdit::new("vpn", false);
    f.filter(&s);
    assert_eq!(f.rows.len(), 1, "the search finds it by its name");
}

fn alt(ch: char) -> KeyInput {
    let mods = Mods {
        alt: true,
        ..Mods::default()
    };
    key(ch as u32, mods, Some(&ch.to_string()))
}

#[test]
fn after_enter_in_the_address_the_arrows_move_the_selection() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(0));
    f.key(&alt('d'), &s, &ctx);
    assert_eq!(f.part(), Part::Nav);
    for ch in "nowhere".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    let enter = f.key(&plain(keysym::RETURN), &s, &ctx);
    assert_eq!(
        enter,
        Outcome::NotFound("nowhere".into()),
        "an unknown name opens nothing"
    );
    assert_eq!(f.part(), Part::List);
    f.key(&plain(keysym::DOWN), &s, &ctx);
    assert_eq!(f.list.selected(), Some(1));
}

#[test]
fn ctrl_v_in_the_search_pastes_and_filters() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    f.key(&ctrl('e'), &s, &ctx);
    assert!(f.clipboard(&ctrl('v'), &ctx).paste);
    assert_eq!(f.paste("vpn\nmore", &s), Outcome::Redraw);
    assert_eq!(f.search_text(), "vpn");
    assert_eq!(f.rows.len(), 1);
}

#[test]
fn alt_o_opens_organize_and_disable_keeps_its_own_letter() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    select(&mut f, Some(0));
    f.key(&alt('o'), &s, &ctx);
    assert!(f.popup.is_some(), "Organize opens");
    f.popup_step(Step::Closed, &s);
    assert_eq!(f.key(&alt('b'), &s, &ctx), Outcome::Toggle("/dev/1".into()));
}

#[test]
fn a_refresh_closes_more_when_its_row_goes() {
    let mut ctx = glass(Mode::Light);
    ctx.size.0 = Folder::min_width(&ctx).unwrap();
    let mut f = folder(&ctx);
    let mut s = snapshot();
    select(&mut f, Some(1));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.more.expect("folded"));
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some());
    s.devices[0].state = nm::State::Disconnected;
    f.refresh(&s, None);
    assert!(f.popup.is_some(), "the radio is still there");
    s.devices.remove(1);
    f.refresh(&s, None);
    assert!(f.popup.is_none(), "its row went");
}

#[test]
fn a_held_command_lets_go_when_a_refresh_changes_the_commands() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let mut s = snapshot();
    select(&mut f, Some(2));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[1].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.shell.cmdbar.bar.pressed.is_some());
    s.vpns.clear();
    f.refresh(&s, None);
    assert_eq!(f.shell.cmdbar.bar.pressed, None);
    let (out, _) = f.shell_pointer(&release(x, y), &s, &ctx);
    assert!(
        matches!(out, None | Some(Outcome::None | Outcome::Redraw)),
        "the release runs nothing: {out:?}"
    );
}

#[test]
fn the_crumbs_refresh_reads_networkmanager_again() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let sl = f.shell_layout(&ctx).unwrap();
    let bl = (f.shell.nav.row).crumbs_layout(
        &sl.nav,
        &ctx.text,
        ctx.theme.fonts.size_px,
        &ctx.theme.controls(),
    );
    let (x, y) = mid(bl.refresh);
    f.shell_pointer(&press(x, y), &s, &ctx);
    let (out, _) = f.shell_pointer(&release(x, y), &s, &ctx);
    assert_eq!(out, Some(Outcome::Refresh));
}

/// The window in each pinned state, light and dark, scale 1 and 2.
fn states() -> Vec<(String, Canvas)> {
    let s = snapshot();
    let min_w = |ctx: &Ctx| Folder::min_width(ctx).expect("Glass");
    type Set = fn(&mut Folder, &nm::Snapshot);
    let states: [(&str, bool, Set); 5] = [
        ("selected", false, |f, s| {
            f.list.view.selection.set_only(Some(0));
            f.set_details(s);
        }),
        ("none", false, |_, _| {}),
        ("command hot", false, |f, s| {
            f.list.view.selection.set_only(Some(1));
            f.set_details(s);
            f.shell.cmdbar.bar.hot = Some(BarHit::Item(2));
        }),
        ("folded", true, |f, s| {
            f.list.view.selection.set_only(Some(1));
            f.set_details(s);
        }),
        ("search", false, |f, s| {
            f.shell.nav.set_focus(Some(Focus::Search));
            f.shell.nav.row.search.edit = reprisekit::textedit::TextEdit::new("wire", false);
            f.filter(s);
        }),
    ];
    let mut out = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        for scale in [1, 2] {
            for (name, narrow, set) in states {
                let mut ctx = glass(mode);
                if narrow {
                    ctx.size.0 = min_w(&ctx);
                }
                let mut f = folder(&ctx);
                f.keyboard(true);
                set(&mut f, &s);
                f.fit_columns(&ctx);
                let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, scale);
                f.draw(&mut c, &ctx);
                out.push((format!("{name} {mode:?} {scale}"), c));
            }
        }
    }
    out
}

#[test]
fn the_glass_folder_pins_per_state() {
    reprisekit::pins::fonts();
    let got: Vec<(String, u64)> = states().iter().map(|(k, c)| (k.clone(), fnv(c))).collect();
    let dir = reprisekit::crate_dir!().join("tests/pins");
    reprisekit::pins::check_file(&dir.join("shell.txt"), &got);
}

#[test]
fn at_a_narrow_width_the_commands_fold_into_more() {
    let mut ctx = glass(Mode::Light);
    ctx.size.0 = Folder::min_width(&ctx).unwrap();
    let mut f = folder(&ctx);
    select(&mut f, Some(1));
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    assert!(cl.more.is_some(), "» holds the rest");
    assert!(!f.shell.cmdbar.folded(&cl).is_empty());
}

/// At every text size the window's opening width shows the last crumb whole and every command
/// the bar shows keeps its whole label.
#[test]
fn the_crumbs_and_the_commands_fit_at_every_text_size() {
    let over = reprisekit::interfaces::overflows(|i, theme, _| {
        if i != reprisekit::interface::Interface::Glass {
            return Vec::new();
        }
        let mut ctx = crate::tests::test_ctx(theme.text.size(CLIENT));
        ctx.theme = theme.clone();
        ctx.text = reprisekit::text::TextRenderer::load(&theme.fonts).into();
        let text = &*ctx.text.clone();
        let mut f = folder(&ctx);
        select(&mut f, Some(1));
        let sl = f.shell_layout(&ctx).unwrap();
        let px = theme.fonts.size_px;
        let mut over = Vec::new();
        let bl = (f.shell.nav.row).crumbs_layout(&sl.nav, text, px, &theme.controls());
        if bl.folded > 0 {
            over.push(("crumbs".to_string(), "folded", bl.folded as i32));
        }
        let cl = f.cmdbar_layout(sl.command, &ctx);
        for (item, slot) in f.shell.cmdbar.bar.left.iter().zip(&cl.items) {
            let by = text.measure(&item.label, false, px) - slot.main.width;
            if by > 0 {
                over.push((item.label.clone(), "command", by));
            }
        }
        over
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

/// Writes `target/network-glass-*.png` for eyeballing; run with `--ignored`.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_glass_folder_preview() {
    for (name, c) in states() {
        let name = name.to_lowercase().replace(' ', "-");
        reprisekit::raster::write_preview(&c, &format!("network-glass-{name}.png"));
    }
}

#[test]
fn the_selection_greys_while_a_commands_menu_or_the_bar_has_the_keyboard() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let drawn = |f: &mut Folder, ctx: &Ctx| {
        f.draw(&mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32), ctx);
        f.list.view.inactive
    };
    select(&mut f, Some(0));
    assert!(!drawn(&mut f, &ctx), "the list has the keyboard");
    let sl = f.shell_layout(&ctx).unwrap();
    let cl = f.cmdbar_layout(sl.command, &ctx);
    let (x, y) = mid(cl.items[0].main);
    f.shell_pointer(&press(x, y), &s, &ctx);
    assert!(f.popup.is_some(), "Organize opens");
    assert!(drawn(&mut f, &ctx), "Organize's menu has the keyboard");
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert!(f.popup.is_none(), "Esc closes the menu");
    assert!(!drawn(&mut f, &ctx), "the list has the keyboard back");
    f.key(&alt('o'), &s, &ctx);
    assert_eq!(
        f.shell.cmdbar.bar.pressed,
        Some(BarHit::Item(0)),
        "Alt+O holds Organize"
    );
    assert!(
        drawn(&mut f, &ctx),
        "Organize's menu from Alt+O has the keyboard"
    );
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert!(
        !drawn(&mut f, &ctx),
        "the list has the keyboard back after Alt+O"
    );
    f.shell.focus = Part::Commands;
    assert!(drawn(&mut f, &ctx), "the command bar has the keyboard");
    let blue = blue();
    let mut f = folder(&blue);
    f.shell.focus = Part::Commands;
    assert!(!drawn(&mut f, &blue), "Blue keeps its own list");
}

#[test]
fn at_200_percent_the_glass_folder_pins_its_grown_rows() {
    reprisekit::pins::fonts();
    let s = snapshot();
    let mut got = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        for scale in [1, 2] {
            let mut ctx = glass(mode);
            ctx.theme = ctx.theme.with_text_size(200);
            ctx.size = (2 * CLIENT.0, 2 * CLIENT.1);
            let mut f = Folder::new();
            f.interface = reprisekit::interface::Interface::Glass;
            f.follow_look(&s, &ctx);
            f.icon_px = listview::icon_px(ctx.theme.text);
            f.refresh(&s, None);
            f.fit_columns(&ctx);
            let mut c = Canvas::with_scale(ctx.size.0 as u32, ctx.size.1 as u32, scale);
            f.draw(&mut c, &ctx);
            got.push((format!("{mode:?} {scale}"), fnv(&c)));
        }
    }
    let dir = reprisekit::crate_dir!().join("tests/pins");
    reprisekit::pins::check_file(&dir.join("shell_200.txt"), &got);
}

#[test]
fn a_typed_address_that_names_nothing_asks_for_the_cannot_find_box() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    let l = f.shell.nav.layout(&ctx);
    let mut go = |t: &str| f.nav_out(nav::Out::Go(t.into()), &l, &s, &ctx);
    assert_eq!(go("zzz"), Outcome::NotFound("zzz".into()));
    assert!(matches!(go("Mouse"), Outcome::Spawn(_)), "a page opens");
    assert_eq!(go(""), Outcome::Redraw, "blank text is no address");
}

#[test]
fn a_vpn_coming_up_reads_connecting_and_its_command_disconnects() {
    let mut v = vpn("Work");
    v.state = nm::VpnState::Connecting;
    let s = nm::Snapshot {
        vpns: vec![v],
        nm_running: true,
        ..Default::default()
    };
    let row = Row::Vpn("/settings/7".into());
    assert_eq!(
        commands(Some(&row), &s)[0],
        (
            "Dis&connect this VPN".to_string(),
            true,
            Some(Outcome::VpnDown("/settings/7".into()))
        )
    );
    let status = facts(Some(&row), &s, 1, None).rows[0].1.clone();
    assert_eq!(status, "Connecting");
}

#[test]
fn a_search_pick_is_offered_on_shift_up_and_a_middle_click_pastes_and_filters() {
    let ctx = glass(Mode::Light);
    let mut f = folder(&ctx);
    let s = snapshot();
    f.key(&ctrl('e'), &s, &ctx);
    for ch in "vp".chars() {
        f.key(&typed(ch), &s, &ctx);
    }
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    f.key(&key(keysym::HOME, shift, None), &s, &ctx);
    f.key_up(&plain(keysym::SHIFT_L));
    let offered = repriseapp::keys::take_clipboard_for_tests().copy_primary;
    assert_eq!(offered.as_deref(), Some("vp"));
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    f.key(&plain(keysym::ESCAPE), &s, &ctx);
    assert_eq!(f.shell.nav.focus(), None);
    let search = f.shell_layout(&ctx).unwrap().nav.search;
    let middle = PointerInput::Press {
        x: search.x + 4,
        y: search.y + search.height / 2,
        button: repriseapp::BTN_MIDDLE,
        time: 0,
        mods: Mods::default(),
    };
    assert!(f.shell_pointer(&middle, &s, &ctx).0.is_some());
    assert_eq!(f.shell.nav.focus(), Some(Focus::Search));
    assert!(repriseapp::keys::take_clipboard_for_tests().paste_primary);
    assert_eq!(f.paste("vpn", &s), Outcome::Redraw);
    assert_eq!(f.search_text(), "vpn");
    assert_eq!(f.rows.len(), 1);
}

#[test]
fn a_task_pane_held_under_blue_lets_go_when_the_look_turns_glass() {
    let (blue, ctx, s) = (blue(), glass(Mode::Light), snapshot());
    let mut f = folder(&blue);
    select(&mut f, Some(0));
    f.key(&plain(keysym::TAB), &s, &blue);
    assert!(f.pane.focus.is_some(), "Tab under Blue takes the task pane");
    assert!(f.follow_look(&s, &ctx));
    assert_eq!(f.pane.focus, None);
    f.key(&plain(keysym::DOWN), &s, &ctx);
    assert_ne!(
        f.list.selected(),
        Some(0),
        "Down under Glass moves the list off its first row"
    );
}
