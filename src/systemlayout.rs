//! The layout an empty `[keyboard] layout` means: `XKB_DEFAULT_LAYOUT`, which xkb reads itself,
//! else the one localed names, else us. A thread reads localed's and follows it while neither the
//! config nor the environment names one.

use std::convert::Infallible;
use std::time::Duration;

use futures_util::stream::StreamExt;
use reprisebus::Signal;
use reprisebus::locale::{self, Keyboard};
use smithay::reexports::calloop::{
    LoopHandle,
    channel::{Event, Sender, channel},
};

use crate::compositor::State;
use crate::config::KeyboardConfig;
use crate::ondemand::OnDemand;

/// How long localed, which the bus starts on demand, may take to answer.
const READ_WITHIN: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct SystemLayout {
    reader: OnDemand<Infallible>,
    /// `XKB_DEFAULT_LAYOUT` and `XKB_DEFAULT_OPTIONS` are set.
    env_layout: bool,
    env_options: bool,
    /// What localed named last.
    found: Option<Keyboard>,
}

impl std::fmt::Debug for SystemLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SystemLayout").field(&self.found).finish()
    }
}

impl SystemLayout {
    /// Start the thread if `config` needs it, its answers going to [`State::system_layout_read`].
    pub fn start(handle: &LoopHandle<'static, State>, config: &KeyboardConfig) -> SystemLayout {
        let set = |key| std::env::var_os(key).is_some_and(|v| !v.is_empty());
        let mut system = SystemLayout {
            env_layout: set("XKB_DEFAULT_LAYOUT"),
            env_options: set("XKB_DEFAULT_OPTIONS"),
            ..SystemLayout::default()
        };
        let (tx, rx) = channel::<Option<Keyboard>>();
        let inserted = handle.insert_source(rx, |event, _, state| {
            if let Event::Msg(found) = event {
                state.system_layout_read(found);
            }
        });
        match inserted {
            Ok(_) => {
                system.reader = OnDemand::new("system-layout", move |stop| run(stop, tx.clone()));
                system.follow(config);
            }
            Err(e) => log::warn!("system keyboard layout: channel: {e}"),
        }
        system
    }

    /// Read localed only while `config` and the environment name no layout.
    pub fn follow(&mut self, config: &KeyboardConfig) {
        self.reader
            .want(config.layout.is_empty() && !self.env_layout);
    }

    /// `config` with an empty layout, its variant and empty options filled in from localed. The
    /// variant goes with the layout: xkb ignores one that has none.
    pub fn fill(&self, config: &KeyboardConfig) -> KeyboardConfig {
        let mut filled = config.clone();
        if config.layout.is_empty()
            && !self.env_layout
            && let Some(k) = &self.found
        {
            filled.layout = k.layout.clone();
            filled.variant = k.variant.clone();
            if config.options.is_empty() && !self.env_options {
                filled.options = k.options.clone();
            }
        }
        filled
    }
}

impl State {
    /// `[keyboard]` with the system's layout in place of an empty one.
    pub fn keyboard_config(&self) -> KeyboardConfig {
        self.key_input.system.fill(&self.config.keyboard)
    }

    fn system_layout_read(&mut self, found: Option<Keyboard>) {
        let old = self.keyboard_config();
        self.key_input.system.found = found;
        if self.keyboard_config() != old {
            self.recompile_keyboard(&old);
        }
    }
}

/// Sends localed's keyboard now and after each of its changes, until `stop` closes.
async fn run(stop: async_channel::Receiver<Infallible>, tx: Sender<Option<Keyboard>>) {
    let stopped = async {
        let _ = stop.recv().await;
        Ok(())
    };
    let followed = async {
        let conn = zbus::Connection::system().await?;
        follow(&conn, &tx).await
    };
    if let Err(e) = futures_lite::future::or(stopped, followed).await {
        log::warn!("system keyboard layout: {e}; an empty [keyboard] layout stays as it is");
    }
}

async fn follow(conn: &zbus::Connection, tx: &Sender<Option<Keyboard>>) -> zbus::Result<()> {
    let mut changes = reprisebus::signals(conn, locale::LOCALED, vec![locale::changes()?]).await;
    let changed = |s: &Signal| matches!(s, Signal::Message(_));
    loop {
        let read = reprisebus::within(READ_WITHIN, locale::keyboard(conn));
        let Some((read, stale)) = reprisebus::while_reading(&mut changes, read, changed).await
        else {
            return Ok(());
        };
        match read {
            Ok(found) => {
                if tx.send(found).is_err() {
                    return Ok(());
                }
            }
            Err(e) => log::warn!("system keyboard layout: {e}"),
        }
        if stale {
            continue;
        }
        loop {
            match changes.next().await {
                Some(s) if changed(&s) => break,
                Some(_) => {}
                None => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::Side;
    use crate::harness::Harness;

    fn hungarian() -> Keyboard {
        Keyboard {
            layout: "hu".into(),
            variant: "qwerty".into(),
            options: "caps:escape".into(),
        }
    }

    fn names(kb: &KeyboardConfig) -> [&str; 3] {
        [&kb.layout, &kb.variant, &kb.options]
    }

    #[test]
    fn the_config_goes_before_the_environment_then_localed_then_xkbs_us() {
        let mut system = SystemLayout::default();
        let empty = KeyboardConfig::default();
        assert_eq!(names(&system.fill(&empty)), ["", "", ""], "xkb's own us");
        system.found = Some(hungarian());
        assert_eq!(names(&system.fill(&empty)), ["hu", "qwerty", "caps:escape"]);
        let own = KeyboardConfig {
            options: "compose:ralt".into(),
            ..KeyboardConfig::default()
        };
        let options = ["hu", "qwerty", "compose:ralt"];
        assert_eq!(names(&system.fill(&own)), options);
        let picked = KeyboardConfig {
            layout: "de".into(),
            ..KeyboardConfig::default()
        };
        let de = ["de", "", ""];
        assert_eq!(
            names(&system.fill(&picked)),
            de,
            "nothing beside a picked one"
        );
        system.env_options = true;
        assert_eq!(names(&system.fill(&empty)), ["hu", "qwerty", ""]);
        system.env_layout = true;
        assert_eq!(names(&system.fill(&empty)), ["", "", ""], "xkb reads it");
    }

    #[test]
    fn localed_is_read_only_while_nothing_else_names_a_layout() {
        let (reader, starts) = OnDemand::recorded();
        let mut system = SystemLayout {
            reader,
            ..SystemLayout::default()
        };
        let mut kb = KeyboardConfig {
            layout: "de".into(),
            ..KeyboardConfig::default()
        };
        system.follow(&kb);
        assert!(starts.try_recv().is_err());
        kb.layout.clear();
        system.follow(&kb);
        let reading = starts.try_recv().expect("a reader");
        kb.layout = "de".into();
        system.follow(&kb);
        assert!(reading.is_closed(), "a picked layout ends it");
        system.env_layout = true;
        kb.layout.clear();
        system.follow(&kb);
        assert!(starts.try_recv().is_err());
    }

    #[test]
    fn a_late_answer_changes_the_keymap_and_the_labels_and_shows_no_panel() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.apply_keyboard();
        assert_eq!(h.state.keymap_layout().as_deref(), Some("English (US)"));
        let two = Keyboard {
            layout: "de,hu".into(),
            ..Keyboard::default()
        };
        h.state.system_layout_read(Some(two));
        assert_eq!(h.state.keymap_layout().as_deref(), Some("German"));
        assert_eq!(h.state.layout_badge().as_deref(), Some("DE"));
        assert_eq!(h.state.osd.layout(), None);
        h.state.set_layout(1);
        let same = h.state.key_input.system.found.clone();
        h.state.system_layout_read(same);
        assert_eq!(
            h.state.active_layout(),
            1,
            "the same answer leaves it alone"
        );
        h.state.system_layout_read(None);
        assert_eq!(h.state.keymap_layout().as_deref(), Some("English (US)"));
        assert_eq!(h.state.layout_badge(), None);
    }

    #[test]
    fn layouts_that_do_not_compile_leave_the_labels_with_the_keymap() {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        h.state.apply_keyboard();
        let read = |layout: &str| {
            Some(Keyboard {
                layout: layout.into(),
                ..Keyboard::default()
            })
        };
        h.state.system_layout_read(read("de,nosuch"));
        assert_eq!(h.state.keymap_layout().as_deref(), Some("English (US)"));
        assert_eq!(h.state.layout_badge(), None);
        h.state.system_layout_read(read("de,hu"));
        h.state.set_layout(1);
        h.state.system_layout_read(read("de,nosuch"));
        assert_eq!(h.state.keymap_layout().as_deref(), Some("Hungarian"));
        assert_eq!(h.state.layout_badge().as_deref(), Some("HU"));
    }

    #[test]
    fn a_late_answer_reaches_the_computers_keys_in_lock_mode() {
        const Y: u32 = 21;
        let (mut h, _portal, _lock) = crate::console::tests::in_lock_mode();
        let de = Keyboard {
            layout: "de".into(),
            ..Keyboard::default()
        };
        h.state.system_layout_read(Some(de));
        h.key(Y, true);
        h.key(Y, false);
        let lock = h.state.lock.on(Side::Console).expect("the console's lock");
        assert_eq!(lock.input(), "z");
    }

    #[test]
    fn localeds_changes_are_followed() {
        use std::sync::{Arc, Mutex};
        struct Localed(Arc<Mutex<&'static str>>);
        #[zbus::interface(name = "org.freedesktop.locale1")]
        impl Localed {
            #[zbus(property, name = "X11Layout")]
            fn layout(&self) -> &str {
                *self.0.lock().unwrap()
            }
        }
        let Some(bus) = reprisebus::testbus::bus() else {
            return;
        };
        let layout = Arc::new(Mutex::new("hu"));
        let (tx, rx) = channel::<Option<Keyboard>>();
        zbus::block_on(async {
            let localed = zbus::connection::Builder::address(bus.1.as_str())
                .name(locale::LOCALED)
                .serve_at("/org/freedesktop/locale1", Localed(layout.clone()))
                .build()
                .await
                .unwrap();
            let conn = reprisebus::testbus::connect(&bus.1).await;
            let change = async {
                let next = async || loop {
                    if let Ok(found) = rx.try_recv() {
                        return found.map(|k| k.layout);
                    }
                    async_io::Timer::after(Duration::from_millis(5)).await;
                };
                assert_eq!(next().await.as_deref(), Some("hu"));
                *layout.lock().unwrap() = "de";
                let served = (localed.object_server())
                    .interface::<_, Localed>("/org/freedesktop/locale1")
                    .await
                    .unwrap();
                let emitter = served.signal_emitter();
                served
                    .get()
                    .await
                    .x11_layout_changed(emitter)
                    .await
                    .unwrap();
                assert_eq!(next().await.as_deref(), Some("de"));
                Ok(())
            };
            futures_lite::future::or(change, follow(&conn, &tx))
                .await
                .unwrap();
        });
    }
}
