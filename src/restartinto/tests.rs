use super::*;
use reprisebus::testbus::{bus, connect, may_ask, mkfifo, service};
use reprisebus::testsession::TestDir as _;
use std::sync::{Arc, Mutex};

/// Answers logind's restart-into calls, keeps every target it is asked to set, and holds the
/// targets set.
struct FakeLogind {
    can_entry: &'static str,
    can_firmware: &'static str,
    can_hibernate: &'static str,
    ids: Vec<String>,
    set: Arc<Mutex<Vec<String>>>,
    held: Arc<Mutex<Held>>,
    /// Clearing a target is refused unless the call allows a password prompt.
    clear_asks: bool,
}

/// The targets set for the next boot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Held {
    pub entry: String,
    pub firmware: bool,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl FakeLogind {
    fn can_reboot_to_boot_loader_entry(&self) -> String {
        self.can_entry.into()
    }

    fn can_reboot_to_firmware_setup(&self) -> String {
        self.can_firmware.into()
    }

    fn can_hibernate(&self) -> String {
        self.can_hibernate.into()
    }

    #[zbus(property)]
    fn boot_loader_entries(&self) -> Vec<String> {
        self.ids.clone()
    }

    #[zbus(property)]
    fn reboot_to_firmware_setup(&self) -> bool {
        self.held.lock().unwrap().firmware
    }

    /// Refused where `CanRebootToBootLoaderEntry` says "no".
    fn set_reboot_to_boot_loader_entry(
        &self,
        id: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        if self.can_entry == "no" || (self.clear_asks && id.is_empty() && !may_ask(&header)) {
            return Err(zbus::fdo::Error::AccessDenied("not allowed".into()));
        }
        self.set.lock().unwrap().push(format!("entry {id:?}"));
        self.held.lock().unwrap().entry = id.into();
        Ok(())
    }

    fn set_reboot_to_firmware_setup(
        &self,
        on: bool,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<()> {
        if self.clear_asks && !on && !may_ask(&header) {
            return Err(zbus::fdo::Error::AccessDenied("not allowed".into()));
        }
        self.set.lock().unwrap().push(format!("firmware {on}"));
        self.held.lock().unwrap().firmware = on;
        Ok(())
    }
}

/// On a bus of its own.
pub(crate) struct Fake {
    bus: reprisebus::testbus::Bus,
    _server: zbus::Connection,
    pub client: zbus::Connection,
    pub set: Arc<Mutex<Vec<String>>>,
    pub held: Arc<Mutex<Held>>,
}

impl Fake {
    /// As another program would, past the call log.
    pub(crate) fn hold(&self, entry: &str, firmware: bool) {
        *self.held.lock().unwrap() = Held { entry: entry.into(), firmware };
    }
}

pub(crate) fn logind(can_entry: &'static str, can_firmware: &'static str, ids: &[&str]) -> Fake {
    serve([can_entry, can_firmware, "na"], ids, false)
}

/// A fake logind that sets targets without a password but asks for one to clear them.
pub(crate) fn logind_asking_to_clear() -> Fake {
    serve(["yes", "yes", "na"], &[], true)
}

fn serve(
    [can_entry, can_firmware, can_hibernate]: [&'static str; 3],
    ids: &[&str],
    clear_asks: bool,
) -> Fake {
    let bus = bus();
    let set = Arc::new(Mutex::new(Vec::new()));
    let held = Arc::new(Mutex::new(Held::default()));
    let fake = FakeLogind {
        can_entry,
        can_firmware,
        can_hibernate,
        ids: ids.iter().map(|s| s.to_string()).collect(),
        set: set.clone(),
        held: held.clone(),
        clear_asks,
    };
    let address = bus.1.clone();
    let (server, client) = zbus::block_on(async {
        let server = service(&address, LOGIN1_NAME, |b| b.serve_at(LOGIN1_PATH, fake)).await;
        (server, connect(&address).await)
    });
    Fake { bus, _server: server, client, set, held }
}

fn entry(id: &str, title: &str) -> BootTarget {
    BootTarget { entry: Some(id.into()), title: title.into(), password: false }
}

#[test]
fn an_entry_id_shows_as_words_without_its_extension() {
    assert_eq!(pretty("linux-cachyos.conf"), "Linux cachyos");
    assert_eq!(pretty("arch_fallback.conf"), "Arch fallback");
    assert_eq!(pretty("linux-6.12.efi"), "Linux 6.12");
    assert_eq!(pretty("auto-efi-shell"), "Efi shell");
    assert_eq!(pretty("memtest86+"), "Memtest86+");
}

#[test]
fn titles_come_from_the_entry_files_and_shared_ones_carry_the_id() {
    let root = crate::harness::scratch_dir("restartinto");
    root.file("loader/entries/a.conf", "# a\ntitle   Arch Linux \nlinux /vmlinuz\n");
    root.file("loader/entries/b.conf", "title Arch Linux\n");
    root.file("loader/entries/c.conf", "linux /vmlinuz\n");
    let ids: Vec<String> = ["a.conf", "b.conf", "c.conf", "auto-reboot-to-firmware-setup", "x.efi"]
        .map(String::from)
        .to_vec();
    let got = entries(&ids, true, &[PathBuf::from("/nonexistent"), root]);
    let titles: Vec<&str> = got.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Arch Linux (a.conf)", "Arch Linux (b.conf)", "C", "X"],
        "firmware setup's own entry is left out"
    );
    assert!(got.iter().all(|t| t.password));
}

#[test]
fn a_title_is_read_from_a_regular_file_and_its_first_64_kib_only() {
    let root = crate::harness::scratch_dir("restartinto-read");
    let roots = std::slice::from_ref(&root);
    let dir = root.folder("loader/entries");
    mkfifo(&dir.join("pipe.conf"));
    assert_eq!(title_under(roots, "pipe.conf"), None, "no reader blocks on it");
    let late = format!("{}\ntitle Late\n", "#".repeat(64 * 1024));
    dir.file("late.conf", late);
    assert_eq!(title_under(roots, "late.conf"), None);
    dir.file("early.conf", "title Early\n");
    assert_eq!(title_under(roots, "early.conf"), Some("Early".into()));
}

#[test]
fn firmware_setup_sits_under_a_separator_and_rows_map_past_it() {
    let targets = vec![entry("a.conf", "A"), entry("b.conf", "B"), BootTarget::firmware(false)];
    let items = menu_items(&targets);
    assert_eq!(items.len(), 4);
    assert!(matches!(items[2], MenuItem::Separator));
    assert_eq!(target_at(&targets, 1), Some(targets[1].clone()));
    assert_eq!(target_at(&targets, 2), None, "the separator");
    assert_eq!(target_at(&targets, 3), Some(targets[2].clone()));
    let firmware_only = vec![BootTarget::firmware(false)];
    assert_eq!(menu_items(&firmware_only).len(), 1, "no separator above the first row");
    assert_eq!(target_at(&firmware_only, 0), Some(firmware_only[0].clone()));
}

#[test]
fn logind_offers_its_entries_then_firmware_setup() {
    let f = logind("yes", "challenge", &["linux.conf", "auto-poweroff"]);
    let got = zbus::block_on(offer(&f.client)).unwrap();
    assert_eq!(got, vec![entry("linux.conf", "Linux"), BootTarget::firmware(true)]);
}

#[test]
fn an_unanswered_ask_offers_no_answer_and_the_panel_keeps_its_targets() {
    let bus = bus();
    let client = zbus::block_on(connect(&bus.1));
    assert!(zbus::block_on(offer(&client)).is_err(), "no logind on the bus");
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    answered(&mut h.state, vec![entry("a.conf", "A")]);
    let d = h.state.turn_off_dialog();
    h.state.open_dialog(d);
    assert!(top_offers(&h), "the system bus does not answer the tests");
    assert_eq!(h.state.boot_targets, vec![entry("a.conf", "A")]);
}

#[test]
fn nothing_is_offered_where_logind_cannot_set_a_target() {
    let f = logind("na", "no", &["linux.conf"]);
    assert_eq!(zbus::block_on(offer(&f.client)).unwrap(), Vec::new());
}

#[test]
fn aiming_sets_the_entry_or_firmware_setup_and_clears_it() {
    let f = logind("yes", "yes", &[]);
    let linux = entry("linux.conf", "Linux");
    let firmware = BootTarget::firmware(false);
    zbus::block_on(async {
        aim(&f.client, &linux, true, false).await.unwrap();
        aim(&f.client, &linux, false, false).await.unwrap();
        aim(&f.client, &firmware, true, true).await.unwrap();
        aim(&f.client, &firmware, false, false).await.unwrap();
    });
    assert_eq!(
        *f.set.lock().unwrap(),
        ["entry \"linux.conf\"", "entry \"\"", "firmware true", "firmware false"]
    );
}

fn top_offers(h: &crate::harness::Harness) -> bool {
    (h.state.dialogs.views.last()).is_some_and(|v| {
        (v.dialog.buttons.iter())
            .any(|b| b.action == crate::dialog::Outcome::RestartInto { keys: false })
    })
}

#[test]
fn the_turn_off_panel_offers_restart_into_only_with_somewhere_to_go() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let d = h.state.turn_off_dialog();
    h.state.open_dialog(d);
    assert!(!top_offers(&h), "logind offered nothing");
    answered(&mut h.state, vec![entry("a.conf", "A")]);
    assert!(top_offers(&h), "the open panel takes the answer");
    answered(&mut h.state, Vec::new());
    assert!(!top_offers(&h));
    let mut log_off = crate::dialog::Dialog::log_off(reprisekit::powerpanel::Leave::Disconnect);
    assert!(!log_off.offer_restart_into(true), "Log Off restarts nothing");
    let mut greeter = crate::dialog::Dialog::greeter_turn_off();
    assert!(!greeter.offer_restart_into(true), "the login screen's restart is reprise-login's");
}

#[test]
fn hibernate_is_left_out_where_logind_cannot_do_it() {
    use crate::startmenu::StartRow;
    // Run alone: the system bus is the process's.
    if !reprisebus::testsession::alone(|_| ()) {
        return;
    }
    let logind = "systemctl hibernate";
    for (answer, cmd, offered) in [
        ("yes", logind, true),
        ("challenge", logind, true),
        ("no", logind, false),
        ("na", logind, false),
        ("na", "my-hibernate", true),
        ("yes", " ", false),
    ] {
        let row = (answer, cmd);
        let fake = serve(["na", "na", answer], &[], false);
        // SAFETY: this process runs no other test.
        unsafe { std::env::set_var("DBUS_SYSTEM_BUS_ADDRESS", &fake.bus.1) };
        for look in ["classic", "blue", "glass"] {
            let toml = format!("[appearance]\ninterface = \"{look}\"\n");
            let mut h = crate::harness::Harness::with_toml(&toml);
            h.output("TEST-1", 1920, 1080);
            h.state.config.power.hibernate = cmd.into();
            h.state.toggle_start(h.state.bars[0].tree);
            if look == "glass" {
                h.state.open_shutdown_options();
                let MenuKind::StartPanel { rows } = &h.state.menus.last().unwrap().kind else {
                    panic!("the Shut down options");
                };
                let listed = rows.contains(&Some(StartRow::Hibernate));
                assert_eq!(listed, offered, "the first menu since the log on: {row:?}");
            }
            let shifted = h.state.turn_off_dialog().welcome_shift(true);
            let shown = shifted == crate::dialog::Outcome::Redraw;
            assert_eq!(shown, offered, "the first box from {look} Start: {row:?}");
            h.state.no_hibernation = false;
            h.state.toggle_launcher();
            let found = h.state.offered_acts().contains(&crate::search::Act::Hibernate);
            assert_eq!(found, offered, "the launcher: {row:?}");
        }
    }
}

#[test]
fn restart_into_lists_the_targets_and_a_pick_restarts_into_one() {
    let mut h = crate::harness::Harness::new();
    h.output("TEST-1", 1024, 768);
    let d = h.state.turn_off_dialog();
    h.state.open_dialog(d);
    answered(&mut h.state, vec![entry("a.conf", "A"), BootTarget::firmware(false)]);
    let top = &mut h.state.dialogs.views.last_mut().unwrap().dialog;
    let out = top.key(reprisekit::controls::form::Key::Access('i'));
    assert_eq!(out, crate::dialog::Outcome::RestartInto { keys: true });
    h.state.apply_dialog(out);
    let m = h.state.menus.first().expect("the targets' menu");
    assert!(matches!(&m.kind, MenuKind::RestartInto(t) if *t == h.state.boot_targets));
    assert_eq!(m.items.len(), 3, "A, a separator, Firmware Setup");
    let button = {
        let v = h.state.dialogs.views.last().unwrap();
        let r = v.dialog.restart_into_at(&v.layout).unwrap();
        (v.x + r.x, v.y + r.bottom())
    };
    assert_eq!((m.x, m.y), button);
    h.state.config.power.reboot = "true".into();
    h.state.menu_activate(0, 2);
    assert!(h.state.menus.is_empty());
    assert!(!top_offers(&h), "the panel closed");
    let e = h.state.ending.as_ref().expect("the restart under way");
    assert_eq!(e.goal, reprisekit::controls::endsession::Goal::Restart);
}

#[test]
fn the_shut_down_options_open_restart_into_as_a_submenu() {
    let (items, rows) = crate::menuview::split(crate::startmenu::shutdown_menu(
        false,
        reprisekit::powerpanel::Leave::SwitchUser { live: true },
        true,
        false,
    ));
    let at = (rows.iter())
        .position(|r| *r == Some(crate::startmenu::StartRow::RestartInto))
        .expect("Restart into");
    assert_eq!(rows[at - 1], Some(crate::startmenu::StartRow::Restart));
    assert!(matches!(items[at], MenuItem::Entry { submenu: true, .. }));
}
