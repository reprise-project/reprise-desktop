//! Connect to Server connecting, and the password box for SMB and SFTP.

use crate::interfaces;
use crate::layout::{form_box, named_rows};
use reprisekit::controls::form;
use reprisekit::controls::netconnect::{self, Login};
use reprisekit::raster::Canvas;
use reprisekit::theme::Theme;

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![
        ("Classic".to_string(), interfaces::classic()),
        ("Blue".to_string(), interfaces::blue_theme(reprisekit::blue::Variant::ALL[0])),
    ];
    for mode in [reprisekit::glass::Mode::Light, reprisekit::glass::Mode::Dark] {
        let g = reprisekit::glass::Settings { mode, ..Default::default() };
        let t = interfaces::glass(&g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

fn lines(s: &str) -> Vec<String> {
    s.lines().map(str::to_string).collect()
}

fn forms() -> Vec<(form::Form, (i32, i32))> {
    let mut connect = netconnect::connect_form(
        &lines(
            "Type the address of a shared folder or a server, for example\nsmb://server/share or sftp://user@server/folder.",
        ),
        "smb://nas/public",
        None,
    );
    netconnect::set_busy(&mut connect, true, "Connecting to nas...");
    let smb = lines(
        "Authentication Required\nEnter user and password for share \u{201c}private\u{201d} on \u{201c}nas\u{201d}:",
    );
    let mut retry = netconnect::login_form(
        &Login {
            lines: &smb,
            user: "alice",
            asks_user: true,
            domain: Some(""),
            can_remember: true,
        },
        None,
    );
    retry.set_text(netconnect::STATUS, &netconnect::wrong());
    let ssh = lines("Enter password for \u{201c}bob\u{201d} on \u{201c}box\u{201d}:");
    let sftp = netconnect::login_form(
        &Login { lines: &ssh, user: "bob", asks_user: false, domain: None, can_remember: false },
        None,
    );
    vec![
        (connect, netconnect::CONNECT_CLIENT),
        (retry, netconnect::login_client(true)),
        (sftp, netconnect::login_client(false)),
    ]
}

pub fn render(s: i32) -> Canvas {
    let forms = forms();
    named_rows(s, 90, &looks(), |theme, text| {
        forms.iter().map(|(f, client)| form_box(theme, text, *client, f)).collect()
    })
}
