use std::os::unix::net::UnixStream;

use super::*;
use crate::harness::Harness;
use crate::lockview;

/// A scratch folder holding `toml` as login.toml and a 4x4 red PNG as the background picture.
fn scratch(name: &str, toml: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("reprise-lockback-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("login.toml"), toml).unwrap();
    image::RgbImage::from_pixel(4, 4, image::Rgb([255, 0, 0]))
        .save_with_format(dir.join("background"), image::ImageFormat::Png)
        .unwrap();
    dir
}

/// Locked under `interface` with login.toml and the picture read from `dir`, under reprise-login
/// when `linked` (the daemon's end of the link returned), once the background read has landed.
fn locked(interface: &str, dir: &Path, linked: bool) -> (Harness, Option<UnixStream>) {
    locked_with(interface, "", dir, linked)
}

/// As [`locked`], `extra` added to the `[appearance]` config.
fn locked_with(
    interface: &str,
    extra: &str,
    dir: &Path,
    linked: bool,
) -> (Harness, Option<UnixStream>) {
    let config = format!("[appearance]\ninterface = \"{interface}\"\n{extra}");
    let mut h = Harness::with_config(crate::config::Config::parse(&config).unwrap());
    h.output("TEST-1", 64, 48);
    h.state.lock.helpers.finger = |_| None;
    h.state.lock.back.config = dir.join("login.toml");
    h.state.lock.back.picture = dir.join("background");
    let daemon = linked.then(|| {
        let (ours, theirs) = UnixStream::pair().unwrap();
        crate::loginlink::install(&mut h.state, crate::loginlink::LoginLink::from_stream(ours));
        theirs
    });
    lockview::lock(&mut h.state);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state.lock.back.reading {
        assert!(std::time::Instant::now() < end, "the background read lands");
        h.run_for(5);
    }
    (h, daemon)
}

fn over_picture(h: &Harness) -> bool {
    h.state
        .lock
        .console
        .as_ref()
        .unwrap()
        .view
        .model
        .over_picture
}

/// Each cover's wall, if it has one, and whether it holds pixels.
fn walls(h: &Harness) -> Vec<Option<bool>> {
    let l = h.state.lock.console.as_ref().unwrap();
    (l.view.covers.iter())
        .map(|c| c.wall.map(|w| h.state.scene.buffer_has_pixels(w)))
        .collect()
}

#[test]
fn the_lock_shows_the_login_background_login_toml_names() {
    let toml = format!("[login]\nbackground = \"{BACKGROUND_PICTURE}\"\n");
    let dir = scratch("named", &toml);
    for interface in ["classic", "blue", "glass"] {
        let (h, _daemon) = locked(interface, &dir, true);
        assert!(
            over_picture(&h),
            "{interface}: the screen lies over the picture"
        );
        assert_eq!(
            walls(&h),
            [Some(true)],
            "{interface}: the picture fills the cover"
        );
        let shown = h
            .state
            .lock
            .back
            .get((64, 48))
            .expect("composed at the output's size");
        assert_eq!(
            shown.get(10, 10),
            0xFFFF_0000,
            "{interface}: the named picture, stretched"
        );
        let cover = &h.state.lock.console.as_ref().unwrap().view.covers[0];
        assert!(
            (h.state.scene.outputs_drawing(&[cover.rect.into()])).is_empty(),
            "{interface}: the opaque picture hides the backdrop"
        );
    }
}

#[test]
fn under_high_contrast_the_lock_keeps_its_backdrop_over_a_named_background() {
    let toml = format!("[login]\nbackground = \"{BACKGROUND_PICTURE}\"\n");
    let dir = scratch("contrast", &toml);
    let scheme = "color_scheme = \"High Contrast White\"\n";
    for interface in ["classic", "glass"] {
        let (h, _daemon) = locked_with(interface, scheme, &dir, true);
        assert!(
            h.state.lock.back.shows(),
            "{interface}: the picture is read"
        );
        assert!(
            !over_picture(&h),
            "{interface}: the screen lies over its backdrop"
        );
        assert_eq!(walls(&h), [None], "{interface}: no picture on the cover");
        let backdrop = (crate::logonview::backdrop(&h.state))
            .unwrap_or_else(|| h.state.config.theme.colors.background.as_f32());
        let l = h.state.lock.console.as_ref().unwrap();
        assert_eq!(
            h.state.scene.rect_color(l.view.covers[0].rect),
            Some(backdrop),
            "{interface}: the cover is the backdrop colour"
        );
    }
}

#[test]
fn a_high_contrast_login_scheme_leaves_the_picture_off_the_lock() {
    let picture = format!("background = \"{BACKGROUND_PICTURE}\"\n");
    let scheme = "color_scheme = \"High Contrast #1\"\n";
    let contrast = scratch("login-contrast", &format!("[login]\n{picture}{scheme}"));
    for interface in ["classic", "glass"] {
        let (h, _daemon) = locked(interface, &contrast, true);
        assert!(!h.state.lock.back.shows(), "{interface}");
        assert!(!over_picture(&h), "{interface}");
    }
    let blue = format!("[login]\ninterface = \"blue\"\n{picture}{scheme}");
    let blue = scratch("login-contrast-blue", &blue);
    let (h, _daemon) = locked("classic", &blue, true);
    assert!(
        h.state.lock.back.shows(),
        "Blue has no High Contrast scheme"
    );
}

#[test]
fn the_login_screens_high_contrast_switch_outranks_its_scheme_for_the_picture() {
    let picture = format!("background = \"{BACKGROUND_PICTURE}\"\n");
    let plain = scratch("switch", &format!("[login]\n{picture}"));
    let contrast = format!("[login]\n{picture}color_scheme = \"High Contrast #1\"\n");
    let contrast = scratch("switch-contrast", &contrast);
    let compose = |dir: &Path, switched| {
        let want = [((4, 4), 1)];
        let session = reprisekit::interface::Interface::Classic;
        let config = dir.join("login.toml");
        compose(
            &config,
            &dir.join("background"),
            session,
            switched,
            None,
            &[],
            &want,
        )
    };
    assert!(
        matches!(compose(&plain, Some(true)), Read::Unset),
        "switched on"
    );
    assert!(
        matches!(compose(&plain, Some(false)), Read::New(..)),
        "switched off"
    );
    assert!(
        matches!(compose(&plain, None), Read::New(..)),
        "never switched"
    );
    assert!(
        matches!(compose(&contrast, Some(false)), Read::New(..)),
        "switched off over a High Contrast scheme"
    );
    assert!(
        matches!(compose(&contrast, None), Read::Unset),
        "a High Contrast scheme never switched"
    );
}

/// Waits until the background read the daemon's last reply started has landed.
fn told(h: &mut Harness, daemon: &mut UnixStream, high_contrast: Option<bool>) {
    let reply = repriselogin::session::SessionReply::LoginScreen { high_contrast };
    repriselogin::frame::write_msg(daemon, &reply).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    h.run_for(5);
    while h.state.lock.back.reading
        || crate::loginlink::login_high_contrast(&h.state) != high_contrast
    {
        assert!(std::time::Instant::now() < end, "the background read lands");
        h.run_for(5);
    }
}

#[test]
fn the_lock_follows_the_login_screens_high_contrast_switch_while_it_shows() {
    let toml = format!("[login]\nbackground = \"{BACKGROUND_PICTURE}\"\n");
    let dir = scratch("switch-locked", &toml);
    let (mut h, daemon) = locked("classic", &dir, true);
    let mut daemon = daemon.unwrap();
    assert!(over_picture(&h), "the switch is off at first");
    told(&mut h, &mut daemon, Some(true));
    assert!(!h.state.lock.back.shows(), "switched on");
    assert!(!over_picture(&h), "switched on");
    told(&mut h, &mut daemon, Some(false));
    assert!(over_picture(&h), "switched off");
    assert_eq!(walls(&h), [Some(true)], "switched off");
}

#[test]
fn without_a_named_background_or_reprise_login_the_lock_keeps_its_backdrop() {
    let unset = scratch("unset", "[login]\nshow_users = true\n");
    let toml = format!("[login]\nbackground = \"{BACKGROUND_PICTURE}\"\n");
    let named = scratch("elsewhere", &toml);
    for (dir, linked, why) in [
        (&unset, true, "unset"),
        (&named, false, "another display manager"),
    ] {
        for interface in ["classic", "blue"] {
            let (h, _daemon) = locked(interface, dir, linked);
            assert!(!over_picture(&h), "{interface}, {why}");
            assert_eq!(
                walls(&h),
                [None],
                "{interface}, {why}: the backdrop colour alone"
            );
        }
        let (h, _daemon) = locked("glass", dir, linked);
        assert!(!over_picture(&h), "glass, {why}");
        assert!(
            !h.state.lock.back.shows(),
            "glass, {why}: the user's own wallpaper"
        );
    }
}

#[test]
fn a_background_set_while_unlocked_shows_on_the_next_lock() {
    let dir = scratch("later", "[login]\n");
    let (mut h, _daemon) = locked("blue", &dir, true);
    assert!(!over_picture(&h));
    lockview::unlock(&mut h.state);
    let toml = format!("[login]\nbackground = \"{BACKGROUND_PICTURE}\"\n");
    std::fs::write(dir.join("login.toml"), toml).unwrap();
    lockview::lock(&mut h.state);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state.lock.back.reading {
        assert!(std::time::Instant::now() < end, "the background read lands");
        h.run_for(5);
    }
    assert!(over_picture(&h));
    assert_eq!(walls(&h), [Some(true)]);
}

#[test]
fn an_output_plugged_in_while_a_read_runs_gets_its_picture() {
    let toml = format!("[login]\nbackground = \"{BACKGROUND_PICTURE}\"\n");
    let dir = scratch("plugged", &toml);
    let (mut h, _daemon) = locked("classic", &dir, true);
    // A read in flight while TEST-2 comes, which then finds nothing new.
    h.state.lock.back.reading = true;
    h.output("TEST-2", 80, 60);
    assert_eq!(walls(&h)[1], Some(false), "cleared until its picture comes");
    land(&mut h.state, Read::Same);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while h.state.lock.back.reading {
        assert!(std::time::Instant::now() < end, "the background reads land");
        h.run_for(5);
    }
    assert!(
        h.state.lock.back.get((80, 60)).is_some(),
        "composed for TEST-2"
    );
    assert_eq!(walls(&h), [Some(true), Some(true)]);
}
