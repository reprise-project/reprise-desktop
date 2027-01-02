//! The folder's command bar and details pane, for a look whose frame's glass runs under the
//! client's top.

use super::*;
use reprisekit::controls::detailspane::Facts;

/// Add a printer, then the selected printer's tasks as the task pane lists them, less those
/// Organize holds.
fn commands(p: Option<&Printer>, s: &Snapshot) -> Vec<(String, bool, Option<Outcome>)> {
    let mut c = vec![(tr!("folder-cmd-add"), s.running, Some(Outcome::Add))];
    let Some(p) = p else {
        return c;
    };
    for (_, on, act) in actions(p, s, false) {
        let label = match &act {
            Some(Outcome::Open(_)) => tr!("folder-cmd-open"),
            Some(Outcome::Do(Cmd::SetDefault(_))) => tr!("folder-cmd-default"),
            Some(Outcome::Do(Cmd::Pause(_))) => tr!("folder-cmd-pause"),
            Some(Outcome::Do(Cmd::Resume(_))) => tr!("folder-cmd-resume"),
            Some(Outcome::Do(Cmd::CancelAll(_))) => tr!("folder-cmd-cancel-all"),
            Some(Outcome::Sharing(_)) => tr!("folder-cmd-share"),
            _ => continue,
        };
        c.push((label, on, act));
    }
    c
}

pub(super) fn organize(
    name: Option<&str>,
    prompts: cups::Prompts,
) -> Vec<(MenuItem, Option<Outcome>)> {
    let row = |label: String, act: Option<Outcome>| {
        let shield = asks_admin(&act, prompts);
        (item(&label, act.is_some()).shield(shield), act)
    };
    let out = |o: fn(String) -> Outcome| name.map(|n| o(n.to_string()));
    vec![
        row(tr!("folder-rename"), name.map(|_| Outcome::EditName)),
        row(tr!("folder-delete"), out(Outcome::Delete)),
        row(tr!("folder-properties"), out(Outcome::Properties)),
    ]
}

fn facts(p: Option<&Printer>, s: &Snapshot, shown: usize, icon: Option<&Canvas>) -> Facts {
    let icon = icon.cloned();
    if let Some((title, _)) = down(s).into_iter().next() {
        return Facts { icon, title, ..Facts::default() };
    }
    let Some(p) = p else {
        return Facts {
            icon,
            title: tr!("folder-printers"),
            subtitle: tr!("folder-items", count = shown),
            rows: Vec::new(),
        };
    };
    let subtitle = match s.default.as_deref() == Some(p.name.as_str()) {
        true => tr!("folder-default-printer"),
        false => p.status_word(),
    };
    let docs = s.documents_of(&p.name).count();
    let mut rows = vec![
        (tr!("folder-fact-status"), p.status_word()),
        (tr!("folder-fact-documents"), docs.to_string()),
    ];
    if !p.make_model.is_empty() {
        rows.push((tr!("folder-fact-model"), p.make_model.clone()));
    }
    if !p.location.is_empty() {
        rows.push((tr!("folder-fact-location"), p.location.clone()));
    }
    Facts { icon, title: p.name.clone(), subtitle, rows }
}

fn scanner_pane_facts(d: &Device, label: String, icon: Option<&Canvas>) -> Facts {
    let rows = (scanner_facts(d).into_iter())
        .filter_map(|(f, value)| {
            let name = match f {
                ScannerFact::Maker => tr!("folder-fact-maker"),
                ScannerFact::Model => tr!("folder-fact-model"),
                ScannerFact::Kind => return None,
                ScannerFact::Device => tr!("folder-fact-device"),
            };
            Some((name, value.to_string()))
        })
        .collect();
    Facts { icon: icon.cloned(), title: label, subtitle: d.kind.trim().to_string(), rows }
}

impl Folder {
    pub(super) fn sync_shell(&mut self, s: &Snapshot) {
        let p = self.selected(s);
        let small = (self.list.selected())
            .and_then(|i| self.list.view.rows.get(i))
            .and_then(|r| r.icon.as_deref());
        let f = match self.selected_scanner() {
            Some(d) => {
                let icon = self.scanner_pane_icon.as_ref().or(small);
                scanner_pane_facts(d, self.scanner_label(d), icon)
            }
            None => {
                let shown = self.names.len() + self.shown_scanners.len();
                let small = p.and(small);
                facts(p, s, shown, self.folder_icon.as_ref().or(small))
            }
        };
        self.shell.details.facts = f;
        let organize = s.running.then(|| tr!("folder-cmd-organize"));
        let prompts = p.map_or(self.prompts, |p| self.prompts_for(&p.name, s));
        let commands = (commands(p, s).into_iter())
            .map(|(label, on, act)| (label, asks_admin(&act, prompts), act.filter(|_| on)));
        self.set_commands(organize, commands);
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
