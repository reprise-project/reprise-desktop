use crate::registry::Page;
use crate::{SettingsApp, notifypage, registry};
use repriseapp::Reply;
use repriseapp::listjob::landed;
use repriseconf::config::same_program;

impl SettingsApp {
    /// Asks the compositor each time the Notifications page opens. True when the list was refilled.
    pub(crate) fn ensure_notify_programs(&mut self) -> bool {
        if registry::open(&self.sheet) != Page::Notifications {
            self.notify_fresh = false;
            return false;
        }
        if !self.notify_fresh {
            self.notify_fresh = true;
            self.notify_reading = self.spawn_outside(|| {
                reprisebus::tray::notification_programs().unwrap_or_else(|e| {
                    log::warn!("notification programs: {e}");
                    Vec::new()
                })
            });
            self.name_unseen();
        }
        let names = &self.notify_names;
        let programs =
            notifypage::programs(&self.notify_seen, &self.want, |k| names.get(k).cloned());
        let changed = programs != self.notify_programs;
        self.notify_programs = programs;
        let page = &mut self.sheet.pages[Page::Notifications.index()];
        notifypage::fill(page, &self.notify_programs, &self.want);
        changed
    }

    pub(crate) fn notify_seen_done(&mut self) -> bool {
        let Some(seen) = landed(&mut self.notify_reading, Vec::new) else {
            return false;
        };
        self.notify_seen = seen;
        self.name_unseen();
        true
    }

    fn name_unseen(&mut self) {
        let w = &self.want;
        self.notify_names = (w.notify_no_balloons.iter().chain(&w.notify_no_sounds))
            .filter(|k| !(self.notify_seen.iter()).any(|(s, _)| same_program(k, s)))
            .filter_map(|k| Some((k.clone(), entry_name(k)?)))
            .collect();
    }

    pub(crate) fn notify_changed(&mut self, id: &str) -> Reply {
        let page = &self.sheet.pages[Page::Notifications.index()];
        if notifypage::read(page, &self.notify_programs, id, &mut self.want) {
            self.sync_apply();
        }
        let page = &mut self.sheet.pages[Page::Notifications.index()];
        notifypage::fill(page, &self.notify_programs, &self.want);
        Reply::redraw()
    }
}

fn entry_name(key: &str) -> Option<String> {
    let app = reprisefs::apps::AppId::new(key)?;
    let (path, id) = (app.desktop_ids().into_iter())
        .find_map(|id| Some((reprisefs::apps::find_file(&id)?, id)))?;
    let text = reprisefs::apps::read_desktop_file(&path).ok()?;
    Some(reprisefs::apps::parse_desktop_any(&text, &id)?.name)
}
