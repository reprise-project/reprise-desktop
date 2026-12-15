//! A wired connection's TCP/IP Properties, from its Status sheet: whether the profile takes its
//! IPv4 address and name servers from DHCP or uses the ones typed here. A typed address takes the
//! name servers with it. Name servers past the second stay as the profile has them. OK greys while
//! a field holds no valid address, and waits for NetworkManager before the sheet closes.

use std::net::Ipv4Addr;

use reprisekit::classic::widgets::{BUTTON_GAP, BUTTON_H, BUTTON_W};
use reprisekit::controls::form::{self, Form, Item};
use reprisekit::raster::Rect;
use reprisekit::{kit_tr, tr};

use crate::nm::ProfileIp4;

const W: i32 = 360;
const MARGIN: i32 = 12;
const INDENT: i32 = 32;
const LABEL_W: i32 = 136;
const FIELD_X: i32 = 172;
const FIELD_W: i32 = W - MARGIN - FIELD_X;
const FIELD_H: i32 = 20;
const LABEL_DY: i32 = 4;
const INTRO_LINES: i32 = 3;
const LINE_H: i32 = 13;
const AUTO_IP_Y: i32 = MARGIN + INTRO_LINES * LINE_H + 9;
const MANUAL_IP_Y: i32 = AUTO_IP_Y + 20;
const IP_Y: i32 = MANUAL_IP_Y + 20;
const ROW_STEP: i32 = 26;
const AUTO_DNS_Y: i32 = IP_Y + 3 * ROW_STEP + 8;
const MANUAL_DNS_Y: i32 = AUTO_DNS_Y + 20;
const DNS_Y: i32 = MANUAL_DNS_Y + 20;
const BTN_Y: i32 = DNS_Y + 2 * ROW_STEP + 14;
const CANCEL_X: i32 = W - MARGIN - BUTTON_W;
const OK_X: i32 = CANCEL_X - BUTTON_GAP - BUTTON_W;

const IP_FIELDS: [&str; 6] = ["addr_l", "addr", "mask_l", "mask", "gateway_l", "gateway"];
const DNS_FIELDS: [&str; 4] = ["dns1_l", "dns1", "dns2_l", "dns2"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    None,
    Redraw,
    /// OK on a change; OK with nothing changed is [`Outcome::Cancel`].
    Save(ProfileIp4),
    Cancel,
}

/// The sheet's model; the host owns the window. `device` is the device whose Status sheet opened
/// it, `conn_path` the profile it edits.
pub struct IpProps {
    pub device: String,
    pub conn_path: String,
    opened: ProfileIp4,
    /// OK went out and NetworkManager has not answered yet.
    saving: bool,
    pub form: Form,
    pub client: (i32, i32),
}

impl IpProps {
    pub fn new(device: &str, conn_path: &str, ip4: &ProfileIp4) -> IpProps {
        let label = |id, y, text: &str| Item::label_at(id, INDENT, y + LABEL_DY, LABEL_W, text);
        let field =
            |id, y, text: &str| Item::edit(id, Rect::new(FIELD_X, y, FIELD_W, FIELD_H), text, true);
        let intro = tr!("ipprops-intro");
        let intro: Vec<&str> = intro.lines().collect();
        let dns = |k: usize| ip4.dns.get(k).map(String::as_str).unwrap_or("");
        let mask = match ip4.manual {
            true => crate::nm::subnet_mask(ip4.prefix),
            false => String::new(),
        };
        let row = |k: i32| k * ROW_STEP;
        let items = vec![
            Item::lines_at("intro", MARGIN, MARGIN, W - 2 * MARGIN, &intro),
            Item::radio("auto_ip", MARGIN, AUTO_IP_Y, &tr!("ipprops-auto-ip"), "ip")
                .checked(!ip4.manual),
            Item::radio(
                "manual_ip",
                MARGIN,
                MANUAL_IP_Y,
                &tr!("ipprops-manual-ip"),
                "ip",
            )
            .checked(ip4.manual),
            label("addr_l", IP_Y, &tr!("ipprops-address")),
            field("addr", IP_Y, &ip4.addr),
            label("mask_l", IP_Y + row(1), &tr!("ipprops-mask")),
            field("mask", IP_Y + row(1), &mask),
            label("gateway_l", IP_Y + row(2), &tr!("ipprops-gateway")),
            field("gateway", IP_Y + row(2), &ip4.gateway),
            Item::radio(
                "auto_dns",
                MARGIN,
                AUTO_DNS_Y,
                &tr!("ipprops-auto-dns"),
                "dns",
            )
            .checked(!ip4.own_dns),
            Item::radio(
                "manual_dns",
                MARGIN,
                MANUAL_DNS_Y,
                &tr!("ipprops-manual-dns"),
                "dns",
            )
            .checked(ip4.own_dns),
            label("dns1_l", DNS_Y, &tr!("ipprops-dns1")),
            field("dns1", DNS_Y, dns(0)),
            label("dns2_l", DNS_Y + row(1), &tr!("ipprops-dns2")),
            field("dns2", DNS_Y + row(1), dns(1)),
            Item::button(
                "ok",
                Rect::new(OK_X, BTN_Y, BUTTON_W, BUTTON_H),
                &kit_tr!("ok"),
                true,
                true,
            ),
            Item::button_at(
                "cancel",
                CANCEL_X,
                BTN_Y,
                BUTTON_W,
                &kit_tr!("cancel"),
                true,
            ),
        ];
        let mut form = Form::new(items);
        let top = BTN_Y - form::BAND_ABOVE;
        form.band = Some(Rect::new(0, top, W, BTN_Y + BUTTON_H + MARGIN - top));
        let mut p = IpProps {
            device: device.to_string(),
            conn_path: conn_path.to_string(),
            opened: ip4.clone(),
            saving: false,
            form,
            client: (W, BTN_Y + BUTTON_H + MARGIN),
        };
        p.sync();
        p.form
            .focus_id(if ip4.manual { "manual_ip" } else { "auto_ip" });
        p
    }

    pub fn title() -> String {
        tr!("ipprops-title")
    }

    /// OK went out (`true`) or came back refused (`false`): OK greys while NetworkManager answers.
    pub fn set_saving(&mut self, saving: bool) {
        self.saving = saving;
        self.sync();
    }

    pub fn saving(&self) -> bool {
        self.saving
    }

    fn manual(&self) -> bool {
        self.form.checked("manual_ip") == Some(true)
    }

    fn own_dns(&self) -> bool {
        self.manual() || self.form.checked("manual_dns") == Some(true)
    }

    /// The profile's setting as the fields hold it, None while one holds no valid address.
    fn typed(&self) -> Option<ProfileIp4> {
        let field = |id| self.form.edit_text(id).trim().to_string();
        let manual = self.manual();
        let (addr, prefix, gateway) = match manual {
            true => {
                let addr = field("addr");
                addr.parse::<Ipv4Addr>().ok()?;
                let prefix = mask_prefix(&field("mask"))?;
                let gateway = field("gateway");
                if !gateway.is_empty() {
                    gateway.parse::<Ipv4Addr>().ok()?;
                }
                (addr, prefix, gateway)
            }
            false => (String::new(), 0, String::new()),
        };
        let typed: Vec<String> = match self.own_dns() {
            true => [field("dns1"), field("dns2")]
                .into_iter()
                .filter(|d| !d.is_empty())
                .collect(),
            false => vec![],
        };
        // A server the profile already names passes as it is, such as one with a DoT server name.
        let bad = |d: &String| d.parse::<Ipv4Addr>().is_err() && !self.opened.dns.contains(d);
        if typed.iter().any(bad) {
            return None;
        }
        // Under DHCP, typed name servers left empty mean DHCP's.
        let own_dns = manual || !typed.is_empty();
        let dns = match own_dns {
            true => {
                let rest = self.opened.dns.iter().skip(2).cloned();
                typed.into_iter().chain(rest).collect()
            }
            false if !self.opened.own_dns => self.opened.dns.clone(),
            false => vec![],
        };
        Some(ProfileIp4 {
            manual,
            addr,
            prefix,
            gateway,
            dns,
            own_dns,
        })
    }

    /// Greys the fields the radios leave unused, Obtain DNS automatically under a typed address,
    /// and OK while a field is not valid or NetworkManager has not answered.
    fn sync(&mut self) {
        let manual = self.manual();
        if manual && self.form.checked("auto_dns") == Some(true) {
            self.form.set_check("auto_dns", false);
            self.form.set_check("manual_dns", true);
        }
        self.form.set_enabled("auto_dns", !manual);
        for id in IP_FIELDS {
            self.form.set_enabled(id, manual);
        }
        let own_dns = self.own_dns();
        for id in DNS_FIELDS {
            self.form.set_enabled(id, own_dns);
        }
        let valid = self.typed().is_some() && !self.saving;
        let focused = self.form.focus() == self.form.index_of("ok");
        self.form.set_enabled("ok", valid);
        // A greyed button is no tab stop, so the focus cannot stay on it.
        if focused && !valid {
            self.form.focus_edge(false);
        }
    }

    pub fn event(&mut self, ev: form::Event) -> Outcome {
        match ev {
            form::Event::Changed(_) => {
                self.sync();
                Outcome::Redraw
            }
            form::Event::Pressed("ok") | form::Event::Default => {
                if self.saving {
                    return Outcome::None;
                }
                match self.typed() {
                    Some(ip4) if ip4 == self.opened => Outcome::Cancel,
                    Some(ip4) => Outcome::Save(ip4),
                    None => Outcome::None,
                }
            }
            form::Event::Pressed("cancel") | form::Event::Cancel => Outcome::Cancel,
            form::Event::Redraw => Outcome::Redraw,
            _ => Outcome::None,
        }
    }
}

/// The prefix length a dotted subnet mask stands for: its ones must be contiguous and lead.
fn mask_prefix(mask: &str) -> Option<u8> {
    let bits = u32::from(mask.parse::<Ipv4Addr>().ok()?);
    let ones = bits.leading_ones();
    (ones > 0 && ones + bits.trailing_zeros() == 32).then_some(ones as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reprisekit::controls::form::Key;

    fn dhcp() -> ProfileIp4 {
        ProfileIp4::default()
    }

    fn fixed() -> ProfileIp4 {
        ProfileIp4 {
            manual: true,
            addr: "192.168.1.50".into(),
            prefix: 24,
            gateway: "192.168.1.1".into(),
            dns: vec!["192.168.1.1".into()],
            own_dns: true,
        }
    }

    fn type_into(p: &mut IpProps, id: &str, text: &str) {
        p.form.focus_id(id);
        p.form.select_edit_text(id);
        let ev = p.form.key(Key::Backspace);
        p.event(ev);
        for ch in text.chars() {
            let ev = p.form.key(Key::Char(ch));
            p.event(ev);
        }
    }

    fn pick(p: &mut IpProps, id: &str) {
        p.form.focus_id(id);
        let ev = p.form.key(Key::Space);
        p.event(ev);
    }

    fn enabled(p: &IpProps, id: &str) -> bool {
        match &p.form.item(id).unwrap().control {
            form::Control::Edit { enabled, .. }
            | form::Control::Radio { enabled, .. }
            | form::Control::Button { enabled, .. } => *enabled,
            other => panic!("{id} is {other:?}"),
        }
    }

    #[test]
    fn ok_with_nothing_changed_cancels() {
        let dot = ProfileIp4 {
            dns: vec!["1.1.1.1#dns.example".into()],
            ..fixed()
        };
        for ip4 in [dhcp(), fixed(), dot] {
            let mut p = IpProps::new("/dev/2", "/settings/1", &ip4);
            assert_eq!(p.event(form::Event::Default), Outcome::Cancel, "{ip4:?}");
        }
    }

    #[test]
    fn a_dhcp_profile_greys_the_address_and_name_server_fields() {
        let p = IpProps::new("/dev/2", "/settings/1", &dhcp());
        for id in ["addr", "mask", "gateway", "dns1", "dns2"] {
            assert!(!enabled(&p, id), "{id} greys");
        }
        assert!(enabled(&p, "auto_dns"));
    }

    #[test]
    fn a_typed_address_saves_a_manual_profile_with_its_name_servers() {
        let mut p = IpProps::new("/dev/2", "/settings/1", &dhcp());
        pick(&mut p, "manual_ip");
        assert!(
            !enabled(&p, "auto_dns"),
            "a typed address takes typed name servers"
        );
        assert!(!enabled(&p, "ok"), "OK greys with no address");
        type_into(&mut p, "addr", "10.0.0.5");
        type_into(&mut p, "mask", "255.255.255.0");
        type_into(&mut p, "gateway", "10.0.0.1");
        type_into(&mut p, "dns1", "1.1.1.1");
        assert!(enabled(&p, "ok"));
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save(ProfileIp4 {
                manual: true,
                addr: "10.0.0.5".into(),
                prefix: 24,
                gateway: "10.0.0.1".into(),
                dns: vec!["1.1.1.1".into()],
                own_dns: true,
            })
        );
    }

    #[test]
    fn name_servers_alone_keep_the_address_automatic() {
        let mut p = IpProps::new("/dev/2", "/settings/1", &dhcp());
        pick(&mut p, "manual_dns");
        assert!(!enabled(&p, "addr"));
        type_into(&mut p, "dns1", "9.9.9.9");
        type_into(&mut p, "dns2", "1.0.0.1");
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save(ProfileIp4 {
                dns: vec!["9.9.9.9".into(), "1.0.0.1".into()],
                own_dns: true,
                ..dhcp()
            })
        );
    }

    #[test]
    fn ok_greys_on_a_bad_address_mask_or_name_server() {
        for (id, bad) in [
            ("addr", "10.0.0"),
            ("mask", "255.0.255.0"),
            ("mask", "0.0.0.0"),
            ("gateway", "gateway"),
            ("dns1", "1.1.1.1.1"),
        ] {
            let mut p = IpProps::new("/dev/2", "/settings/1", &fixed());
            type_into(&mut p, id, bad);
            assert!(!enabled(&p, "ok"), "{id} = {bad}");
            assert_eq!(p.event(form::Event::Default), Outcome::None, "{id} = {bad}");
        }
    }

    #[test]
    fn going_back_to_dhcp_keeps_name_servers_past_the_second() {
        let mut ip4 = fixed();
        ip4.dns = vec!["1.1.1.1".into(), "1.0.0.1".into(), "9.9.9.9".into()];
        let mut p = IpProps::new("/dev/2", "/settings/1", &ip4);
        pick(&mut p, "auto_ip");
        assert!(enabled(&p, "auto_dns"));
        assert_eq!(
            p.event(form::Event::Default),
            Outcome::Save(ProfileIp4 {
                dns: ip4.dns.clone(),
                own_dns: true,
                ..dhcp()
            }),
            "the name servers stay typed until Obtain DNS automatically is picked"
        );
        pick(&mut p, "auto_dns");
        assert_eq!(p.event(form::Event::Default), Outcome::Save(dhcp()));
    }

    #[test]
    fn dhcp_with_no_typed_name_servers_takes_dhcps() {
        let none = ProfileIp4 {
            dns: vec![],
            ..fixed()
        };
        let mut p = IpProps::new("/dev/2", "/settings/1", &none);
        pick(&mut p, "auto_ip");
        assert_eq!(p.event(form::Event::Default), Outcome::Save(dhcp()));
    }

    #[test]
    fn ok_waits_for_networkmanager() {
        let mut p = IpProps::new("/dev/2", "/settings/1", &dhcp());
        pick(&mut p, "manual_dns");
        type_into(&mut p, "dns1", "9.9.9.9");
        p.set_saving(true);
        assert!(!enabled(&p, "ok"));
        assert_eq!(p.event(form::Event::Default), Outcome::None);
        p.set_saving(false);
        assert!(matches!(p.event(form::Event::Default), Outcome::Save(_)));
    }

    #[test]
    fn masks_read_as_prefix_lengths() {
        assert_eq!(mask_prefix("255.255.255.0"), Some(24));
        assert_eq!(mask_prefix("255.255.254.0"), Some(23));
        assert_eq!(mask_prefix("255.255.255.255"), Some(32));
        assert_eq!(mask_prefix("255.0.255.0"), None);
        assert_eq!(mask_prefix("0.0.0.0"), None);
        assert_eq!(mask_prefix("24"), None);
    }

    #[test]
    fn the_tcp_ip_title_fits_the_box_in_every_interface() {
        use reprisekit::{frame::Chrome, interface::Interface};
        reprisekit::pins::fonts();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = reprisekit::interfaces::theme_for(i);
            let fit = reprisekit::look::caption_fit(&theme, &IpProps::title(), Chrome::DIALOG);
            assert!(fit <= W, "{i:?}: the title fits {W} px, needs {fit}");
        }
    }

    /// The sheet fits its text under every interface and text size.
    #[test]
    fn the_tcp_ip_sheet_fits_its_text() {
        let over = reprisekit::interfaces::form_overflows(|_, _, _| {
            vec![(
                "ipprops".to_string(),
                IpProps::new("/dev/2", "/settings/1", &fixed()).form,
            )]
        });
        assert!(over.is_empty(), "{}", over.join("\n"));
    }
}
