//! Open Log: a service's last journal lines.

use repriseapp::logsheet::LogSheet;
use reprisebus::services::Manager;

use reprisekit::tr;

pub struct Log {
    pub manager: Manager,
    /// The service shown, `pipewire.service`.
    pub name: String,
    pub sheet: LogSheet,
}

impl Log {
    pub fn new(manager: Manager, name: &str, is_12h: bool) -> Log {
        let title = tr!("log-title", name = crate::services::shown_name(name));
        let sheet = LogSheet::new(title, &tr!("log-refresh"), tr!("log-reading"), is_12h);
        Log { manager, name: name.into(), sheet }
    }

    pub fn show(&mut self, read: Result<String, String>) {
        let read = read.map_err(|why| match why.is_empty() {
            true => tr!("log-unread"),
            false => format!("{}\n\n{why}", tr!("log-unread")),
        });
        self.sheet.show(read, &tr!("log-none"));
    }
}
