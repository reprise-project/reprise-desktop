use super::*;

/// `GET /v2/snaps` and `GET /v2/find?select=refresh` as snapd 2.78 answered them, the installed
/// list cut to the two snaps the tests use. `change-done.json` is the refresh of that update.
const INSTALLED: &str = include_str!("snaps.json");
const REFRESHES: &str = include_str!("find-refresh.json");

fn installed() -> HashMap<String, String> {
    parse_installed(INSTALLED.as_bytes()).unwrap()
}

#[test]
fn refreshes_take_the_installed_version_and_name_the_publisher_and_download_size() {
    let ups = parse_refreshes(REFRESHES.as_bytes(), &installed()).unwrap();
    let size = reprisefs::props::short_size(70086656);
    assert_eq!(
        ups,
        [Update {
            id: "core24".into(),
            name: "Core 24 base snap".into(),
            current: "20260410".into(),
            version: "20261106".into(),
            summary: tr!(
                "update-from-size",
                origin = "Canonical",
                size = size.as_str()
            ),
            kind: Kind::Normal,
            origin: Origin::Snap,
        }]
    );
    assert_eq!(ups[0].version_cell(), "20260410 → 20261106");
}

#[test]
fn a_refresh_without_a_title_publisher_name_or_installed_version_falls_back() {
    let reply = r#"{"type":"sync","status-code":200,"status":"OK","result":[
{"name":"tinytool","publisher":{"id":"p","username":"someone","display-name":""},"version":"2.0"},
{"name":"bare","version":"1.1","download-size":2048}]}"#;
    let ups = parse_refreshes(reply.as_bytes(), &installed()).unwrap();
    let cells: Vec<_> = (ups.iter())
        .map(|u| (u.name.as_str(), u.current.as_str(), u.summary.clone()))
        .collect();
    let size = reprisefs::props::short_size(2048);
    assert_eq!(
        cells,
        [
            ("tinytool", "", tr!("update-from", origin = "someone")),
            ("bare", "", tr!("snap-size", size = size.as_str())),
        ]
    );
}

#[test]
fn no_refreshes_is_an_empty_list() {
    let empty =
        r#"{"type":"sync","status-code":200,"status":"OK","result":[],"sources":["store"]}"#;
    assert_eq!(
        parse_refreshes(empty.as_bytes(), &installed()),
        Ok(Vec::new())
    );
    let none = r#"{"type":"error","status-code":404,"status":"Not Found","result":{"message":"no snaps found","kind":"snap-not-found"}}"#;
    assert_eq!(
        parse_refreshes(none.as_bytes(), &installed()),
        Ok(Vec::new())
    );
}

#[test]
fn a_store_error_is_said_as_a_sentence() {
    let offline = r#"{"type":"error","status-code":500,"status":"Internal Server Error","result":{"message":"cannot list updates: persistent network error","kind":""}}"#;
    assert_eq!(
        parse_refreshes(offline.as_bytes(), &installed()),
        Err(Error::Failed(
            "Cannot list updates: persistent network error.".into()
        ))
    );
    assert_eq!(
        parse_refreshes(b"<html>", &installed()),
        Err(Error::Failed(tr!("snap-unreadable")))
    );
}

#[test]
fn a_refresh_starts_a_change_or_reports_a_dismissed_prompt() {
    let started =
        r#"{"type":"async","status-code":202,"status":"Accepted","result":null,"change":"118"}"#;
    assert_eq!(parse_started(started.as_bytes()), Ok(Some("118".into())));
    let cancelled = r#"{"type":"error","status-code":403,"status":"Forbidden","result":{"message":"cancelled","kind":"auth-cancelled"}}"#;
    assert_eq!(parse_started(cancelled.as_bytes()), Err(Error::Dismissed));
    let odd = r#"{"type":"async","status-code":202,"status":"Accepted","result":null,"change":"../snaps"}"#;
    assert_eq!(
        parse_started(odd.as_bytes()),
        Err(Error::Failed(tr!("snap-unreadable"))),
        "a change id is digits"
    );
    let current = r#"{"type":"error","status-code":400,"status":"Bad Request","result":{"message":"snap \"core24\" has no updates available","kind":"snap-no-update-available"}}"#;
    assert_eq!(
        parse_started(current.as_bytes()),
        Ok(None),
        "a snap already refreshed is done"
    );
}

fn change(body: &str) -> Change {
    result(envelope(body.as_bytes()).unwrap()).unwrap()
}

#[test]
fn a_running_change_reports_its_share_done_and_the_snap_it_downloads() {
    let c = change(
        r#"{"type":"sync","status-code":200,"status":"OK","result":{"id":"118","kind":"refresh-snap","summary":"Refresh \"core24\" snap","status":"Doing","ready":false,"spawn-time":"2026-12-13T20:01:02Z","tasks":[
{"id":"1","kind":"prerequisites","summary":"Ensure prerequisites for \"core24\" are available","status":"Done","progress":{"label":"","done":1,"total":1}},
{"id":"2","kind":"download-snap","summary":"Download snap \"core24\" (2322) from channel \"latest/stable\"","status":"Doing","progress":{"label":"core24 (delta)","done":19891634,"total":39783268}},
{"id":"3","kind":"validate-snap","summary":"Fetch and check assertions for snap \"core24\" (2322)","status":"Do","progress":{"label":"","done":0,"total":1}},
{"id":"4","kind":"link-snap","summary":"Make snap \"core24\" (2322) available to the system","status":"Do","progress":{"label":"","done":0,"total":1}}
]}}"#,
    );
    assert_eq!(c.fraction(), Some(1.5 / 4.0));
    assert_eq!(c.doing(), Some("core24"));
    assert!(!c.ready);
}

#[test]
fn a_ready_change_ends_done_or_with_the_last_line_of_its_error() {
    let done = change(include_str!("change-done.json"));
    assert!(done.ready);
    assert_eq!(done.fraction(), Some(1.0));
    assert_eq!(done.outcome(), Ok(()));
    let failed = change(
        r#"{"type":"sync","result":{"id":"119","status":"Error","ready":true,"err":"cannot perform the following tasks:\n- Download snap \"core24\" (2322) from channel \"latest/stable\" (no space left on device)","tasks":[]}}"#,
    );
    assert_eq!(
        failed.outcome(),
        Err(Error::Failed(
            "Download snap \"core24\" (2322) from channel \"latest/stable\" (no space left on device)."
                .into()
        ))
    );
    let bare = change(r#"{"type":"sync","result":{"status":"Undone","ready":true}}"#);
    assert_eq!(bare.outcome(), Err(Error::Failed(tr!("snap-failed"))));
}

/// A peer that records what it was sent and answers with a fixed reply.
struct Peer {
    sent: Vec<u8>,
    reply: std::io::Cursor<Vec<u8>>,
}

impl Read for Peer {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.reply.read(buf)
    }
}

impl Write for Peer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.sent.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn peer(reply: &str) -> Peer {
    Peer {
        sent: Vec::new(),
        reply: std::io::Cursor::new(reply.as_bytes().to_vec()),
    }
}

#[test]
fn a_refresh_request_posts_json_that_may_prompt_and_reads_the_body() {
    let mut p =
        peer("HTTP/1.0 202 Accepted\r\nContent-Type: application/json\r\n\r\n{\"type\":\"async\"}");
    let body = br#"{"action":"refresh","snaps":["core24"]}"#;
    let got = exchange(&mut p, "POST", "/v2/snaps", Some(body)).unwrap();
    assert_eq!(got, b"{\"type\":\"async\"}");
    let sent = String::from_utf8(p.sent).unwrap();
    assert_eq!(
        sent,
        "POST /v2/snaps HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\n\
         Content-Length: 39\r\nX-Allow-Interaction: true\r\n\r\n\
         {\"action\":\"refresh\",\"snaps\":[\"core24\"]}"
    );
}

#[test]
fn a_reply_without_a_header_end_or_past_the_limit_is_refused() {
    assert!(exchange(&mut peer("HTTP/1.0 200 OK\r\n"), "GET", "/v2/snaps", None).is_err());
    let long = format!("HTTP/1.0 200 OK\r\n\r\n{}", "x".repeat(MAX_REPLY));
    assert!(exchange(&mut peer(&long), "GET", "/v2/snaps", None).is_err());
}

const RUNNING: &str = r#"{"type":"sync","result":{"status":"Doing","ready":false,"tasks":[{"status":"Doing","progress":{"label":"snapd","done":1,"total":2}}]}}"#;

fn ok(body: &str) -> Result<Vec<u8>, String> {
    Ok(body.as_bytes().to_vec())
}

#[test]
fn a_change_rides_out_snapd_restarting_and_gives_up_when_it_stays_unreachable() {
    let start = Instant::now();
    let at = |s: u64| start + Duration::from_secs(s);
    let down = || Err("snapd could not be reached: refused.".to_string());
    let mut f = Follow::new(start);
    assert!(matches!(
        f.next(ok(RUNNING), at(0)),
        ControlFlow::Continue(Some(_))
    ));
    assert_eq!(f.next(down(), at(1)), ControlFlow::Continue(None));
    assert_eq!(
        f.next(down(), at(1) + UNREACHABLE),
        ControlFlow::Continue(None),
        "snapd may be down for the whole limit"
    );
    assert_eq!(
        f.next(ok(include_str!("change-done.json")), at(2) + UNREACHABLE),
        ControlFlow::Break(Ok(()))
    );

    let mut f = Follow::new(start);
    assert_eq!(f.next(down(), at(0)), ControlFlow::Continue(None));
    assert!(matches!(
        f.next(ok(RUNNING), at(60)),
        ControlFlow::Continue(Some(_))
    ));
    assert_eq!(f.next(down(), at(61)), ControlFlow::Continue(None));
    assert_eq!(
        f.next(down(), at(62) + UNREACHABLE),
        ControlFlow::Break(Err(Error::Failed(
            "snapd could not be reached: refused.".into()
        ))),
        "an answer restarts the limit"
    );
}

#[test]
fn a_change_that_stops_moving_is_given_up() {
    let start = Instant::now();
    let mut f = Follow::new(start);
    assert!(matches!(
        f.next(ok(RUNNING), start),
        ControlFlow::Continue(Some(_))
    ));
    assert!(matches!(
        f.next(ok(RUNNING), start + STALL),
        ControlFlow::Continue(Some(_))
    ));
    assert_eq!(
        f.next(ok(RUNNING), start + STALL + Duration::from_secs(1)),
        ControlFlow::Break(Err(Error::Failed(tr!("snap-stalled"))))
    );
}

/// A snapd on its own socket that answers the refresh request after `answer`, starting change
/// 118 only if that reply reached the client, and reports each request line it served.
struct FakeSnapd {
    dir: PathBuf,
    socket: PathBuf,
    served: std::sync::mpsc::Receiver<String>,
}

impl FakeSnapd {
    fn start(name: &str, answer: Duration) -> Self {
        use std::io::{BufRead, BufReader};
        let dir = std::env::temp_dir().join(format!("reprise-snapd-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("snapd.socket");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let (tx, served) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let mut conn = conn.unwrap();
                let mut lines = BufReader::new(conn.try_clone().unwrap());
                let mut first = String::new();
                lines.read_line(&mut first).unwrap();
                let mut length = 0;
                loop {
                    let mut l = String::new();
                    lines.read_line(&mut l).unwrap();
                    if let Some(n) = l.strip_prefix("Content-Length: ") {
                        length = n.trim().parse().unwrap();
                    }
                    if l == "\r\n" {
                        break;
                    }
                }
                lines.read_exact(&mut vec![0; length]).unwrap();
                let first = first.trim_end().to_string();
                let body = if first.starts_with("POST") {
                    std::thread::sleep(answer);
                    r#"{"type":"async","status-code":202,"status":"Accepted","result":null,"change":"118"}"#
                } else {
                    include_str!("change-done.json")
                };
                let reply = format!("HTTP/1.0 200 OK\r\n\r\n{body}");
                if conn.write_all(reply.as_bytes()).is_ok() {
                    let _ = tx.send(first);
                }
            }
        });
        Self {
            dir,
            socket,
            served,
        }
    }
}

impl Drop for FakeSnapd {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn core24() -> Vec<Update> {
    parse_refreshes(REFRESHES.as_bytes(), &installed()).unwrap()
}

#[test]
fn a_refresh_answered_in_time_says_it_asks_snapd_from_the_stage_start_then_follows_the_change() {
    let snapd = FakeSnapd::start("in-time", Duration::ZERO);
    let mut lines = Vec::new();
    let done = install_on(
        &snapd.socket,
        Duration::from_secs(10),
        &core24(),
        &mut |fraction, line| lines.push((fraction, line)),
        || {},
    );
    assert_eq!(done, Ok(()));
    assert_eq!(
        lines.first(),
        Some(&(Some(0.0), Some(tr!("snap-asking")))),
        "the bar stands at the snap stage's start while snapd asks"
    );
    let served: Vec<String> = snapd.served.try_iter().collect();
    assert_eq!(
        served,
        ["POST /v2/snaps HTTP/1.0", "GET /v2/changes/118 HTTP/1.0"]
    );
}

#[test]
fn a_prompt_answered_after_the_timeout_still_refreshes_and_ends_once_the_change_is_done() {
    let snapd = FakeSnapd::start("late", Duration::from_millis(600));
    let (ended_tx, ended) = std::sync::mpsc::channel();
    let done = install_on(
        &snapd.socket,
        Duration::from_millis(150),
        &core24(),
        &mut |_, _| {},
        move || ended_tx.send(()).unwrap(),
    );
    assert_eq!(done, Err(Error::Failed(tr!("snap-prompt-unanswered"))));
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(10)),
        Ok(()),
        "the late answer is followed to its end"
    );
    let served: Vec<String> = snapd.served.try_iter().collect();
    assert_eq!(
        served,
        ["POST /v2/snaps HTTP/1.0", "GET /v2/changes/118 HTTP/1.0"],
        "the request stays open for the late answer"
    );
}

#[test]
fn a_second_install_while_the_prompt_is_still_open_sends_no_second_request() {
    let snapd = FakeSnapd::start("again", Duration::from_millis(600));
    let late = Duration::from_millis(150);
    let (ended_tx, ended) = std::sync::mpsc::channel();
    let first = install_on(&snapd.socket, late, &core24(), &mut |_, _| {}, move || {
        ended_tx.send(()).unwrap()
    });
    assert_eq!(first, Err(Error::Failed(tr!("snap-prompt-unanswered"))));
    let mut lines = Vec::new();
    let again = install_on(
        &snapd.socket,
        late,
        &core24(),
        &mut |_, line| lines.extend(line),
        || panic!("only the first request is followed"),
    );
    assert_eq!(again, Err(Error::Failed(tr!("snap-prompt-unanswered"))));
    assert_eq!(lines, Vec::<String>::new(), "snapd is not asked again");
    ended.recv_timeout(Duration::from_secs(10)).unwrap();
    let served: Vec<String> = snapd.served.try_iter().collect();
    assert_eq!(
        served,
        ["POST /v2/snaps HTTP/1.0", "GET /v2/changes/118 HTTP/1.0"]
    );

    let after = install_on(
        &snapd.socket,
        Duration::from_secs(10),
        &core24(),
        &mut |_, _| {},
        || {},
    );
    assert_eq!(
        after,
        Ok(()),
        "a refresh asked once the first is over is sent"
    );
}

#[test]
fn an_uninstall_asks_snapd_to_remove_the_one_snap_and_follows_the_change() {
    let snapd = FakeSnapd::start("remove", Duration::ZERO);
    let done = remove_on(
        &snapd.socket,
        Duration::from_secs(10),
        "gnome-characters",
        &mut |_, _| {},
    );
    assert_eq!(done, Ok(()));
    let served: Vec<String> = snapd.served.try_iter().collect();
    assert_eq!(
        served,
        [
            "POST /v2/snaps/gnome-characters HTTP/1.0",
            "GET /v2/changes/118 HTTP/1.0"
        ]
    );
}

#[test]
fn an_installed_snap_tells_its_version_size_and_publisher() {
    let body = br#"{"type":"sync","result":{"name":"calc","version":"46.0","installed-size":4096,
        "publisher":{"username":"canonical","display-name":"Canonical"},"apps":[{"name":"calc"}]}}"#;
    let info = Info {
        version: "46.0".into(),
        size: Some(4096),
        publisher: "Canonical".into(),
        runs_by_itself: false,
    };
    assert_eq!(parse_info(body), Ok(info));
}

#[test]
fn a_snap_with_a_service_runs_by_itself() {
    let body = br#"{"type":"sync","result":{"name":"cups",
        "apps":[{"name":"lpstat"},{"name":"cupsd","daemon":"simple","enabled":true}]}}"#;
    assert!(parse_info(body).unwrap().runs_by_itself);
}

#[test]
fn a_removal_whose_prompt_goes_unanswered_says_a_late_answer_still_removes() {
    let snapd = FakeSnapd::start("remove-late", Duration::from_millis(600));
    let mut lines = Vec::new();
    let done = remove_on(
        &snapd.socket,
        Duration::from_millis(150),
        "calc",
        &mut |_, line| lines.extend(line),
    );
    let Err(Error::Failed(why)) = done else {
        panic!("{done:?}");
    };
    assert!(why.contains("still removes the snap"), "{why}");
    assert_eq!(lines, [tr!("snap-remove-asking")]);
}

#[test]
fn only_snaps_with_a_program_somebody_starts_are_listed() {
    let body = br#"{"type":"sync","status-code":200,"result":[
        {"name":"kolourpaint","title":"KolourPaint","type":"app","installed-size":9,
         "apps":[{"name":"kolourpaint","desktop-file":"/var/lib/snapd/desktop/applications/k.desktop"}]},
        {"name":"plain","type":"app","apps":[{"name":"plain"},{"name":"d","daemon":"simple"}]},
        {"name":"server","type":"app","apps":[{"name":"d","daemon":"simple"}]},
        {"name":"gnome-46-2404","type":"app"},
        {"name":"core24","type":"base"},{"name":"snapd","type":"snapd","apps":[{"name":"snap"}]}]}"#;
    let got = parse_programs(body).unwrap();
    let seen: Vec<_> = got
        .iter()
        .map(|p| (&*p.name, &*p.title, p.files.len()))
        .collect();
    assert_eq!(
        seen,
        [("kolourpaint", "KolourPaint", 1), ("plain", "plain", 0)]
    );
}
