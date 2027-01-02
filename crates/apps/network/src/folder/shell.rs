//! The folder's command bar and details pane, for a look whose frame's glass runs under the
//! client's top.

use super::*;
use reprisekit::controls::detailspane::Facts;

/// For a wired device, a wireless one and a VPN.
pub const BIG_ICONS: [&str; 3] = ["network-wired", "network-wireless", "network-vpn"];

/// The selected row's, or the folder's own while none is. One without an outcome greys.
fn commands(row: Option<&Row>, s: &nm::Snapshot) -> Vec<(String, Option<Outcome>)> {
    let label = |verb: &Outcome| {
        Some(match verb {
            Outcome::NewWireGuard => tr!("folder-cmd-wireguard"),
            Outcome::Import => tr!("folder-cmd-import"),
            Outcome::StopHotspot(_) => tr!("folder-cmd-stop-hotspot"),
            Outcome::CreateHotspot(_) => tr!("folder-cmd-create-hotspot"),
            Outcome::Disable(_) => tr!("folder-cmd-disable"),
            Outcome::Enable(_) => tr!("folder-cmd-enable"),
            Outcome::OpenStatus(_) => tr!("folder-cmd-status"),
            Outcome::Repair(_) => tr!("folder-cmd-repair"),
            Outcome::ViewWireless(_) => tr!("folder-cmd-wireless"),
            Outcome::VpnDown(_) => tr!("folder-cmd-disconnect"),
            Outcome::VpnUp(_) => tr!("folder-cmd-connect"),
            Outcome::KeepIp6(_) => tr!("folder-cmd-keep-ip6"),
            _ => return None,
        })
    };
    (row.map_or_else(|| own_verbs(None, s).into(), |r| verbs(r, s)).into_iter())
        .filter_map(|(verb, on)| Some((label(&verb)?, on.then_some(verb))))
        .collect()
}

pub(super) fn organize(of: Option<&Row>, s: &nm::Snapshot) -> Vec<(MenuItem, Option<Outcome>)> {
    let rename = offered(of, s, |o| matches!(o, Outcome::Rename(_)));
    let row = |label: String, out: Option<Outcome>| (item(&label, out.is_some()), out);
    vec![
        row(tr!("folder-rename"), rename),
        row(tr!("folder-delete"), delete(of, s)),
        row(tr!("folder-properties"), properties(of, s)),
        (MenuItem::Separator, None),
        row(tr!("folder-saved-keys"), Some(Outcome::SavedKeys)),
    ]
}

fn facts(row: Option<&Row>, s: &nm::Snapshot, shown: usize, icon: Option<&Canvas>) -> Facts {
    let icon = icon.cloned();
    let fact = |name: String, value: String| (name, value);
    if !s.nm_running {
        return Facts { icon, title: tr!("folder-nm-not-running"), ..Facts::default() };
    }
    match row {
        Some(Row::Device(path)) => match s.devices.iter().find(|d| &d.path == path) {
            Some(d) => Facts {
                icon,
                title: d.name().to_string(),
                subtitle: type_lan(),
                rows: vec![
                    fact(tr!("folder-fact-status"), device_status(d)),
                    fact(tr!("folder-fact-device"), d.product.clone()),
                ],
            },
            None => Facts::default(),
        },
        Some(Row::Vpn(conn)) => match s.vpns.iter().find(|v| &v.conn_path == conn) {
            Some(v) => Facts {
                icon,
                title: v.name.clone(),
                subtitle: type_vpn(),
                rows: vec![
                    fact(tr!("folder-fact-status"), vpn_status(v)),
                    fact(tr!("folder-fact-type"), nm::vpn_kind_label(&v.kind)),
                ],
            },
            None => Facts::default(),
        },
        None => Facts {
            icon,
            title: tr!("network-title"),
            subtitle: tr!("folder-items", count = shown),
            rows: Vec::new(),
        },
    }
}

impl Folder {
    pub(super) fn sync_shell(&mut self, s: &nm::Snapshot) {
        let row = self.selected_row().cloned();
        let big = match &row {
            Some(Row::Device(path)) => match s.devices.iter().find(|d| &d.path == path) {
                Some(d) if d.kind == nm::Kind::Wifi => Some(1),
                _ => Some(0),
            },
            Some(Row::Vpn(_)) => Some(2),
            None => None,
        };
        let small = (row.as_ref())
            .and(self.list.selected())
            .and_then(|i| self.list.view.rows.get(i))
            .and_then(|r| r.icon.as_deref());
        let icon = match big {
            Some(i) => self.big_icons[i].as_ref().or(small),
            None => self.folder_icon.as_ref(),
        };
        let f = facts(row.as_ref(), s, self.rows.len(), icon);
        self.shell.details.facts = f;
        let commands = commands(row.as_ref(), s).into_iter().map(|(l, out)| (l, false, out));
        self.set_commands(Some(tr!("folder-cmd-organize")), commands);
    }
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
