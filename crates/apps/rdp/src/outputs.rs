//! Watches the session's outputs come and go, so show mode shares the screens again under its
//! live connections when a monitor is plugged in or removed.

use std::collections::BTreeSet;
use std::sync::OnceLock;
use tokio::sync::watch;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

/// The registry names of the outputs there.
pub type Names = BTreeSet<u32>;

/// The outputs there, sent again each time one is added or removed; None until the watch, which
/// starts on the first call, has listed them.
pub fn changes() -> watch::Receiver<Option<Names>> {
    static CHANGES: OnceLock<watch::Sender<Option<Names>>> = OnceLock::new();
    let changes = CHANGES.get_or_init(|| {
        let changes = watch::Sender::new(None);
        let bumps = changes.clone();
        let spawned = std::thread::Builder::new()
            .name("reprise-rdp-outputs".into())
            .spawn(move || {
                if let Err(e) = watch_outputs(bumps) {
                    log::warn!("plugged and removed screens are not followed: {e}");
                }
            });
        if let Err(e) = spawned {
            log::warn!("no output watch thread: {e}");
        }
        changes
    });
    changes.subscribe()
}

fn watch_outputs(changes: watch::Sender<Option<Names>>) -> Result<(), String> {
    let conn = crate::wayland::connect()?;
    let (globals, mut queue) =
        registry_queue_init::<Outputs>(&conn).map_err(|e| format!("the outputs: {e}"))?;
    let mut outputs = Outputs {
        names: Names::new(),
        changes,
    };
    for global in globals.contents().clone_list() {
        outputs
            .names
            .extend(is_output(&global.interface).then_some(global.name));
    }
    outputs.changes.send_replace(Some(outputs.names.clone()));
    loop {
        queue
            .blocking_dispatch(&mut outputs)
            .map_err(|e| format!("the display closed: {e}"))?;
    }
}

fn is_output(interface: &str) -> bool {
    interface == wl_output::WlOutput::interface().name
}

/// The outputs there now.
struct Outputs {
    names: Names,
    changes: watch::Sender<Option<Names>>,
}

impl Outputs {
    fn follow(&mut self, event: wl_registry::Event) {
        let changed = match event {
            wl_registry::Event::Global {
                name, interface, ..
            } => is_output(&interface) && self.names.insert(name),
            wl_registry::Event::GlobalRemove { name } => self.names.remove(&name),
            _ => false,
        };
        if changed {
            self.changes.send_replace(Some(self.names.clone()));
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Outputs {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.follow(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn global(name: u32, interface: &str) -> wl_registry::Event {
        wl_registry::Event::Global {
            name,
            interface: interface.into(),
            version: 4,
        }
    }

    #[test]
    fn an_output_plugged_in_or_removed_is_a_change_and_other_globals_are_not() {
        let mut outputs = Outputs {
            names: Names::from([3]),
            changes: watch::Sender::new(None),
        };
        let mut changes = outputs.changes.subscribe();
        outputs.follow(global(9, "wl_seat"));
        outputs.follow(wl_registry::Event::GlobalRemove { name: 9 });
        assert!(!changes.has_changed().unwrap());
        outputs.follow(global(10, "wl_output"));
        assert_eq!(
            *changes.borrow_and_update(),
            Some(Names::from([3, 10])),
            "plugged in"
        );
        outputs.follow(wl_registry::Event::GlobalRemove { name: 3 });
        assert_eq!(
            *changes.borrow_and_update(),
            Some(Names::from([10])),
            "removed"
        );
    }
}
