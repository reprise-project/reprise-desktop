//! The Status sheet's Details box: what NetworkManager reports for the device as it opens, one
//! property per row (the physical address, the IPv4 address, mask and gateway, the DHCP lease,
//! each name server and IPv6 address). It does not follow later changes.

use reprisekit::classic::widgets::{BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::{kit_tr, tr};

use crate::nm;

const W: i32 = 470;
const MARGIN: i32 = 12;
const LABEL_W: i32 = 150;
const VALUE_X: i32 = MARGIN + LABEL_W + 6;
const VALUE_W: i32 = W - MARGIN - VALUE_X;
const TOP: i32 = 34;
const ROW_H: i32 = 17;
const BUTTON_GAP_Y: i32 = 16;

/// Item ids for the rows; a device with more rows shows the first ones.
const LABELS: [&str; 16] = [
    "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10", "l11", "l12", "l13", "l14",
    "l15",
];
const VALUES: [&str; 16] = [
    "v0", "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8", "v9", "v10", "v11", "v12", "v13", "v14",
    "v15",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    Close,
}

pub struct Details {
    pub form: Form,
    pub client: (i32, i32),
}

impl Details {
    pub fn new(d: &nm::Device) -> Details {
        let rows = rows(d, &when);
        let mut items = vec![Item::label_at(
            "heading",
            MARGIN,
            MARGIN,
            W - 2 * MARGIN,
            &tr!("details-heading"),
        )];
        for (k, (label, value)) in rows.iter().take(LABELS.len()).enumerate() {
            let y = TOP + k as i32 * ROW_H;
            items.push(Item::label_at(LABELS[k], MARGIN, y, LABEL_W, label));
            items.push(Item::label_at(VALUES[k], VALUE_X, y, VALUE_W, value));
        }
        let shown = rows.len().min(LABELS.len()) as i32;
        let btn_y = TOP + shown * ROW_H + BUTTON_GAP_Y;
        items.push(Item::button(
            "close",
            Rect::new(W - MARGIN - BUTTON_W, btn_y, BUTTON_W, BUTTON_H),
            &kit_tr!("close"),
            true,
            true,
        ));
        let mut form = Form::new(items);
        let top = btn_y - form::BAND_ABOVE;
        form.band = Some(Rect::new(0, top, W, btn_y + BUTTON_H + MARGIN - top));
        form.focus_id("close");
        Details {
            form,
            client: (W, btn_y + BUTTON_H + MARGIN),
        }
    }

    pub fn title() -> String {
        tr!("details-title")
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Pressed("close") | form::Event::Default | form::Event::Cancel => {
                Outcome::Close
            }
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }
}

/// A lease time in the LC_TIME locale's short date and clock.
fn when(secs: i64) -> String {
    let tm = reprisefs::locale::localtime(secs);
    tr!(
        "details-when",
        date = reprisefs::locale::short_date(&tm),
        time = reprisefs::locale::short_time(&tm)
    )
}

/// The box's rows, label and value; a second name server's row has no label. `when` writes a
/// lease time.
fn rows(d: &nm::Device, when: &dyn Fn(i64) -> String) -> Vec<(String, String)> {
    let mut out = vec![(tr!("details-mac"), d.mac.clone())];
    let mask = (d.ip4.as_ref())
        .map(|ip| nm::subnet_mask(ip.prefix))
        .unwrap_or_default();
    let ip = d.ip4.clone().unwrap_or_default();
    out.push((tr!("details-dhcp"), yes_no(ip.dhcp)));
    out.push((tr!("details-ip"), ip.addr.clone()));
    out.push((tr!("details-mask"), mask));
    if let Some(lease) = &ip.lease {
        out.push((tr!("details-lease-obtained"), when(lease.obtained)));
        out.push((tr!("details-lease-expires"), when(lease.expires)));
    }
    out.push((tr!("details-gateway"), ip.gateway.clone()));
    if let Some(lease) = ip.lease.as_ref().filter(|l| !l.server.is_empty()) {
        out.push((tr!("details-dhcp-server"), lease.server.clone()));
    }
    let mut dns = ip.dns.iter();
    out.push((tr!("details-dns"), dns.next().cloned().unwrap_or_default()));
    out.extend(dns.map(|s| (String::new(), s.clone())));
    for a in &d.ip6 {
        let label = match a.link_local() {
            true => tr!("details-ip6-link-local"),
            false => tr!("details-ip6"),
        };
        out.push((label, a.addr.clone()));
    }
    out
}

fn yes_no(on: bool) -> String {
    match on {
        true => tr!("details-yes"),
        false => tr!("details-no"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn wired() -> nm::Device {
        nm::Device {
            path: "/dev/2".into(),
            iface: "enp3s0".into(),
            shell_name: "Local Area Connection".into(),
            state: nm::State::Connected,
            managed: true,
            carrier: true,
            mac: "52:54:00:12:34:56".into(),
            ip4: Some(nm::Ip4 {
                addr: "192.168.1.241".into(),
                prefix: 24,
                gateway: "192.168.1.1".into(),
                dns: vec!["192.168.1.1".into(), "9.9.9.9".into()],
                dhcp: true,
                lease: Some(nm::Lease {
                    obtained: 1_000,
                    expires: 87_400,
                    server: "192.168.1.1".into(),
                }),
            }),
            ip6: vec![
                nm::Ip6 {
                    addr: "2001:db8::241".into(),
                    prefix: 64,
                },
                nm::Ip6 {
                    addr: "fe80::5054:ff:fe12:3456".into(),
                    prefix: 64,
                },
            ],
            ..nm::Device::default()
        }
    }

    #[test]
    fn the_rows_list_the_address_lease_name_servers_and_ipv6() {
        let at = |s: i64| format!("t{s}");
        let got = rows(&wired(), &at);
        let want = [
            ("Physical Address", "52:54:00:12:34:56"),
            ("DHCP Enabled", "Yes"),
            ("IPv4 Address", "192.168.1.241"),
            ("Subnet Mask", "255.255.255.0"),
            ("Lease Obtained", "t1000"),
            ("Lease Expires", "t87400"),
            ("Default Gateway", "192.168.1.1"),
            ("DHCP Server", "192.168.1.1"),
            ("DNS Servers", "192.168.1.1"),
            ("", "9.9.9.9"),
            ("IPv6 Address", "2001:db8::241"),
            ("Link-local IPv6 Address", "fe80::5054:ff:fe12:3456"),
        ];
        let want: Vec<(String, String)> = (want.iter())
            .map(|(l, v)| (l.to_string(), v.to_string()))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn a_static_address_has_no_lease_rows() {
        let mut d = wired();
        if let Some(ip) = &mut d.ip4 {
            ip.dhcp = false;
            ip.lease = None;
        }
        let got = rows(&d, &|s| s.to_string());
        let labels: Vec<&str> = got.iter().map(|(l, _)| l.as_str()).collect();
        assert!(!labels.contains(&"Lease Obtained"), "{labels:?}");
        assert!(!labels.contains(&"DHCP Server"), "{labels:?}");
        assert_eq!(got[1].1, "No", "DHCP Enabled");
    }

    #[test]
    fn close_enter_and_escape_close_the_box() {
        let mut b = Details::new(&wired());
        for ev in [
            form::Event::Pressed("close"),
            form::Event::Default,
            form::Event::Cancel,
        ] {
            assert_eq!(b.event(ev), Outcome::Close);
        }
    }

    #[test]
    fn the_box_grows_with_its_rows_and_stops_at_sixteen() {
        let short = Details::new(&nm::Device::default());
        let long = Details::new(&wired());
        assert!(long.client.1 > short.client.1);
        let mut many = wired();
        if let Some(ip) = &mut many.ip4 {
            ip.dns = (0..40).map(|n| format!("10.0.0.{n}")).collect();
        }
        let capped = Details::new(&many);
        assert_eq!(
            capped.client.1,
            TOP + 16 * ROW_H + BUTTON_GAP_Y + BUTTON_H + MARGIN
        );
    }

    /// The box fits its text, the longest addresses included, under every interface and text size.
    #[test]
    fn the_details_box_fits_its_text() {
        let mut d = wired();
        if let Some(ip) = &mut d.ip4 {
            ip.addr = "192.168.100.241".into();
            ip.gateway = "192.168.100.254".into();
            ip.dns = vec!["192.168.100.254".into()];
        }
        d.ip6[0].addr = "2a02:8109:b6c0:1d00:a5b4:c3d2:e1f0:9876".into();
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            vec![("details".to_string(), Details::new(&d).form)]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }
}
